/**
 * [INPUT]: depends on expect/test from "nsh/test", parseSocialMeta/cache helpers from src/utils/socialMeta, card deck cache helpers from src/components/MediaCardDeckPanel, sipUiState helpers from src/store/sipUiState, and sipApi from src/api/client
 * [OUTPUT]: verifies social meta cache stays capped at 2,000 across malformed + valid inputs, card deck cache keeps 24 slide decks with at most 4 retained base64 image buffers, and sipUiState rejects stale hydration after optimistic writes while capping inactive signals and hydrated scopes
 * [POS]: Regression unit tests for frontend memory cache bounds and hydration race safety
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
import { expect, test } from "nsh/test";
import { sipApi } from "../src/api/client";
import {
  clearCardDeckMemoryCache,
  getCardDeckCacheStatsForTest,
  rememberCardDeckForTest,
  type CachedCardDeck,
} from "../src/components/MediaCardDeckPanel";
import {
  buildSipUiCardKey,
  getSipUiCardState,
  getSipUiStateStatsForTest,
  hydrateSipUiStates,
  resetSipUiStateForTest,
  updateSipUiCardState,
  type SipUiCardMeta,
} from "../src/store/sipUiState";
import {
  clearSocialMetaCacheForTest,
  getSocialMetaCacheSizeForTest,
  parseSocialMeta,
} from "../src/utils/socialMeta";

function makeDeck(idx: number): CachedCardDeck {
  return {
    slides: [
      {
        kind: "cover",
        title: `Slide ${idx}`,
        bullets: [`Bullet ${idx}`],
      },
    ],
    images: [`data:image/png;base64,deck-${idx}`],
    themeId: "ink",
    fontId: "auto",
    aspectRatio: "3:4",
    targetCount: null,
    currentIdx: 0,
    showTitle: "Show",
    episodeTitle: `Episode ${idx}`,
    sourceLabel: "AI 提炼",
    isFallback: false,
    engineKey: "deepseek|default",
  };
}

test("parseSocialMeta keeps cache <= 2,000 across 5,000 malformed and valid inputs", () => {
  clearSocialMetaCacheForTest();
  for (let i = 0; i < 5000; i++) {
    if (i % 3 === 0) {
      expect(parseSocialMeta(`{malformed-${i}`)).toBeNull();
    } else if (i % 3 === 1) {
      expect(parseSocialMeta(String(i))).toBeNull();
    } else {
      const parsed = parseSocialMeta(
        JSON.stringify({ platform: "x", author: `user-${i}`, images: [] })
      );
      expect(parsed?.platform).toBe("x");
    }
    expect(getSocialMetaCacheSizeForTest()).toBeLessThanOrEqual(2000);
  }
  expect(getSocialMetaCacheSizeForTest()).toBe(2000);
  clearSocialMetaCacheForTest();
});

test("DECK_MEMORY_CACHE keeps 24 slide decks while capping base64 image decks to 4", () => {
  clearCardDeckMemoryCache();
  for (let i = 0; i < 30; i++) {
    rememberCardDeckForTest(`article:item-${i}:auto`, makeDeck(i));
  }
  expect(getCardDeckCacheStatsForTest()).toEqual({ deckCount: 24, imageDeckCount: 4 });

  // Re-inserting an older entry with images keeps total bounds intact
  rememberCardDeckForTest("article:item-10:auto", makeDeck(10));
  expect(getCardDeckCacheStatsForTest()).toEqual({ deckCount: 24, imageDeckCount: 4 });

  clearCardDeckMemoryCache();
  expect(getCardDeckCacheStatsForTest()).toEqual({ deckCount: 0, imageDeckCount: 0 });
});

test("sipUiState ignores stale hydration after optimistic user write", async () => {
  resetSipUiStateForTest();
  const originalGet = sipApi.getAiCardStates;
  let resolveRpc!: (value: {
    items: Array<{
      cardKey: string;
      contentHash: string;
      kind: string;
      stateJson: string;
      updatedAt: number;
    }>;
  }) => void;

  sipApi.getAiCardStates = () =>
    new Promise((resolve) => {
      resolveRpc = resolve;
    });

  const editedMeta: SipUiCardMeta = {
    surface: "assistant",
    scopeId: "scope-race",
    messageId: "msg-1",
    cardIndex: 0,
    contentHash: "hash-a",
    kind: "recall",
    preview: true,
  };
  const untouchedMeta: SipUiCardMeta = {
    surface: "assistant",
    scopeId: "scope-race",
    messageId: "msg-2",
    cardIndex: 0,
    contentHash: "hash-b",
    kind: "recall",
    preview: true,
  };

  try {
    const hydrationPromise = hydrateSipUiStates("assistant", "scope-race", true);

    // User interacts optimistically while hydration RPC is still in flight
    updateSipUiCardState(editedMeta, () => ({ checked: { local: true }, activeVersion: 2 }));

    resolveRpc({
      items: [
        {
          cardKey: buildSipUiCardKey("assistant", "scope-race", "msg-1", 0),
          contentHash: "hash-a",
          kind: "recall",
          stateJson: JSON.stringify({ checked: { stale: true }, activeVersion: 1 }),
          updatedAt: 1,
        },
        {
          cardKey: buildSipUiCardKey("assistant", "scope-race", "msg-2", 0),
          contentHash: "hash-b",
          kind: "recall",
          stateJson: JSON.stringify({ checked: { fresh: true }, activeVersion: 3 }),
          updatedAt: 2,
        },
      ],
    });
    await hydrationPromise;

    expect(getSipUiCardState(editedMeta).checked).toEqual({ local: true });
    expect(getSipUiCardState(editedMeta).activeVersion).toBe(2);
    expect(getSipUiCardState(untouchedMeta).checked).toEqual({ fresh: true });
    expect(getSipUiCardState(untouchedMeta).activeVersion).toBe(3);
  } finally {
    sipApi.getAiCardStates = originalGet;
    resetSipUiStateForTest();
  }
});

test("sipUiState caps inactive signals, hashes, and hydrated scopes", async () => {
  resetSipUiStateForTest();
  const originalGet = sipApi.getAiCardStates;
  sipApi.getAiCardStates = async () => ({ items: [] });

  try {
    for (let i = 0; i < 1200; i++) {
      const meta: SipUiCardMeta = {
        surface: "article",
        scopeId: `s-${i}`,
        messageId: `m-${i}`,
        cardIndex: 0,
        contentHash: `h-${i}`,
        kind: "recall",
        preview: true,
      };
      updateSipUiCardState(meta, () => ({ activeVersion: i }));
    }

    for (let i = 0; i < 300; i++) {
      await hydrateSipUiStates("article", `scope-${i}`, false);
    }

    const stats = getSipUiStateStatsForTest();
    expect(stats.stateCount).toBeLessThanOrEqual(1024);
    expect(stats.hashCount).toBeLessThanOrEqual(1024);
    expect(stats.hydratedScopeCount).toBeLessThanOrEqual(256);
  } finally {
    sipApi.getAiCardStates = originalGet;
    resetSipUiStateForTest();
  }
});
