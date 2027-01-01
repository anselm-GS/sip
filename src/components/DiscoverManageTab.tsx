/**
 * [INPUT]: appStore 提供三类来源与跳转。SubscriptionRemoveDialog 确认单条退订。
 * [OUTPUT]: DiscoverManageTab 合并筛选文件夹、订阅源和节目，并以单一虚拟化 List（viewport="parent"）渲染订阅源与音视频节目分组清单。零结果只提示一次。
 * [POS]: 探索发现的订阅清单。复用设置的目录编辑与退订保护。
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
import { computed, Image, List, signal, Text, View } from "nsh";
import {
  subscribedShows,
  obsidianSources,
  openSettingsPage,
  personalFeeds,
  selectChannel,
} from "../store/appStore";
import type { MediaShow, PersonalFeed } from "../types";
import { requestSubscriptionRemoval } from "./SubscriptionRemoveDialog";
import { Headphones, Trash2, Tv } from "./Icons";
import {
  DiscoverFilterInput,
  DiscoverMonogram,
  DiscoverSectionHeader,
  formatCleanHost,
} from "./DiscoverPrimitives";
import { SettingsObsidianSection } from "./SettingsObsidianPanel";
import { t } from "../utils/i18n";
import { SipEmptyState } from "./SipEmptyState";
import { SipButton } from "./SipButton";

type Kind = "all" | "rss" | "media" | "local";

type ManageHeaderRow = {
  key: string;
  kind: "header";
  title: string;
  spacerTop: boolean;
};

type ManageFeedRow = {
  key: string;
  kind: "feed";
  feed: PersonalFeed;
  isFirst: boolean;
  isLast: boolean;
};

type ManageShowRow = {
  key: string;
  kind: "show";
  show: MediaShow;
  isFirst: boolean;
  isLast: boolean;
};

type ManageListRow = ManageHeaderRow | ManageFeedRow | ManageShowRow;

export function DiscoverManageTab(props: { browse: () => void }) {
  const filterQuery = signal("");
  const kindFilter = signal<Kind>("all");

  const trimmed = computed(() => filterQuery().trim().toLowerCase());

  const filteredFeeds = computed(() => {
    const q = trimmed();
    const list = personalFeeds();
    if (!q) return list;
    return list.filter(
      (f) =>
        f.title.toLowerCase().includes(q) ||
        f.url.toLowerCase().includes(q) ||
        (f.groupName ?? "").toLowerCase().includes(q),
    );
  });

  const filteredShows = computed(() => {
    const q = trimmed();
    const list = subscribedShows();
    if (!q) return list;
    return list.filter(
      (s) =>
        s.title.toLowerCase().includes(q) ||
        (s.author ?? "").toLowerCase().includes(q) ||
        s.feedUrl.toLowerCase().includes(q),
    );
  });

  const filteredFolders = computed(() => {
    const q = trimmed();
    return !q ? obsidianSources() : obsidianSources().filter(s =>
      s.name.toLowerCase().includes(q) || s.folderPath.toLowerCase().includes(q),
    );
  });
  const hasFeeds = () => (kindFilter() === "all" || kindFilter() === "rss") && filteredFeeds().length > 0;
  const hasShows = () => (kindFilter() === "all" || kindFilter() === "media") && filteredShows().length > 0;
  const hasFolders = () => (kindFilter() === "all" || kindFilter() === "local") && filteredFolders().length > 0;
  const total = computed(() => filteredFeeds().length + filteredShows().length + filteredFolders().length);
  const manageRows = computed<ManageListRow[]>(() => {
    const rows: ManageListRow[] = [];
    const showFeeds = hasFeeds();
    const showShows = hasShows();
    if (showFeeds) {
      const feeds = filteredFeeds();
      rows.push({
        key: "header:feeds",
        kind: "header",
        title: t("discover.filterFeeds"),
        spacerTop: false,
      });
      const lastIdx = feeds.length - 1;
      for (let i = 0; i < feeds.length; i++) {
        const feed = feeds[i]!;
        rows.push({
          key: `feed:${feed.id}`,
          kind: "feed",
          feed,
          isFirst: i === 0,
          isLast: i === lastIdx,
        });
      }
    }
    if (showShows) {
      const shows = filteredShows();
      rows.push({
        key: "header:shows",
        kind: "header",
        title: t("discover.filterShows"),
        spacerTop: showFeeds,
      });
      const lastIdx = shows.length - 1;
      for (let i = 0; i < shows.length; i++) {
        const show = shows[i]!;
        rows.push({
          key: `show:${show.id}`,
          kind: "show",
          show,
          isFirst: i === 0,
          isLast: i === lastIdx,
        });
      }
    }
    return rows;
  });
  const filters: [Kind, Parameters<typeof t>[0], () => number][] = [
    ["all", "discover.filterAll", total],
    ["rss", "discover.filterFeeds", () => filteredFeeds().length],
    ["media", "discover.filterShows", () => filteredShows().length],
    ["local", "discover.filterLocal", () => filteredFolders().length],
  ];
  function reset() {
    filterQuery.set("");
    kindFilter.set("all");
  }

  return (
    <View class="flex-col gap-5">
      <View class="flex-row flex-wrap items-center justify-between gap-2.5">
        <View class="flex-row flex-wrap items-center gap-1">
          {filters.map(([id, key, count]) => {
            const on = () => kindFilter() === id;
            return (
              <View
                testID={`discover-manage-${id}`}
                role="button" accessibilityState={{ selected: on() }}
                accessibilityLabel={`${t(key)} ${count()}`}
                onPress={() => kindFilter.set(id)}
                style={{ cursor: "pointer", height: 32 }}
                class={`flex-row items-center gap-1.5 rounded-lg px-2.5 ${on() ? "bg-primary/10" : "hover:bg-accent active:opacity-75"}`}
              >
                <Text class={on() ? "text-[13px] font-semibold text-primary" : "text-[13px] text-foreground"}>
                  {t(key)}
                </Text>
                <Text class={on() ? "text-[12px] text-primary" : "text-[12px] text-muted-foreground"}>{count()}</Text>
              </View>
            );
          })}
        </View>
        <View class="flex-row items-center gap-1.5">
          <DiscoverFilterInput testID="discover-manage-filter" value={filterQuery}
            onChange={v => filterQuery.set(v)} placeholder={() => t("discover.filterHint")} width={226} />
          <SipButton size="sm" variant="ghost" label={() => t("discover.filterBatch")}
            onPress={() => openSettingsPage("feeds")} />
        </View>
      </View>
      <If when={!hasFeeds() && !hasShows() && !hasFolders()}>
        <SipEmptyState compact kind="compass"
          title={t(trimmed() ? "discover.filterEmpty" : "discover.manageEmpty")}
          primaryAction={trimmed() || kindFilter() !== "all"
            ? { testID: "discover-manage-reset", label: t("discover.reset"), onPress: reset }
            : { testID: "discover-manage-browse", label: t("discover.browse"), onPress: props.browse }} />
      </If>
      <If when={hasFolders()}>
        <SettingsObsidianSection compact sources={filteredFolders} />
      </If>
      <If when={manageRows().length > 0}>
        <List
          testID="discover-manage-list"
          viewport="parent"
          each={manageRows()}
          estimatedItemSize={54}
          keyExtractor={(row) => row.key}
        >
          {(item) => (
            <View>
              <If when={item().kind === "header" ? (item() as ManageHeaderRow) : null}>
                {(hdr) => (
                  <View class={hdr().spacerTop ? "pt-5 pb-2.5" : "pb-2.5"}>
                    <DiscoverSectionHeader title={hdr().title} />
                  </View>
                )}
              </If>
              <If when={item().kind === "feed" ? (item() as ManageFeedRow) : null}>
                {(row) => (
                  <View
                    class={`flex-row items-center justify-between gap-3 px-4 py-2.5 bg-card border-x border-border hover:bg-accent ${
                      row().isFirst ? "rounded-t-xl border-t" : "border-t"
                    } ${row().isLast ? "rounded-b-xl border-b" : ""}`}
                  >
                    <View
                      onPress={() =>
                        void selectChannel({
                          mode: row().feed.feedKind === "social" ? "social" : "personal",
                          feedId: row().feed.id,
                          label: row().feed.title,
                        })
                      }
                      role="button"
                      accessibilityLabel={row().feed.title}
                      style={{ cursor: "pointer" }}
                      class="flex-1 min-w-0 flex-row items-center gap-3 overflow-hidden active:opacity-75"
                    >
                      <DiscoverMonogram
                        name={row().feed.title}
                        size={32}
                        tone={row().feed.platform === "wechat" ? "wechat" : "auto"}
                      />
                      <View class="flex-1 min-w-0 flex-col gap-0.5 overflow-hidden">
                        <View class="flex-row items-center gap-1.5 min-w-0">
                          <Text class="line-clamp-1 text-[13.5px] font-medium text-foreground shrink">
                            {row().feed.title}
                          </Text>
                          <If when={Boolean(row().feed.groupName)}>
                            <View class="rounded-md bg-muted px-1.5 py-0.5" style={{ flexShrink: 0 }}>
                              <Text class="text-[10px] text-muted-foreground">{row().feed.groupName}</Text>
                            </View>
                          </If>
                        </View>
                        <Text class="line-clamp-1 text-[11.5px] text-muted-foreground">
                          {formatCleanHost(row().feed.url)}
                        </Text>
                      </View>
                    </View>
                    <SipButton
                      testID={`discover-remove-feed-${row().feed.id}`}
                      size="sm"
                      variant="ghost"
                      icon={Trash2}
                      label={() => t("discover.removeShort")}
                      onPress={() =>
                        requestSubscriptionRemoval({
                          kind: "feed",
                          id: row().feed.id,
                          title: row().feed.title,
                        })
                      }
                    />
                  </View>
                )}
              </If>
              <If when={item().kind === "show" ? (item() as ManageShowRow) : null}>
                {(row) => (
                  <View
                    class={`flex-row items-center justify-between gap-3 px-4 py-2.5 bg-card border-x border-border hover:bg-accent ${
                      row().isFirst ? "rounded-t-xl border-t" : "border-t"
                    } ${row().isLast ? "rounded-b-xl border-b" : ""}`}
                  >
                    <View
                      onPress={() =>
                        void selectChannel({
                          mode: "media",
                          showId: row().show.id,
                          label: row().show.title,
                        })
                      }
                      role="button"
                      accessibilityLabel={row().show.title}
                      style={{ cursor: "pointer" }}
                      class="flex-1 min-w-0 flex-row items-center gap-3 overflow-hidden active:opacity-75"
                    >
                      <If
                        when={Boolean(row().show.cover)}
                        else={
                          <DiscoverMonogram
                            name={row().show.title}
                            icon={
                              row().show.kind === "youtube" || row().show.kind === "bilibili"
                                ? Tv
                                : Headphones
                            }
                            size={32}
                            tone="neutral"
                          />
                        }
                      >
                        <Image
                          src={row().show.cover!}
                          class="rounded-lg bg-muted object-cover border border-border/60"
                          style={{ width: 32, height: 32, flexShrink: 0 }}
                        />
                      </If>
                      <View class="flex-1 min-w-0 flex-col gap-0.5 overflow-hidden">
                        <Text class="line-clamp-1 text-[13.5px] font-medium text-foreground">
                          {row().show.title}
                        </Text>
                        <Text class="line-clamp-1 text-[11.5px] text-muted-foreground">
                          {[row().show.author, formatCleanHost(row().show.feedUrl)]
                            .filter(Boolean)
                            .join(" · ")}
                        </Text>
                      </View>
                    </View>
                    <SipButton
                      testID={`discover-remove-show-${row().show.id}`}
                      size="sm"
                      variant="ghost"
                      icon={Trash2}
                      label={() => t("discover.removeShort")}
                      onPress={() =>
                        requestSubscriptionRemoval({
                          kind: "show",
                          id: row().show.id,
                          title: row().show.title,
                        })
                      }
                    />
                  </View>
                )}
              </If>
            </View>
          )}
        </List>
      </If>
    </View>
  );
}
