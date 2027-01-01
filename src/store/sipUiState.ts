/**
 * [INPUT]: depends on signal from "nsh", sipApi from "../api/client", SipUiUserState from "../utils/sipUi"
 * [OUTPUT]: exports buildSipUiCardKey, hydrateSipUiStates, getSipUiCardState, updateSipUiCardState, commitSipUiPreviewState, getSipUiStateStatsForTest, and resetSipUiStateForTest
 * [POS]: Cross-surface reactive Signal mirror + 200ms debounced SQLite persistence for Sip Learning UI cards (assistant, article, book, media)
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
import { signal, type Signal } from "nsh";
import { sipApi } from "../api/client";
import type { SipUiKind, SipUiUserState } from "../utils/sipUi";

export type SipUiSurface = "assistant" | "article" | "book" | "media";

export interface SipUiCardMeta {
  surface: SipUiSurface;
  scopeId: string;
  messageId: string;
  cardIndex: number;
  contentHash: string;
  kind: SipUiKind;
  /** When true (streaming / preview), state updates remain in-memory only until committed. */
  preview?: boolean;
}

const MAX_HYDRATED_SCOPES = 256;
const MAX_STATE_ENTRIES = 1024;

const stateSignals = new Map<string, Signal<SipUiUserState>>();
const contentHashes = new Map<string, string>();
const localRevisions = new Map<string, number>();
const debounceTimers = new Map<string, ReturnType<typeof setTimeout>>();
const hydratedScopes = new Set<string>();
let nextRevision = 0;

function touchMapKey<K, V>(map: Map<K, V>, key: K, value: V): void {
  if (map.has(key)) map.delete(key);
  map.set(key, value);
}

function pruneStateEntries(): void {
  if (stateSignals.size <= MAX_STATE_ENTRIES && contentHashes.size <= MAX_STATE_ENTRIES) {
    return;
  }
  for (const key of Array.from(stateSignals.keys())) {
    if (stateSignals.size <= MAX_STATE_ENTRIES) break;
    if (debounceTimers.has(key)) continue;
    stateSignals.delete(key);
    contentHashes.delete(key);
    localRevisions.delete(key);
  }
  for (const key of Array.from(contentHashes.keys())) {
    if (contentHashes.size <= MAX_STATE_ENTRIES) break;
    if (debounceTimers.has(key)) continue;
    contentHashes.delete(key);
  }
}

function touchHydratedScope(scopeKey: string): void {
  if (hydratedScopes.has(scopeKey)) hydratedScopes.delete(scopeKey);
  hydratedScopes.add(scopeKey);
  while (hydratedScopes.size > MAX_HYDRATED_SCOPES) {
    const oldest = hydratedScopes.values().next().value;
    if (oldest !== undefined) hydratedScopes.delete(oldest);
    else break;
  }
}

export function buildSipUiCardKey(
  surface: SipUiSurface,
  scopeId: string,
  messageId: string,
  cardIndex: number
): string {
  return `${surface}:${scopeId || "default"}:${messageId || "anon"}:${cardIndex}`;
}

function getOrCreateSignal(cardKey: string): Signal<SipUiUserState> {
  let sig = stateSignals.get(cardKey);
  if (!sig) {
    sig = signal<SipUiUserState>({});
    stateSignals.set(cardKey, sig);
    pruneStateEntries();
  } else {
    touchMapKey(stateSignals, cardKey, sig);
  }
  return sig;
}

/** Reactive read of a card's persisted/local interaction state. Invalidates automatically if contentHash changes. */
export function getSipUiCardState(meta: SipUiCardMeta): SipUiUserState {
  const key = buildSipUiCardKey(meta.surface, meta.scopeId, meta.messageId, meta.cardIndex);
  const sig = getOrCreateSignal(key);
  const current = sig();
  const recordedHash = contentHashes.get(key);
  if (recordedHash && recordedHash !== meta.contentHash) {
    // Content changed (e.g. regenerated turn) -> preserve evolved revisions only when same base, otherwise reset
    return {};
  }
  return current;
}

