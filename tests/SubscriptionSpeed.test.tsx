/**
 * [INPUT]: folderTree (buildFolderTreeIndex 等), sidebarOrder (sortSidebarItems/sortSidebarFolders), subscriptionManagerModel (buildSubscribedRows/buildUnsubscribedRows/computeHealthCounts/computeScopedBeforeHealth/createRowSearch), commandCatalog (getCommandSearchEntry/clearCommandHaystackCache), 与 ./SubscriptionManagement.tsx 隔离宿主。
 * [OUTPUT]: 验证 buildFolderTreeIndex 正确性/WeakMap 缓存与 2,000 分组线性性能、ZH_COLLATOR 中文与数字自然排序、commandCatalog 小写检索缓存、SubscriptionManager 数据建模，以及 DiscoverManageTab / SubscriptionManager 在长清单下的虚拟化列表挂载数与懒加载。
 * [POS]: 订阅列表虚拟化、排序器与整理台性能回归测试。
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
import { expect, open, test } from "nsh/test";
import {
  buildFolderTreeIndex,
  flattenFoldersHierarchical,
  getChildFolders,
  getFolderScopeNames,
  getTopLevelFolders,
  hasChildFolders,
  indexFolders,
} from "../src/utils/folderTree";
import { sortSidebarFolders, sortSidebarItems } from "../src/utils/sidebarOrder";
import {
  buildSubscribedRows,
  buildUnsubscribedRows,
  computeHealthCounts,
  computeScopedBeforeHealth,
  createRowSearch,
  UNGROUPED_SENTINEL,
} from "../src/components/subscriptionManagerModel";
import {
  clearCommandHaystackCache,
  getCommandSearchEntry,
  type CommandAction,
} from "../src/components/commandCatalog";

test("buildFolderTreeIndex 正确构建并缓存两级索引，安全处理异常输入", () => {
  const folders = ["子二", "AI", "设计", "constructor", "子一", "孤立"];
  const parents: Record<string, string> = {
    子二: "AI",
    子一: "AI",
    // Invalid 3rd level and self-loop must be ignored
    设计: "子一",
    AI: "AI",
    孤立: "不存在",
  };

  const idx1 = buildFolderTreeIndex(folders, parents);
  const idx2 = buildFolderTreeIndex(folders, parents);
  expect(idx2).toBe(idx1);
  expect(indexFolders(folders, parents)).toBe(idx1);

  expect(idx1.topLevel).toEqual(["AI", "设计", "constructor", "孤立"]);
  expect(idx1.childrenByParent.get("AI")).toEqual(["子二", "子一"]);
  expect(idx1.parentByName.get("子二")).toBe("AI");
  expect(idx1.parentByName.get("设计")).toBe("");
  expect(idx1.hasChildrenSet.has("AI")).toBe(true);
  expect(idx1.hasChildrenSet.has("设计")).toBe(false);
  expect(idx1.siblingIndexByName.get("AI")).toBe(0);
  expect(idx1.siblingIndexByName.get("设计")).toBe(1);
  expect(idx1.siblingIndexByName.get("子二")).toBe(0);
  expect(idx1.siblingIndexByName.get("子一")).toBe(1);

  // All helpers delegate to the cached index
  expect(getTopLevelFolders(folders, parents)).toBe(idx1.topLevel);
  expect(getChildFolders("AI", folders, parents)).toBe(idx1.childrenByParent.get("AI"));
  expect(hasChildFolders("AI", folders, parents)).toBe(true);
  expect(hasChildFolders("孤立", folders, parents)).toBe(false);
  expect(getFolderScopeNames("AI", folders, parents)).toEqual(["AI", "子二", "子一"]);
  expect(flattenFoldersHierarchical(folders, parents)).toBe(idx1.flattened);

  // New array or parents reference creates a fresh cached index
  const idx3 = buildFolderTreeIndex([...folders], parents);
  expect(idx3).not.toBe(idx1);
  expect(idx3.topLevel).toEqual(idx1.topLevel);
});

test("buildFolderTreeIndex 在 2,000 个分组规模下保持线性性能", () => {
  const folders: string[] = [];
  const parents: Record<string, string> = {};
  for (let i = 0; i < 1000; i++) {
    const parent = `主题${i}`;
    const child = `子组${i}`;
    folders.push(child, parent); // intentionally place child before parent
    parents[child] = parent;
  }

  const start = performance.now();
  const idx = buildFolderTreeIndex(folders, parents);
  expect(idx.topLevel.length).toBe(1000);
  expect(idx.flattened.length).toBe(2000);
  expect(idx.hasChildrenSet.size).toBe(1000);

  for (let i = 0; i < 500; i++) {
    expect(hasChildFolders(`主题${i}`, folders, parents)).toBe(true);
    expect(getChildFolders(`主题${i}`, folders, parents)).toEqual([`子组${i}`]);
    expect(idx.siblingIndexByName.get(`主题${i}`)).toBe(i);
  }
  const elapsedMs = performance.now() - start;
  expect(elapsedMs).toBeLessThan(1000);
});

test("ZH_COLLATOR 在侧栏与订阅整理台实现稳定的中文与数字自然排序", () => {
  const items = [
    { subKey: "rss:10", title: "第10期", unread: 0, updatedAt: 0 },
    { subKey: "rss:2", title: "第2期", unread: 0, updatedAt: 0 },
    { subKey: "rss:a", title: "beta", unread: 0, updatedAt: 0 },
    { subKey: "rss:A", title: "Alpha", unread: 0, updatedAt: 0 },
  ];
  expect(sortSidebarItems(items, "name").map((i) => i.title)).toEqual([
    "Alpha",
    "beta",
    "第2期",
    "第10期",
  ]);

  const stats = new Map([
    ["第10期", { unread: 5, latestTs: 100 }],
    ["第2期", { unread: 5, latestTs: 100 }],
  ]);
  expect(sortSidebarFolders(["第10期", "第2期"], stats, "unread")).toEqual([
    "第2期",
    "第10期",
  ]);

  const rows = buildSubscribedRows({
    qiaomu: [],
    personal: [
      {
        id: "p-10",
        title: "周刊 10",
        url: "https://example.com/10",
        groupName: "AI",
        updatedAt: 1,
        unreadCount: 1,
        feedKind: "rss",
      },
      {
        id: "p-2",
        title: "周刊 2",
        url: "https://example.com/2",
        groupName: "子组",
        updatedAt: 1,
        unreadCount: 1,
        feedKind: "rss",
      },
      {
        id: "p-u",
        title: "未分组源",
        url: "https://example.com/u",
        groupName: "",
        updatedAt: 1,
        unreadCount: 12,
        feedKind: "rss",
      },
    ],
    shows: [],
    showGroups: {},
    obsidian: [],
    mutedIds: [],
  });
  const parents = { 子组: "AI" };
  const scopedAi = computeScopedBeforeHealth(rows, [], "all", "", "AI", parents);
  expect(createRowSearch(scopedAi, { kind: "all", health: "all", sort: "name" })("").map((r) => r.title)).toEqual([
    "周刊 2",
    "周刊 10",
  ]);
  expect(computeScopedBeforeHealth(rows, [], "all", "", UNGROUPED_SENTINEL, parents).map((r) => r.id)).toEqual([
    "p-u",
  ]);
  expect(computeHealthCounts(rows).noisy).toBe(1);
  expect(
    buildUnsubscribedRows([
      {
        id: "qm-1",
        name: "测试精选",
        originalName: "测试精选",
        customName: "",
        groupName: "",
        category: "rss",
        siteUrl: "https://example.com",
        enabled: true,
        subscribed: false,
        divider: "Newsletter",
      },
    ])[0]?.subscribed
  ).toBe(false);
});

test("commandCatalog 按稳定命令 id 缓存小写检索字段并在文案变化时刷新", () => {
  clearCommandHaystackCache();
  const baseCmd: CommandAction = {
    id: "cmd-cache-test",
    label: "Daily Briefing",
    group: "Navigation",
    keywords: "AI 简报",
    icon: "sun",
    run: () => {},
  };

  const first = getCommandSearchEntry(baseCmd);
  expect(first.title).toBe("daily briefing");
  expect(first.text).toBe("daily briefing navigation ai 简报");

  const sameCopy = getCommandSearchEntry({ ...baseCmd, run: () => {} });
  expect(sameCopy.title).toBe(first.title);
  expect(sameCopy.text).toBe(first.text);

  const renamed = getCommandSearchEntry({ ...baseCmd, label: "每日简报" });
  expect(renamed.title).toBe("每日简报");
  expect(renamed.text).toBe("每日简报 navigation ai 简报");

  clearCommandHaystackCache();
});

test("DiscoverManageTab 与 SubscriptionManager 虚拟化长订阅列表并按需加载未订阅目录", async () => {
  using app = await open("./SubscriptionManagement.tsx", {
    platform: "macos",
    locale: "zh-CN",
    storage: { "test.longCatalog": "1" },
  });
  await app.setViewport(1180, 820);
  await app.waitFor("id:sidebar-discover-btn");
  await app.press("id:sidebar-discover-btn");
  await app.waitFor("id:discover-tab-manage");
  await app.press("id:discover-tab-manage");
  await app.waitFor("id:discover-manage-list");

  // Wait briefly for initial viewport layout and check virtualization bounds
  await app.waitFor("text:城市深读 1 期");
  const mountedShowTexts = app.texts().filter((txt) => txt.startsWith("城市深读 "));
  expect(mountedShowTexts.length).toBeLessThan(120);
  expect(app.shows("text:城市深读 180 期")).toBe(false);

  // Open SubscriptionManager from sidebar menu and verify unsubscribed catalog tab loads lazily
  await app.press("id:sidebar-more-btn");
  await app.chooseMenuItem("管理订阅与分组…");
  await app.waitFor("id:feed-groups-dialog");
  await app.waitFor("id:sub-filter-unsubscribed");
  await app.press("id:sub-filter-unsubscribed");
  await app.waitFor("id:sub-restore-wechat-36kr");
});
