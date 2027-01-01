/**
 * [INPUT]: SettingsAsrSection, DiscoverSourceCard, DiscoverView, sipApi, appStore signals, and nsh mount/Window
 * [OUTPUT]: Isolated test harness for verifying immediate ASR model download spinner/progress, DiscoverSourceCard avatar fallback, and DiscoverView full-catalog shuffle
 * [POS]: Companion fixture for tests/DiscoverFixes.test.tsx
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
import { mount, signal, Text, View } from "nsh";
import { Window } from "nsh/desktop";
import { sipApi } from "../src/api/client";
import { DiscoverSourceCard } from "../src/components/DiscoverPrimitives";
import { DiscoverView } from "../src/components/DiscoverView";
import { SettingsAsrSection } from "../src/components/SettingsVoicePanel";
import { activeTasks, unifiedSettings } from "../src/store/appStore";
import type { DiscoveryItem, UnifiedSettings } from "../src/types";

const BLOG_POOL: DiscoveryItem[] = Array.from({ length: 24 }, (_, i) => ({
  id: `blog-${i}`,
  name: `独立博客 ${i + 1}`,
  subtitle: "独立博客",
  description: `测试博客简介 ${i + 1}`,
  collection: "blogs",
  kind: "rss",
  url: `https://blog${i + 1}.example.com/feed.xml`,
  site: `https://blog${i + 1}.example.com/`,
  tags: ["技术"],
  cover: null,
  isVideo: false,
  hasDeep: false,
}));

const MEDIA_POOL: DiscoveryItem[] = Array.from({ length: 16 }, (_, i) => ({
  id: `media-${i}`,
  name: `节目 ${i + 1}`,
  subtitle: `主播 ${i + 1}`,
  description: `测试节目简介 ${i + 1}`,
  collection: "media",
  kind: "media",
  url: `https://media${i + 1}.example.com/feed.xml`,
  site: null,
  tags: ["AI"],
  cover: null,
  isVideo: i % 2 === 1,
  hasDeep: false,
}));

const FEATURED_POOL: DiscoveryItem[] = BLOG_POOL.slice(0, 10).map((b, i) => ({
  ...b,
  id: `featured-${i}`,
  collection: "featured" as const,
}));

let shuffleCalls = 0;

const origDownload = sipApi.downloadAsrModel;
sipApi.downloadAsrModel = async (id: string) => {
  setTimeout(() => {
    activeTasks.set([
      {
        id: `model:${id}`,
        kind: "model",
        stage: "downloading",
        progress: 0.42,
        message: `下载模型 ${id}: 15.1 / 36.0 MB`,
        done: false,
        updatedAt: Date.now(),
      },
    ]);
  }, 150);
  setTimeout(() => {
    activeTasks.set([
      {
        id: `model:${id}`,
        kind: "model",
        stage: "downloading",
        progress: 0.85,
        message: `下载模型 ${id}: 30.6 / 36.0 MB`,
        done: false,
        updatedAt: Date.now(),
      },
    ]);
  }, 500);
  return { taskId: `model:${id}` };
};
void origDownload;

sipApi.queryDiscovery = async (collection, query, limit = 60, offset = 0, options) => {
  if (collection === "media") return { items: MEDIA_POOL, total: MEDIA_POOL.length };
  if (collection === "featured") return { items: FEATURED_POOL, total: FEATURED_POOL.length };
  if (collection === "wechat") return { items: [], total: 0 };
  if (collection === "blogs") {
    if (options?.shuffle) {
      shuffleCalls++;
      const exclude = new Set(options.excludeUrls ?? []);
      const filtered = BLOG_POOL.filter((b) => !exclude.has(b.url));
      const start = Math.min(filtered.length - Math.min(limit, filtered.length), Math.max(0, filtered.length - 6));
      return { items: filtered.slice(start, start + limit), total: BLOG_POOL.length };
    }
    void query;
    return { items: BLOG_POOL.slice(offset, offset + limit), total: BLOG_POOL.length };
  }
  return { items: [], total: 0 };
};

sipApi.getSocialConfig = async () => ({} as never);
sipApi.searchSocialPeople = async () => ({ results: [] } as never);
sipApi.getStarterPacks = async () => ({ packs: [] });
sipApi.getReadwiseLeaderboard = async () => ({ items: [], total: 0, catalogTotal: 0, mode: "threads", sourceUrl: "" });
sipApi.listLuminaries = async () => ({ items: [] } as never);
sipApi.getWechatCircuitStatus = async () => ({ open: false, retryAfterSecs: 0 } as never);
sipApi.bootstrap = async () => ({} as never);
sipApi.getSettings = async () => unifiedSettings()!;
sipApi.tasks = async () => ({ tasks: activeTasks() });

const settingsStub: UnifiedSettings = {
  subcast: { asrEngine: "local", asrModel: "tinyasr-zh" },
  useCohere: false,
  providers: [],
  asrPresets: [],
  localModels: [
    {
      id: "tinyasr-zh",
      name: "TinyASR 中文极速（轻量化）",
      sizeMb: 36,
      note: "36 MB 零依赖内置引擎",
      installed: false,
      engine: "tinyasr",
    },
  ],
} as unknown as UnifiedSettings;

unifiedSettings.set(settingsStub);
activeTasks.set([]);

const mode = signal<"voice" | "discover" | "avatar">("voice");

mount(() => (
  <Window id="discover-fixes-fixture" title="DiscoverFixesFixture">
    <View class="flex-1 p-4 gap-3">
      <View class="flex-row gap-2">
        <View testID="fixture-mode-voice" role="button" class="px-2 py-1" onPress={() => mode.set("voice")}>
          <Text>voice</Text>
        </View>
        <View testID="fixture-mode-discover" role="button" class="px-2 py-1" onPress={() => mode.set("discover")}>
          <Text>discover</Text>
        </View>
        <View testID="fixture-mode-avatar" role="button" class="px-2 py-1" onPress={() => mode.set("avatar")}>
          <Text>avatar</Text>
        </View>
      </View>
      <If when={mode() === "voice"}>
        <SettingsAsrSection />
      </If>
      <If when={mode() === "discover"}>
        <DiscoverView register={() => {}} />
      </If>
      <If when={mode() === "avatar"}>
        <View testID="avatar-card-with-url">
          <DiscoverSourceCard
            title="新智元"
            avatar="http://127.0.0.1:9999/discover-avatar?platform=wechat&key=abc&token=t"
            monogramTone="wechat"
            subscribed={() => false}
            busy={() => false}
            onPreview={() => {}}
            onSubscribe={() => {}}
          />
        </View>
        <View testID="avatar-card-empty">
          <DiscoverSourceCard
            title="无头像账号"
            avatar={null}
            monogramTone="accent"
            subscribed={() => false}
            busy={() => false}
            onPreview={() => {}}
            onSubscribe={() => {}}
          />
        </View>
        <View testID="fixture-shuffle-calls">
          <>{() => String(shuffleCalls)}</>
        </View>
      </If>
    </View>
  </Window>
));
