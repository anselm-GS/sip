/**
 * [INPUT]: WechatCatalogPanel、合成免费精选条目与 mock RPC。
 * [OUTPUT]: 提供未配置 API 与仅配置 EveryInfra 两种场景的公众号目录挂载夹具。
 * [POS]: WechatCatalogEveryInfra.test.tsx 的测试夹具。
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
import "../src/store/firstTouch";
import "../src/store/briefingVideo";
import { mount, Scroll, signal, Text, View } from "nsh";
import { Window } from "nsh/desktop";
import { sipApi } from "../src/api/client";
import { WechatCatalogPanel } from "../src/components/WechatCatalogPanel";
import { personalFeeds } from "../src/store/appStore";
import type { DiscoveryItem } from "../src/types";

const eiConfigured = signal(false);
const subscribedPayload = signal("");

const localItems: DiscoveryItem[] = [
  {
    id: "wx-local-1",
    name: "阮一峰的网络日志",
    subtitle: "科技周刊",
    description: "每周五分享值得记录的科技内容",
    url: "https://example.com/ruanyf.xml",
    collection: "wechat",
    tags: ["科技"],
    isVideo: false,
    hasDeep: false,
    kind: "rss",
  },
];

sipApi.searchWechatAccounts = async (keyword) => ({
  accounts: [
    {
      name: `${keyword}官方号`,
      biz: "",
      ghid: "gh_ei_fixture",
      wxid: "qiaomu_ei",
      ownerName: "",
      intro: "EveryInfra 检索结果",
      avatar: null,
      weekArticles: 0,
      fans: 0,
      source: "everyinfra",
    },
  ],
  cached: false,
  remainMoney: null,
  source: "everyinfra",
});

sipApi.subscribeWechatByName = async (opts) => {
  subscribedPayload.set(`${opts.name}|${opts.ghid ?? ""}`);
  const feed = {
    id: "feed-ei-1",
    title: opts.name,
    url: `wechat-mp://${opts.ghid || "fallback"}`,
    groupName: opts.group || "微信公众号",
    siteUrl: null,
    updatedAt: Date.now(),
    lastError: null,
    unreadCount: 3,
    feedKind: "rss" as const,
    platform: "wechat",
    handle: opts.ghid || "",
    avatarUrl: opts.avatar || null,
    createdAt: Date.now(),
    articleCount: 3,
    latestPublishedTs: Date.now(),
  };
  return {
    feed,
    count: 3,
    personalFeeds: [feed],
  };
};

mount(() => (
  <Window id="main" title="公众号 EveryInfra 回归" defaultSize={{ width: 920, height: 760 }}>
    <View class="flex-1 bg-background p-4 gap-3">
      <View class="flex-row items-center gap-2">
        <View
          testID="toggle-ei-on"
          role="button"
          onPress={() => {
            personalFeeds.set([]);
            eiConfigured.set(true);
          }}
        >
          <Text>启用EveryInfra</Text>
        </View>
        <Text>{`SUB_PAYLOAD:${subscribedPayload()}`}</Text>
      </View>
      <Scroll class="flex-1" contentClass="pb-6">
        <WechatCatalogPanel
          items={() => localItems}
          dajialaConfigured={() => false}
          everyinfraConfigured={() => eiConfigured()}
          renderFreeCard={(item) => (
            <View class="flex-1 rounded-xl border border-border bg-card p-3">
              <Text class="text-[13px] font-medium text-foreground">{item.name}</Text>
            </View>
          )}
        />
      </Scroll>
    </View>
  </Window>
));
