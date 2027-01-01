/**
 * [INPUT]: youtubePlayer builders/parser, globalAudio handoff & pause registration, ShadowingBar target latch helpers, and MediaTranscriptBody resolveReturnToCurrentIndex.
 * [OUTPUT]: Verifies fractional YouTube ready seek, playing-only 90ms polling, immediate time posting, globalAudio rate handoff & reverse pause callback, ShadowingBar frozen sentence boundary behavior (1.9s -> 2.4s), and transcript tail return index.
 * [POS]: Regression suite for media playback sync, embed watchdog inputs, shadowing latch, and transcript scroll recovery.
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
import { expect, test } from "nsh/test";
import {
  consumeEpisodeHandoff,
  globalAudioRate,
  handoffEpisodeToMiniPlayer,
  playEpisodeInMiniPlayer,
  registerWorkspacePauseHandler,
  setEpisodeHandoffForTest,
  stopGlobalEpisode,
} from "../src/store/globalAudio";
import { resolveReturnToCurrentIndex } from "../src/components/MediaTranscriptBody";
import { latchShadowTrigger, resolveShadowNextTarget } from "../src/components/ShadowingBar";
import type { EpisodeDetail } from "../src/types";
import {
  buildYoutubeCmdScript,
  buildYoutubeEmbedHtml,
  buildYoutubeEmbedUrl,
  parseYoutubeEmbedMessage,
} from "../src/utils/youtubePlayer";

function makeAudioEpisode(id: string): EpisodeDetail {
  return {
    episode: {
      id,
      showId: "show-sync",
      guid: id,
      title: "Sync Test Episode",
      showTitle: "Sync Show",
      audioUrl: "https://example.invalid/sync.mp3",
      duration: 180,
      progress: 12,
      hasTranscript: true,
    },
    isFavorite: false,
  } as EpisodeDetail;
}

test("youtubePlayer preserves integer start param, seeks fractionally on ready, and polls 90ms only while playing", () => {
  expect(
    buildYoutubeEmbedUrl("http://127.0.0.1:4567/", "dQw4w9WgXcQ", 42.75, true, 1.25),
  ).toBe("http://localhost:4567/yt-embed?v=dQw4w9WgXcQ&start=42&autoplay=1&rate=1.25");

  const html = buildYoutubeEmbedHtml("dQw4w9WgXcQ", 42.75, true, 1.25);
  expect(html).toContain("var START_SEC = 42;");
  expect(html).toContain("var EXACT_START = 42.75;");
  expect(html).toContain("EXACT_START - Math.floor(EXACT_START) >= 0.05");
  expect(html).toContain("player.seekTo(EXACT_START, true)");

  // Polling must NOT start inside onReady; only inside startPolling() triggered by state === 1.
  const onReadyIdx = html.indexOf("onReady: function()");
  const onStateIdx = html.indexOf("onStateChange: function(e)");
  const onReadyBody = html.slice(onReadyIdx, onStateIdx);
  expect(onReadyBody.includes("setInterval(")).toBe(false);
  expect(html).toContain("}, 90);");
  expect(html).toContain("if (e.data === 1) {");
  expect(html).toContain("startPolling();");
  expect(html).toContain("stopPolling();");
  expect(html).toContain("if (st !== 1) { stopPolling(); return; }");

  // Seek and active state changes emit immediate time updates.
  const seekIdx = html.indexOf('case "seek":');
  const setRateIdx = html.indexOf('case "setRate":');
  const seekBody = html.slice(seekIdx, setRateIdx);
  expect(seekBody).toContain('post({ type: "time", currentTime: sec, duration: seekDur });');
  expect(html.slice(onStateIdx, html.indexOf("onError: function(e)"))).toContain(
    'post({ type: "time", currentTime: ct, duration: d });',
  );

  // Seeking back to 0:00 stays valid.
  expect(
    parseYoutubeEmbedMessage('{"type":"state","state":2,"currentTime":0,"duration":120}'),
  ).toEqual({
    type: "state",
    state: 2,
    currentTime: 0,
    duration: 120,
  });
  expect(buildYoutubeCmdScript({ type: "seek", seconds: 0 })).toContain('"seconds":0');
});

test("globalAudio preserves non-preset rate across handoff and invokes workspace pause callback", async () => {
  const detail = makeAudioEpisode("ep-rate-1");
  try {
    setEpisodeHandoffForTest({
      episodeId: "ep-rate-1",
      seconds: 35.5,
      autoPlay: true,
      rate: 1.75,
    });
    expect(consumeEpisodeHandoff("ep-rate-1")).toEqual({
      episodeId: "ep-rate-1",
      seconds: 35.5,
      autoPlay: true,
      rate: 1.75,
    });
    expect(consumeEpisodeHandoff("ep-rate-1")).toBe(null);

    handoffEpisodeToMiniPlayer(detail, 22, 180, 0.75);
    expect(globalAudioRate()).toBe(0.75);
    stopGlobalEpisode({ silent: true });

    let pausedCalls = 0;
    registerWorkspacePauseHandler(() => {
      pausedCalls += 1;
    });
    await playEpisodeInMiniPlayer("ep-rate-2", {
      detail: makeAudioEpisode("ep-rate-2"),
      startSec: 15,
    });
    expect(pausedCalls).toBe(1);

    // Same-episode jump also invokes workspace pause guard.
    await playEpisodeInMiniPlayer("ep-rate-2", { startSec: 25 });
    expect(pausedCalls).toBe(2);

    registerWorkspacePauseHandler(null);
    await playEpisodeInMiniPlayer("ep-rate-2", { startSec: 30 });
    expect(pausedCalls).toBe(2);
  } finally {
    registerWorkspacePauseHandler(null);
    setEpisodeHandoffForTest(null);
    stopGlobalEpisode({ silent: true });
  }
});

test("ShadowingBar freezes target sentence across 1.9s -> 2.4s boundary and finishes cleanly on last row", () => {
  const segments = [
    { start: 0, end: 1.9, text: "First line." },
    { start: 2.0, end: 4.0, text: "Second line." },
  ];

  // Triggered at end of sentence 0 (1.9s).
  const first = latchShadowTrigger(
    {
      idx: 0,
      text: segments[0].text,
      duration: 1.9,
      start: 0,
      end: 1.9,
      episodeId: "ep-1",
      nonce: 10,
    },
    "ep-1",
    0,
  );
  expect(first).not.toBe(null);
  expect(first!.target.idx).toBe(0);
  expect(first!.target.text).toBe("First line.");

  // Mismatched episode or duplicate nonce must be ignored.
  expect(
    latchShadowTrigger(
      { idx: 1, text: "Other", duration: 2, episodeId: "ep-2", nonce: 11 },
      "ep-1",
      10,
    ),
  ).toBe(null);
  expect(
    latchShadowTrigger(
      { idx: 1, text: "Dup", duration: 2, episodeId: "ep-1", nonce: 10 },
      "ep-1",
      10,
    ),
  ).toBe(null);

  // Even when playhead drifts to 2.4s (live index becomes 1), "下一句" advances from frozen idx 0 -> 1.
  expect(resolveShadowNextTarget(first!.target, 1, segments.length)).toEqual({
    nextIdx: 1,
    finished: false,
  });

  // Advancing from the final row finishes cleanly instead of seeking back to the last row's start.
  const last = latchShadowTrigger(
    {
      idx: 1,
      text: segments[1].text,
      duration: 2.0,
      start: 2.0,
      end: 4.0,
      episodeId: "ep-1",
      nonce: 12,
    },
    "ep-1",
    10,
  );
  expect(resolveShadowNextTarget(last!.target, 1, segments.length)).toEqual({
    nextIdx: null,
    finished: true,
  });
});

test("resolveReturnToCurrentIndex lands on the final segment when playhead is past the tail", () => {
  const segs = [
    { end: 5 },
    { end: 12 },
    { end: 20 },
  ];
  expect(resolveReturnToCurrentIndex(segs, 3, (v) => v)).toBe(0);
  expect(resolveReturnToCurrentIndex(segs, 10, (v) => v)).toBe(1);
  expect(resolveReturnToCurrentIndex(segs, 28, (v) => v)).toBe(2);
  // Respects calibrated time mapping (+10s offset).
  expect(resolveReturnToCurrentIndex(segs, 25, (v) => v + 10)).toBe(2);
  expect(resolveReturnToCurrentIndex(segs, 35, (v) => v + 10)).toBe(2);
  expect(resolveReturnToCurrentIndex([], 5, (v) => v)).toBe(0);
});
