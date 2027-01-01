/**
 * [INPUT]: Pure string arrays and Record<string, string> child->parent maps (strictly 2 levels max).
 * [OUTPUT]: buildFolderTreeIndex 两趟线性构建并按 (folders, parents) WeakMap 缓存完整父子索引（topLevel/childrenByParent/parentByName/siblingIndexByName/hasChildrenSet/flattened）。indexFolders 作为兼容别名委托至 buildFolderTreeIndex。exports FolderTreeIndex, FlatFolderEntry, getFolderParent, buildFolderTreeIndex, indexFolders, getChildFolders, getTopLevelFolders, hasChildFolders, getFolderScopeNames, formatFolderPathLabel, flattenFoldersHierarchical, parseSlashFolderInput.
 * [POS]: Zero-dependency pure helper module for 2-level subscription folder hierarchy shared by appStore, sidebar, dialogs, and tests.
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */

export interface FlatFolderEntry {
  name: string;
  parent: string;
  depth: 0 | 1;
}

export interface FolderTreeIndex {
  topLevel: string[];
  childrenByParent: Map<string, string[]>;
  parentByName: Map<string, string>;
  siblingIndexByName: Map<string, number>;
  hasChildrenSet: Set<string>;
  flattened: FlatFolderEntry[];
  /** @deprecated Alias of `topLevel` kept for existing callers. */
  tops: string[];
  /** @deprecated Alias of `childrenByParent` kept for existing callers. */
  children: Map<string, string[]>;
}

const treeIndexCache = new WeakMap<
  readonly string[],
  WeakMap<Record<string, string>, FolderTreeIndex>
>();

const hasOwn = Object.prototype.hasOwnProperty;

/** Returns the valid top-level parent of a folder, or "" if top-level or invalid (prevents >2 levels / self-loops). */
export function getFolderParent(name: string, parents: Record<string, string>): string {
  const clean = name.trim();
  if (!clean) return "";
  const rawP = hasOwn.call(parents, clean) ? parents[clean] : undefined;
  const p = typeof rawP === "string" ? rawP.trim() : "";
  if (!p || p === clean) return "";
  // Enforce 2-level cap: if parent itself has a parent, ignore link
  const rawGp = hasOwn.call(parents, p) ? parents[p] : undefined;
  const grandParent = typeof rawGp === "string" ? rawGp.trim() : "";
  if (grandParent && grandParent !== p) return "";
  return p;
}

/**
 * Builds (and caches by `(folders, parents)` reference identity) a complete 2-level folder index
 * in two linear O(N) passes. Handles children appearing before parents, duplicates, orphans, and
 * prototype property names safely.
 */
export function buildFolderTreeIndex(
  folders: string[],
  parents: Record<string, string>
): FolderTreeIndex {
  let byParents = treeIndexCache.get(folders);
  const cached = byParents?.get(parents);
  if (cached) return cached;

  // Pass 1: classify top-level vs child folders and populate parent/children maps
  const known = new Set<string>(folders);
  const topLevel: string[] = [];
  const childrenByParent = new Map<string, string[]>();
  const parentByName = new Map<string, string>();
  const hasChildrenSet = new Set<string>();

  for (const name of folders) {
    const parent = getFolderParent(name, parents);
    if (!parent || !known.has(parent)) {
      topLevel.push(name);
      parentByName.set(name, "");
      continue;
    }
    parentByName.set(name, parent);
    hasChildrenSet.add(parent);
    const group = childrenByParent.get(parent);
    if (group) group.push(name);
    else childrenByParent.set(parent, [name]);
  }

  // Pass 2: compute sibling indices and flattened 2-level order
  const siblingIndexByName = new Map<string, number>();
  const flattened: FlatFolderEntry[] = [];
  const visited = new Set<string>();

  for (let i = 0; i < topLevel.length; i++) {
    const top = topLevel[i]!;
    if (!siblingIndexByName.has(top)) siblingIndexByName.set(top, i);
    if (visited.has(top)) continue;
    visited.add(top);
    flattened.push({ name: top, parent: "", depth: 0 });
    const children = childrenByParent.get(top);
    if (!children) continue;
    for (let j = 0; j < children.length; j++) {
      const child = children[j]!;
      if (!siblingIndexByName.has(child)) siblingIndexByName.set(child, j);
      if (visited.has(child)) continue;
      visited.add(child);
      flattened.push({ name: child, parent: top, depth: 1 });
    }
  }

  // Safety net: ensure no folder is ever dropped even if input map is malformed
  for (const f of folders) {
    if (!visited.has(f)) {
      visited.add(f);
      flattened.push({ name: f, parent: "", depth: 0 });
    }
  }

  const index: FolderTreeIndex = {
    topLevel,
    childrenByParent,
    parentByName,
    siblingIndexByName,
    hasChildrenSet,
    flattened,
    tops: topLevel,
    children: childrenByParent,
  };

  if (!byParents) {
    byParents = new WeakMap();
    treeIndexCache.set(folders, byParents);
  }
  byParents.set(parents, index);
  return index;
}

