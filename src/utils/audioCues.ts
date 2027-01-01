/**
 * [INPUT]: study 校准段落和词时间。subtitleText、subtitlePieces 负责长句切分。
 * [OUTPUT]: audioCues 生成可跳转的中英句对（支持 wordsAlreadyCalibrated 避免重复校准）。bilingualVideoCues 与 activeAudioCueAt 供视频叠加字幕复用。captionLines 决定实际显示的主次行。
 * [POS]: 只切当前段和下一段。预读不改变右栏的段落编号与转写文本。
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
import type { SipSettings, TranscriptSegment } from "../types";
import { playbackTime, type Timing } from "../store/study";
import { pieces } from "./subtitlePieces";
import { isCjk, pairBySentence, sentences } from "./subtitleText";

export type AudioCue = { start: number; orig: string; zh: string };

const clean = (s?: string | null) => (s || "").replace(/\s+/g, " ").trim();
const comparable = (s: string) => s.toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");
const weight = (s: string) => s.replace(/\s/g, "").length;

// 短句保留语义。长句才按播放器宽度切小，原文和译文使用同一组切换时刻。
function parts(s: string, compact: boolean) {
  const cjk = isCjk(s);
  const limit = cjk ? (compact ? 40 : 54) : (compact ? 104 : 138);
  return s.length <= limit ? [s] : pieces(s, cjk);
}

function pairedText(orig: string, zh: string, compact: boolean) {
  const pairs = zh ? pairBySentence(orig, zh) : sentences(orig).map(orig => ({ orig, tr: "" }));
  return (pairs ?? [{ orig, tr: zh }]).flatMap(pair => {
    const a = parts(pair.orig, compact);
    const b = parts(pair.tr, compact);
    const count = Math.max(a.length, b.length);
    return Array.from({ length: count }, (_, i) => ({
      orig: a[Math.floor(i * a.length / count)],
      zh: b[Math.floor(i * b.length / count)],
    }));
  });
}

export function audioCues(
  segment: TranscriptSegment | undefined,
  translated: string | null | undefined,
  timing: Timing | undefined,
  compact: boolean,
  wordsAlreadyCalibrated?: boolean,
): AudioCue[] {
  if (!segment) return [];
  const orig = clean(segment.text);
  const tr = clean(translated);
  if (!orig && !tr) return [];
  const zh = tr && comparable(orig) !== comparable(tr) ? tr : "";
  const pairs = pairedText(orig, zh, compact);
  const words = segment.words ?? [];
  const total = pairs.reduce((n, p) => n + weight(p.orig || p.zh), 0) || 1;
  const wordTotal = words.reduce((n, w) => n + weight(w.w), 0);
  let used = 0, word = 0, before = 0;
  const cues: AudioCue[] = [];
  for (const pair of pairs) {
    const progress = used / total;
    used += weight(pair.orig || pair.zh);
    let start = segment.start + (segment.end - segment.start) * progress;
    if (progress && wordTotal && words.length > 1) {
      // 已校准词时间（wordsAlreadyCalibrated=true）或无 timing 时直接使用，避免二次叠加偏移。
      const goal = progress * wordTotal;
      while (word + 1 < words.length && before + weight(words[word].w) / 2 <= goal) {
        before += weight(words[word++].w);
      }
      const at = wordsAlreadyCalibrated || !timing ? words[word].s : playbackTime(words[word].s, timing);
      if (at > segment.start && at < segment.end && at > (cues.at(-1)?.start ?? 0)) start = at;
    }
    const last = cues.at(-1);
    // 极短的译句不单独闪现，同一句原文不滚动两遍。
    if (last && (start - last.start < 0.75 || segment.end - start < 0.65)) {
      if (last.orig !== pair.orig) {
        last.orig = last.orig && pair.orig
          ? `${last.orig}${isCjk(pair.orig) ? "" : " "}${pair.orig}`
          : (last.orig || pair.orig);
      }
      if (last.zh !== pair.zh) {
        last.zh = last.zh && pair.zh
          ? `${last.zh}${isCjk(pair.zh) ? "" : " "}${pair.zh}`
          : (last.zh || pair.zh);
      }
    } else {
      cues.push({ ...pair, start });
    }
  }
  return cues;
}

/** Generates paired EN/ZH cues with >=0.75s minimum duration from an already-calibrated segment. */
export function bilingualVideoCues(
  timedSeg: TranscriptSegment,
  translated: string | null | undefined,
  compact = false,
): AudioCue[] {
  return audioCues(timedSeg, translated, undefined, compact, true);
}

/** Returns the active cue for `time` using O(log N) binary search over cue start times. */
export function activeAudioCueAt(cues: readonly AudioCue[], time: number): AudioCue | null {
  if (!cues.length) return null;
  if (cues.length === 1) return cues[0];
  let lo = 0;
  let hi = cues.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >>> 1;
    if (cues[mid].start <= time) lo = mid;
    else hi = mid - 1;
  }
  return cues[lo];
}

export function captionLines(cue: AudioCue, mode: SipSettings["subtitleMode"], zhFirst: boolean) {
  if (!cue.zh || mode === "en") return [cue.orig || cue.zh];
  if (!cue.orig || mode === "zh") return [cue.zh];
  return zhFirst ? [cue.zh, cue.orig] : [cue.orig, cue.zh];
}
