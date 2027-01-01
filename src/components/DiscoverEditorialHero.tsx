/**
 * [INPUT]: 依赖 DiscoverArtwork 的主视觉与 TED 黑猫插画、resolveFontFamily("Noto Serif SC")、motion 令牌与 Icons。
 * [OUTPUT]: 导出 DiscoverEditorialHero，渲染探索发现页 2:1 非对称编辑主视觉（左 3 帧整卡可点轮播精选 + 独立分页浮层 + 右暖橘 TED 黑猫入口卡）。
 * [POS]: 探索发现首页顶部视觉锚点；宽度 < 790 时自动转为上下堆叠布局，保持零悬停抖动。
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
import { Canvas, Image, reduceMotion, signal, Text, View } from "nsh";
import { resolveFontFamily } from "../utils/fonts";
import { SIP_EASE_SNAPPY, sipButtonTransition, sipPressStyle } from "../utils/motion";
import { DISCOVER_HERO_IMAGES } from "./DiscoverArtwork";
import { ArrowUpRight, ChevronLeft, ChevronRight, Ico } from "./Icons";
import { SipTooltip } from "./SipTooltip";

export type DiscoverHeroTab = "luminaries" | "books" | "media";

interface HeroSlide {
  key: DiscoverHeroTab;
  kicker: string;
  title: string;
  subtitle: string;
  cta: string;
  bg: string;
  rgb: string;
  accent: string;
  subtitleColor: string;
  image: typeof DISCOVER_HERO_IMAGES.luminaries;
}

const HERO_SLIDES: readonly HeroSlide[] = [
  {
    key: "luminaries",
    kicker: "深度人物",
    title: "群星闪耀时",
    subtitle: "向顶级头脑直接学习",
    cta: "进入人物档案",
    bg: "#071537",
    rgb: "7,21,55",
    accent: "#FFB568",
    subtitleColor: "#E3E9FF",
    image: DISCOVER_HERO_IMAGES.luminaries,
  },
  {
    key: "books",
    kicker: "编辑精选",
    title: "编辑推荐书单",
    subtitle: "古人下班以后的闲情",
    cta: "浏览本期书单",
    bg: "#0F2B28",
    rgb: "15,43,40",
    accent: "#F4BE82",
    subtitleColor: "#DCEEEB",
    image: DISCOVER_HERO_IMAGES.books,
  },
  {
    key: "media",
    kicker: "声音精选",
    title: "深度对谈 · 独立播客",
    subtitle: "把三小时留给好问题",
    cta: "探索独立播客",
    bg: "#1F1319",
    rgb: "31,19,25",
    accent: "#FFA872",
    subtitleColor: "#F2DFE8",
    image: DISCOVER_HERO_IMAGES.podcasts,
  },
] as const;

export function DiscoverEditorialHero(props: {
  onOpenTab: (tab: DiscoverHeroTab) => void;
  onOpenTed: () => void;
}) {
  const width = signal(990);
  const activeIndex = signal(0);
  const serifFont = resolveFontFamily("Noto Serif SC");

  const stacked = () => width() < 790;
  const narrow = () => width() < 520;
  const leftHeight = () => (narrow() ? 170 : 208);
  const rightHeight = () => (stacked() ? (narrow() ? 132 : 140) : 208);
  const current = () => HERO_SLIDES[activeIndex()] ?? HERO_SLIDES[0];

  function stepSlide(delta: number) {
    const total = HERO_SLIDES.length;
    activeIndex.set((activeIndex() + delta + total) % total);
  }

  return (
    <View
      testID="discover-editorial-hero"
      onLayout={(e) => {
        const w = e.bounds.size.width;
        if (w > 0) width.set(Math.floor(w));
      }}
      class={stacked() ? "flex-col gap-3" : "flex-row gap-4"}
    >
      {/* Left 2/3 spotlight carousel */}
      <View
        class="relative"
        style={{
          height: leftHeight(),
          flexGrow: 2,
          flexBasis: stacked() ? undefined : 0,
        }}
      >
        <View
          testID="discover-hero-spotlight"
          role="button"
          accessibilityLabel={current().title}
          onPress={() => props.onOpenTab(current().key)}
          activeStyle={sipPressStyle(false, 0.99)}
          class="relative flex-1 overflow-hidden rounded-2xl justify-center hover:opacity-95"
          style={{
            backgroundColor: current().bg,
            borderCurve: "continuous",
            cursor: "pointer",
            ...sipButtonTransition(),
          }}
        >
          {/* Cross-fading full-bleed backgrounds with left-edge protective Canvas scrim */}
          {HERO_SLIDES.map((slide, idx) => {
            const isActive = () => activeIndex() === idx;
            return (
              <View
                class="absolute inset-0"
                style={{
                  opacity: isActive() ? 1 : 0,
                  pointerEvents: "none",
                  transitionProperty: reduceMotion() ? "none" : "opacity",
                  transitionDuration: reduceMotion() ? 0 : 260,
                  transitionTimingFunction: SIP_EASE_SNAPPY,
                }}
              >
                <Image
                  src={slide.image}
                  fadeDuration={0}
                  class="absolute inset-0"
                  style={{
                    width: "100%",
                    height: "100%",
                    objectFit: "cover",
                    objectPosition: "right",
                  }}
                />
                <Canvas
                  class="absolute inset-0"
                  style={{ width: "100%", height: "100%" }}
                  draw={(c, bounds) => {
                    const g = c.createLinearGradient(0, 0, bounds.width, 0);
                    g.addColorStop(0, `rgba(${slide.rgb},0.94)`);
                    g.addColorStop(0.32, `rgba(${slide.rgb},0.82)`);
                    g.addColorStop(0.58, `rgba(${slide.rgb},0.42)`);
                    g.addColorStop(0.84, `rgba(${slide.rgb},0)`);
                    g.addColorStop(1, `rgba(${slide.rgb},0)`);
                    c.fillStyle = g;
                    c.fillRect(0, 0, bounds.width, bounds.height);
                  }}
                />
              </View>
            );
          })}

          {/* Foreground editorial copy + visual CTA pill */}
          <View
            class="gap-1.5 items-start"
            style={{
              paddingLeft: narrow() ? 18 : 26,
              paddingRight: 20,
              width: narrow() ? "88%" : "64%",
            }}
          >
            <View class="gap-1.5">
              <Text
                class="text-[11px] font-semibold tracking-wider"
                style={{ color: current().accent }}
              >
                {current().kicker}
              </Text>
              <Text
                class="font-bold text-white line-clamp-1"
                style={{
                  fontFamily: serifFont,
                  fontSize: narrow() ? 21 : width() < 940 ? 23 : 26,
                }}
              >
                {current().title}
              </Text>
              <Text
                class="text-[12.5px] leading-[19px] line-clamp-2"
                style={{ color: current().subtitleColor }}
              >
                {current().subtitle}
              </Text>
            </View>

            <View
              testID={`discover-hero-cta-${current().key}`}
              class="flex-row items-center gap-1.5 rounded-full bg-white px-4 py-2 mt-2"
            >
              <Text class="text-[12.5px] font-semibold text-black">
                {current().cta}
              </Text>
              <Ico icon={ArrowUpRight} class="text-black" size={13} />
            </View>
          </View>
        </View>

        {/* Bottom-right floating pagination pill (sibling so clicks never trigger card navigation) */}
        <View
          testID="discover-hero-pagination"
          onPress={() => {}}
          focusable={false}
          class="absolute flex-row items-center gap-1 rounded-full bg-black/40 border border-white/15 px-1.5 py-1"
          style={{ right: 14, bottom: 14, pointerEvents: "auto" }}
        >
          <View
            testID="discover-hero-prev"
            role="button"
            accessibilityLabel="上一张精选"
            tooltip={<SipTooltip label="上一张" />}
            onPress={() => stepSlide(-1)}
            style={{ cursor: "pointer", ...sipButtonTransition() }}
            class="w-6 h-6 items-center justify-center rounded-full hover:bg-white/15 active:opacity-70"
          >
            <Ico icon={ChevronLeft} size={13} class="text-white" />
          </View>

          <View class="flex-row items-center gap-1.5 px-1">
            {HERO_SLIDES.map((slide, idx) => {
              const selected = () => activeIndex() === idx;
              return (
                <View
                  testID={`discover-hero-dot-${idx}`}
                  role="button"
                  accessibilityLabel={slide.title}
                  accessibilityState={{ selected: selected() }}
                  tooltip={<SipTooltip label={slide.title} />}
                  onPress={() => activeIndex.set(idx)}
                  style={{ cursor: "pointer" }}
                  class="h-4 items-center justify-center"
                >
                  <View
                    style={{
                      width: selected() ? 16 : 5,
                      height: 5,
                      borderRadius: 3,
                      backgroundColor: selected()
                        ? "#FFFFFF"
                        : "rgba(255,255,255,0.45)",
                      transitionProperty: reduceMotion()
                        ? "none"
                        : "width, background-color",
                      transitionDuration: reduceMotion() ? 0 : 180,
                      transitionTimingFunction: SIP_EASE_SNAPPY,
                    }}
                  />
                </View>
              );
            })}
          </View>

          <View
            testID="discover-hero-next"
            role="button"
            accessibilityLabel="下一张精选"
            tooltip={<SipTooltip label="下一张" />}
            onPress={() => stepSlide(1)}
            style={{ cursor: "pointer", ...sipButtonTransition() }}
            class="w-6 h-6 items-center justify-center rounded-full hover:bg-white/15 active:opacity-70"
          >
            <Ico icon={ChevronRight} size={13} class="text-white" />
          </View>
        </View>
      </View>

      {/* Right 1/3 warm-tangerine Sip cat x TED Talks card */}
      <View
        testID="discover-hero-ted"
        role="button"
        accessibilityLabel="TED 思想演讲厅"
        onPress={props.onOpenTed}
        activeStyle={sipPressStyle(false, 0.99)}
        class="relative overflow-hidden rounded-2xl items-start justify-center hover:opacity-95"
        style={{
          height: rightHeight(),
          flexGrow: 1,
          flexBasis: stacked() ? undefined : 0,
          paddingLeft: stacked() ? 18 : 22,
          paddingRight: 16,
          backgroundColor: "#FFB679",
          borderCurve: "continuous",
          cursor: "pointer",
          ...sipButtonTransition(),
        }}
      >
        <Image
          src={DISCOVER_HERO_IMAGES.tedCat}
          fadeDuration={0}
          class="absolute bottom-0 right-0"
          style={{
            width: stacked() ? 210 : "100%",
            height: "100%",
            objectFit: "cover",
            objectPosition: "right",
            pointerEvents: "none",
          }}
        />
        <Canvas
          class="absolute inset-0"
          style={{ width: "100%", height: "100%", pointerEvents: "none" }}
          draw={(c, bounds) => {
            const g = c.createLinearGradient(0, 0, bounds.width, 0);
            if (stacked()) {
              g.addColorStop(0, "#FFB679");
              g.addColorStop(0.55, "#FFB679");
              g.addColorStop(0.8, "rgba(255,182,121,0)");
              g.addColorStop(1, "rgba(255,182,121,0)");
            } else {
              g.addColorStop(0, "#FFB679");
              g.addColorStop(0.36, "rgba(255,182,121,0.92)");
              g.addColorStop(0.62, "rgba(255,182,121,0.18)");
              g.addColorStop(0.82, "rgba(255,182,121,0)");
              g.addColorStop(1, "rgba(255,182,121,0)");
            }
            c.fillStyle = g;
            c.fillRect(0, 0, bounds.width, bounds.height);
          }}
        />

        <View
          class="gap-1.5 items-start"
          style={{ width: stacked() ? "62%" : "60%" }}
        >
          <If when={!stacked()}>
            <Text
              class="text-[11px] font-semibold tracking-wider"
              style={{ color: "#71320F" }}
            >
              每日精选
            </Text>
          </If>
          <Text
            class="font-bold line-clamp-2"
            style={{
              fontFamily: serifFont,
              fontSize: stacked() ? 18 : 21,
              color: "#29180D",
            }}
          >
            TED 思想演讲厅
          </Text>
          <Text
            class="text-[12px] leading-[17px] line-clamp-1"
            style={{ color: "#5C2C12" }}
          >
            官方双语字幕 · 每日更新
          </Text>
          <View
            class="flex-row items-center gap-1.5 rounded-full px-3.5 py-1.5 mt-1.5"
            style={{ backgroundColor: "#291B16" }}
          >
            <Text class="text-[12px] font-medium text-white">
              浏览全部演讲
            </Text>
            <Ico icon={ArrowUpRight} class="text-white" size={13} />
          </View>
        </View>
      </View>
    </View>
  );
}