// 子分组可先于父分组出现。只按完整名单判断父分组是否存在。
export function indexFolders(folders: string[], parents: Record<string, string>) {
  return buildFolderTreeIndex(folders, parents);
}

/** Returns direct child folder names for a given top-level parent, preserving `folders` order. */
export function getChildFolders(
  parent: string,
  folders: string[],
  parents: Record<string, string>
): string[] {
  const p = parent.trim();
  if (!p) return [];
  return buildFolderTreeIndex(folders, parents).childrenByParent.get(p) ?? [];
}

/** Returns top-level folders (folders without an existing valid parent), preserving `folders` order. */
export function getTopLevelFolders(
  folders: string[],
  parents: Record<string, string>
): string[] {
  return buildFolderTreeIndex(folders, parents).topLevel;
}

export function hasChildFolders(
  name: string,
  folders: string[],
  parents: Record<string, string>
): boolean {
  const clean = name.trim();
  if (!clean) return false;
  return buildFolderTreeIndex(folders, parents).hasChildrenSet.has(clean);
}

/** Returns `[name, ...children]` for parent-level aggregation across articles, episodes, unread counts, and mark-all-read. */
export function getFolderScopeNames(
  name: string,
  folders: string[],
  parents: Record<string, string>
): string[] {
  const clean = name.trim();
  if (!clean) return [];
  const children = buildFolderTreeIndex(folders, parents).childrenByParent.get(clean);
  return children && children.length > 0 ? [clean, ...children] : [clean];
}

/** Formats a folder label as `父 / 子` when nested, or `name` otherwise. */
export function formatFolderPathLabel(
  name: string,
  parents: Record<string, string>
): string {
  const clean = name.trim();
  if (!clean) return "";
  const p = getFolderParent(clean, parents);
  return p ? `${p} / ${clean}` : clean;
}

/** Flattens folders into depth-0 parents followed immediately by their depth-1 children, preserving sibling order. */
export function flattenFoldersHierarchical(
  folders: string[],
  parents: Record<string, string>
): FlatFolderEntry[] {
  return buildFolderTreeIndex(folders, parents).flattened;
}

/**
 * Parses `父分组/子分组` slash syntax on explicit new-folder input.
 * Preserves legacy folders that already contain `/` in their stored name.
 */
export function parseSlashFolderInput(
  raw: string,
  existingFolders: string[]
): { name: string; parent?: string } {
  const trimmed = raw.trim();
  if (!trimmed) return { name: "" };
  if (existingFolders.includes(trimmed)) return { name: trimmed };
  const slashIdx = trimmed.indexOf("/");
  if (slashIdx <= 0 || slashIdx >= trimmed.length - 1) {
    return { name: trimmed };
  }
  const left = trimmed.slice(0, slashIdx).trim();
  const right = trimmed.slice(slashIdx + 1).trim();
  if (!left || !right || left === right) {
    return { name: trimmed };
  }
  return { name: right, parent: left };
}
