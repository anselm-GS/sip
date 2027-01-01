/**
 * [INPUT]: CommandSearchCanvas、EveryInfra 配置态与 mock 公众号搜索/订阅 RPC。
 * [OUTPUT]: 验证 Cmd+K 公众号候选行订阅成功后按钮立即切换为「已订阅」，再点可跳转打开该订阅。
 * [POS]: CommandWechatSubscribe.test.tsx 的测试夹具。
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
import "../src/store/firstTouch";
import "../src/store/briefingVideo";
import { mount, signal, Text, View } from "nsh";
import { Window } from "nsh/desktop";
import { sipApi } from "../src/api/client";
import { CommandSearchCanvas } from "../src/components/CommandSearchCanvas";
import { personalFeeds } from "../src/store/appStore";

personalFeeds.set([]);
const openedChannel = signal("");

sipApi.searchWechatAccounts = async (keyword) => ({
  accounts: [
    {
      name: keyword,
      biz: "",
      ghid: "gh_d1de99b0444d",
      wxid: "",
      ownerName: "",
      intro: "综合实体店",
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
  const feed = {
    id: "feed-wx-cmd-1",
    title: opts.name,
    url: "wechat-mp://MzI0MTI=",
    groupName: opts.group || "微信公众号",
    siteUrl: null,
    updatedAt: Date.now(),
    lastError: null,
    unreadCount: 2,
    feedKind: "rss" as const,
    platform: "wechat",
    handle: opts.ghid || "gh_d1de99b0444d",
    avatarUrl: null,
    createdAt: Date.now(),
    articleCount: 2,
    latestPublishedTs: Date.now(),
  };
  return {
    feed,
    count: 2,
    personalFeeds: [feed],
  };
};

mount(() => (
  <Window id="main" title="Cmd+K 公众号订阅回归" defaultSize={{ width: 920, height: 680 }}>
    <View class="flex-1 bg-background p-4 gap-3">
      <Text>{`OPENED:${openedChannel()}`}</Text>
      <CommandSearchCanvas
        query={() => "清清"}
        isLinkMode={() => false}
        libraryOnly={() => false}
        searchingLocal={() => false}
        searchingSocial={() => false}
        searchingMedia={() => false}
        searchingRss={() => false}
        loadingMoreScope={() => null}
        deepFetchedKeys={() => ({})}
        failedSources={() => ""}
        failedIn={() => false}
        waiting={() => false}
        onMeasureFilters={() => {}}
        onRetry={() => {}}
        knowledgeHits={() => []}
        knowledgeTotal={() => 0}
        mediaResults={() => []}
        socialResults={() => []}
        rssResults={() => []}
        qiaomuMatches={() => []}
        bookMatches={() => []}
        subscribingKey={() => null}
        everyinfraConfigured={() => true}
        wechatDajialaConfigured={() => false}
        onOpenLocalHit={() => {}}
        onPreviewTarget={() => {}}
        onSubscribeSource={() => {}}
        onOpenSubscribedChannel={(opts) => {
          openedChannel.set(`${opts.kind}|${opts.url}|${opts.title}`);
        }}
        onLoadMore={() => {}}
        onOpenBookDiscover={() => {}}
        onOpenFullDiscover={() => {}}
        onLinkSingleRead={() => {}}
        onLinkSubscribe={() => {}}
        onMeasureResults={() => {}}
      />
    </View>
  </Window>
));
