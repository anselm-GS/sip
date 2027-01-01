/**
 * [INPUT]: 依赖 src/store/study、src/store/playback、src/utils/audioCues、src/utils/subtitlePieces 与 src/utils/subtitleText 纯函数。
 * [OUTPUT]: 验证词级无二次校准、插播广告断点区间夹紧、timedLines 缓存与词映射、双语视频句对、标点零权重、wrapCjkLines LRU 缓存及万句乱序 subtitleAt 精确检索。
 * [POS]: 字幕时间轴与句对核心单元测试。
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
import { expect, test } from "nsh/test";
import { playbackInterval, shadowTriggerSignal, timedLines, type Timing } from "../src/store/study";
import { subtitleAt } from "../src/store/playback";
import { activeAudioCueAt, audioCues, bilingualVideoCues } from "../src/utils/audioCues";
import { segmentProgress, wrapCjkLines } from "../src/utils/subtitlePieces";
import { wordEnds } from "../src/utils/subtitleText";
import type { EpisodeDetail, TranscriptSegment } from "../src/types";

test("playbackInterval clamps inserted-ad discontinuity without stretching preceding sentence", () => {
  const adTiming: Timing = {
    revision: "ad-1",
    offset: 0.25,
    map: {
      method: "ad-detect",
      pieces: [
        { refStart: 0, refEnd: 15, playStart: 0 },
        { refStart: 15, refEnd: 300, playStart: 25 },
      ],
    },
  };
  // Ref 12..15 immediately before a 10s ad at 15..25 must stay 12.25..15.25, NOT 12.25..25.25.
  expect(playbackInterval(12, 15, adTiming)).toEqual({ start: 12.25, end: 15.25 });
  // Ref 15..17 after the ad shifts to 25.25..27.25.
  expect(playbackInterval(15, 17, adTiming)).toEqual({ start: 25.25, end: 27.25 });
  // Zero-duration cue exactly at boundary moves cleanly to next piece start.
  expect(playbackInterval(15, 15, adTiming)).toEqual({ start: 25.25, end: 25.25 });
  // Straddling segment preserves true start and end.
  expect(playbackInterval(12, 18, adTiming)).toEqual({ start: 12.25, end: 28.25 });

  // Before first piece, between gapped pieces, and after last piece.
  const gapped: Timing = {
    revision: "gap-1",
    map: {
      method: "vad",
      pieces: [
        { refStart: 10, refEnd: 50, playStart: 5 },
        { refStart: 60, refEnd: 100, playStart: 75 },
      ],
    },
  };
  expect(playbackInterval(2, 8, gapped)).toEqual({ start: 0, end: 3 });
  expect(playbackInterval(6, 12, gapped)).toEqual({ start: 1, end: 7 });
  expect(playbackInterval(46, 50, gapped)).toEqual({ start: 41, end: 45 });
  expect(playbackInterval(52, 56, gapped)).toEqual({ start: 75, end: 75 });
  expect(playbackInterval(105, 112, gapped)).toEqual({ start: 120, end: 127 });
});

test("timedLines calibrates both segments and words once and memoizes by transcript and study keys", () => {
  const segs: TranscriptSegment[] = [
    {
      start: 12,
      end: 15,
      text: "Wait. Listen.",
      words: [
        { s: 12, e: 13, w: "Wait." },
        { s: 13.5, e: 15, w: "Listen." },
      ],
    },
    {
      start: 15,
      end: 18,
      text: "Now continue.",
      words: [
        { s: 15, e: 16, w: "Now" },
        { s: 16, e: 18, w: "continue." },
      ],
    },
  ];
  const map = {
    method: "ad-detect",
    pieces: [
      { refStart: 0, refEnd: 15, playStart: 0 },
      { refStart: 15, refEnd: 60, playStart: 25 },
    ],
  };
  const detail = {
    episode: { id: "ep-1", title: "Test", duration: 60 },
    transcript: { segments: segs },
    study: { revision: "r1", offset: 2, map },
    zh: ["等等。听。", "现在继续。"],
  } as unknown as EpisodeDetail;

  const first = timedLines(detail);
  const second = timedLines(detail);
  expect(first).toBe(second);
  expect(first[0].start).toBe(14);
  expect(first[0].end).toBe(17);
  expect(first[0].words).toEqual([
    { s: 14, e: 15, w: "Wait." },
    { s: 15.5, e: 17, w: "Listen." },
  ]);
  expect(first[1].start).toBe(27);
  expect(first[1].end).toBe(30);
  expect(first[1].words).toEqual([
    { s: 27, e: 28, w: "Now" },
    { s: 28, e: 30, w: "continue." },
  ]);

  // Calibrated words passed with wordsAlreadyCalibrated=true must NOT get double-shifted.
  const calCues = audioCues(first[0], "等等。听。", detail.study, false, true);
  expect(calCues.map((c) => c.start)).toEqual([14, 15.5]);
  // Raw segment without wordsAlreadyCalibrated still calibrates once for legacy callers.
  const rawCues = audioCues(
    { start: 14, end: 17, text: "Wait. Listen.", words: segs[0].words },
    "等等。听。",
    detail.study,
    false,
  );
  expect(rawCues.map((c) => c.start)).toEqual([14, 15.5]);

  // Cache invalidates when revision changes.
  const next = timedLines({ ...detail, study: { ...detail.study!, revision: "r2" } });
  expect(next).not.toBe(first);
  expect(next[0].start).toBe(14);
});

test("bilingualVideoCues keeps EN/ZH transitions paired with >=0.75s minimum duration", () => {
  const seg: TranscriptSegment = {
    start: 10,
    end: 20,
    text: "First we measure the real baseline carefully across devices. Then we simplify the hot path inside the subtitle engine. Finally we verify accuracy on ten thousand shuffled segments.",
    words: [
      { s: 10, e: 10.6, w: "First" },
      { s: 13.2, e: 13.8, w: "Then" },
      { s: 16.5, e: 17.1, w: "Finally" },
      { s: 19.4, e: 20.0, w: "segments." },
    ],
  };
  const unequalZh = "我们先在多台设备上认真测量真实基线，然后精简字幕引擎的热路径，最后验证万行乱序精度。";
  const cues = bilingualVideoCues(seg, unequalZh, true);
  expect(cues.length).toBeGreaterThanOrEqual(2);
  for (let i = 0; i < cues.length; i++) {
    expect(Boolean(cues[i].orig)).toBe(true);
    expect(Boolean(cues[i].zh)).toBe(true);
    if (i > 0) {
      expect(cues[i].start - cues[i - 1].start).toBeGreaterThanOrEqual(0.75);
    }
  }
  expect(activeAudioCueAt([], 10)).toBeNull();
  expect(activeAudioCueAt(cues, 0)).toBe(cues[0]);
  expect(activeAudioCueAt(cues, cues[0].start)).toBe(cues[0]);
  expect(activeAudioCueAt(cues, cues[cues.length - 1].start + 0.1)).toBe(cues[cues.length - 1]);
});

test("segmentProgress assigns zero weight to punctuation tokens and falls back when all punctuation", () => {
  const seg = {
    start: 0,
    end: 4,
    words: [
      { s: 0, e: 1, w: "Hello" },
      { s: 1, e: 2, w: "..." },
      { s: 2, e: 3, w: " — " },
      { s: 3, e: 4, w: "world" },
    ],
  };
  // Punctuation/whitespace tokens between Hello and world must hold progress steady at 0.5.
  expect(Math.abs(segmentProgress(seg, 0.5) - 0.25) < 1e-6).toBe(true);
  expect(Math.abs(segmentProgress(seg, 1.0) - 0.5) < 1e-6).toBe(true);
  expect(Math.abs(segmentProgress(seg, 1.5) - 0.5) < 1e-6).toBe(true);
  expect(Math.abs(segmentProgress(seg, 2.5) - 0.5) < 1e-6).toBe(true);
  expect(Math.abs(segmentProgress(seg, 3.5) - 0.75) < 1e-6).toBe(true);

  const punctOnly = {
    start: 0,
    end: 2,
    words: [
      { s: 0, e: 1, w: "..." },
      { s: 1, e: 2, w: "!!!" },
    ],
  };
  expect(Math.abs(segmentProgress(punctOnly, 1.0) - 0.5) < 1e-6).toBe(true);
});

test("wrapCjkLines caches results up to 256 LRU entries and stays accurate", () => {
  expect(wrapCjkLines("", 16)).toEqual({ lines: [], compact: false });
  const text = "这是一段刚好超过十六个字需要均衡折行的测试字幕";
  const a = wrapCjkLines(text, 16);
  const b = wrapCjkLines(text, 16);
  expect(a).toBe(b);
  expect(a.lines.join("")).toBe(text);

  for (let i = 0; i < 270; i++) {
    const sample = `第${i}条用于验证缓存淘汰与折行准确性的长中文字幕文本`;
    const wrapped = wrapCjkLines(sample, 16);
    expect(wrapped.lines.join("")).toBe(sample);
  }
  const c = wrapCjkLines(text, 16);
  expect(c).toEqual(a);
  expect(c).not.toBe(a);
  expect(wordEnds("你好世界").size).toBeGreaterThanOrEqual(2);
});

test("subtitleAt handles 10,000 unordered segments with exact earliest-index tie-breaking", () => {
  const n = 10000;
  const rows: { start: number; end: number }[] = [];
  // Deterministic LCG permutation so tests never flake.
  let seed = 42;
  const indices = Array.from({ length: n }, (_, i) => i);
  for (let i = n - 1; i > 0; i--) {
    seed = (seed * 1664525 + 1013904223) >>> 0;
    const j = seed % (i + 1);
    const tmp = indices[i];
    indices[i] = indices[j];
    indices[j] = tmp;
  }
  for (let i = 0; i < n; i++) {
    const base = indices[i];
    rows.push({ start: base * 2, end: base * 2 + 1 });
  }
  // Add overlapping segments at known positions to verify earliest-index tie-breaking.
  rows.push({ start: 500, end: 502.5 });
  rows.push({ start: 500.5, end: 502.0 });

  const linearRef = (time: number) => {
    const active = rows.findIndex((l) => l.start <= time && time < l.end);
    return active >= 0 ? active : rows.findIndex((l) => l.start <= time && time <= l.end + 0.35);
  };
  const find = subtitleAt(rows);
  const probes = [
    -1, 0, 0.5, 1.0, 1.35, 1.36, 1.99, 2.0,
    500, 500.6, 501.2, 502.2, 502.8, 503.0,
    9998.5, 10000.2, 19998.5, 19999.3, 19999.5, 25000,
  ];
  for (const t of probes) {
    expect(find(t)).toBe(linearRef(t));
  }
  expect(subtitleAt([])(5)).toBe(-1);

  // Verify shadowTriggerSignal accepts enriched coordinates.
  const prev = shadowTriggerSignal();
  shadowTriggerSignal.set({ idx: 1, text: "Hi", duration: 2, start: 10, end: 12, episodeId: "ep-1", nonce: 1 });
  expect(shadowTriggerSignal()?.episodeId).toBe("ep-1");
  expect(shadowTriggerSignal()?.start).toBe(10);
  expect(shadowTriggerSignal()?.end).toBe(12);
  shadowTriggerSignal.set(prev);
});