function schedulePersist(meta: SipUiCardMeta, cardKey: string, nextState: SipUiUserState) {
  if (meta.preview) return;
  const existing = debounceTimers.get(cardKey);
  if (existing !== undefined) clearTimeout(existing);
  const timer = setTimeout(() => {
    debounceTimers.delete(cardKey);
    void sipApi
      .saveAiCardState({
        cardKey,
        surface: meta.surface,
        scopeId: meta.scopeId || "default",
        messageId: meta.messageId || "anon",
        contentHash: meta.contentHash,
        kind: meta.kind,
        stateJson: JSON.stringify(nextState),
      })
      .catch(() => {
        // Offline / test fallback: keep memory state intact without throwing
      });
  }, 200);
  debounceTimers.set(cardKey, timer);
}

/** Optimistically updates a card's interactive state in <1ms and debounces SQLite persistence. */
export function updateSipUiCardState(
  meta: SipUiCardMeta,
  updater: (prev: SipUiUserState) => SipUiUserState
): SipUiUserState {
  const key = buildSipUiCardKey(meta.surface, meta.scopeId, meta.messageId, meta.cardIndex);
  const sig = getOrCreateSignal(key);
  const prevHash = contentHashes.get(key);
  const base = prevHash && prevHash !== meta.contentHash ? {} : sig();
  const next: SipUiUserState = {
    ...updater(base),
    updatedAt: Date.now(),
  };
  touchMapKey(contentHashes, key, meta.contentHash);
  touchMapKey(localRevisions, key, ++nextRevision);
  sig.set(next);
  schedulePersist(meta, key, next);
  pruneStateEntries();
  return next;
}

/** Hydrates all persisted card states for a conversation scope in a single RPC. */
export async function hydrateSipUiStates(
  surface: SipUiSurface,
  scopeId: string,
  force = false
): Promise<void> {
  const scopeKey = `${surface}:${scopeId || "default"}`;
  if (!force && hydratedScopes.has(scopeKey)) return;
  touchHydratedScope(scopeKey);
  const startRevisions = new Map(localRevisions);
  try {
    const res = await sipApi.getAiCardStates({
      surface,
      scopeId: scopeId || "default",
    });
    for (const row of res.items ?? []) {
      if (debounceTimers.has(row.cardKey)) continue;
      if ((localRevisions.get(row.cardKey) ?? 0) > (startRevisions.get(row.cardKey) ?? 0)) {
        continue;
      }
      const sig = getOrCreateSignal(row.cardKey);
      let parsed: SipUiUserState = {};
      try {
        parsed = JSON.parse(row.stateJson || "{}") as SipUiUserState;
      } catch {
        continue;
      }
      touchMapKey(contentHashes, row.cardKey, row.contentHash);
      sig.set(parsed);
    }
    pruneStateEntries();
  } catch {
    hydratedScopes.delete(scopeKey);
  }
}

/** Commits any preview-only in-memory state once a streaming message seals with a stable ID. */
export function commitSipUiPreviewState(meta: SipUiCardMeta): void {
  const key = buildSipUiCardKey(meta.surface, meta.scopeId, meta.messageId, meta.cardIndex);
  const sig = stateSignals.get(key);
  if (!sig) return;
  const val = sig();
  if (!val || Object.keys(val).length === 0) return;
  schedulePersist({ ...meta, preview: false }, key, val);
}

/** Record an explicit card-to-learning-object binding (note/highlight/vocab). */
export function recordSipUiBinding(params: {
  meta: SipUiCardMeta;
  itemId: string;
  targetKind: "highlight" | "vocab" | "note";
  targetId: string;
  anchorJson?: string;
}): void {
  const cardKey = buildSipUiCardKey(
    params.meta.surface,
    params.meta.scopeId,
    params.meta.messageId,
    params.meta.cardIndex
  );
  void sipApi
    .addAiCardBinding({
      cardKey,
      itemId: params.itemId,
      targetKind: params.targetKind,
      targetId: params.targetId,
      anchorJson: params.anchorJson,
    })
    .catch(() => {});
}

export function getSipUiStateStatsForTest(): {
  stateCount: number;
  hashCount: number;
  hydratedScopeCount: number;
  revisionCount: number;
} {
  return {
    stateCount: stateSignals.size,
    hashCount: contentHashes.size,
    hydratedScopeCount: hydratedScopes.size,
    revisionCount: localRevisions.size,
  };
}

export function resetSipUiStateForTest(): void {
  for (const timer of debounceTimers.values()) clearTimeout(timer);
  debounceTimers.clear();
  stateSignals.clear();
  contentHashes.clear();
  localRevisions.clear();
  hydratedScopes.clear();
  nextRevision = 0;
}
