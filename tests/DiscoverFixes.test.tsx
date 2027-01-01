/**
 * [INPUT]: DiscoverFixesFixture, expect/open/test from "nsh/test", and pickRandomBatch from DiscoverView
 * [OUTPUT]: Regression tests for immediate ASR model download spinner/progress, full-catalog Discover blog/media shuffle, DiscoverSourceCard avatar fallback, and full-card clickability of DiscoverEditorialHero spotlight
 * [POS]: Automated regression suite for Discover UX fixes
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
import { expect, open, test } from "nsh/test";
import { pickRandomBatch } from "../src/components/DiscoverView";

test("点击下载本机模型后立即进入加载态并实时更新下载百分比", async () => {
  using app = await open("./DiscoverFixesFixture.tsx", { locale: "zh-CN" });
  const btn = "id:asr-model-download-tinyasr-zh";
  await app.waitFor(btn);
  await app.press(btn);
  await app.waitFor("id:asr-model-progress-tinyasr-zh");
  expect(app.accessibility(btn)?.busy).toBe(true);
  await app.waitUntil(() => app.texts(btn).join(" ").includes("42%"), { timeout: 1500 });
  await app.waitUntil(() => app.texts("id:asr-model-progress-tinyasr-zh").join(" ").includes("30.6 / 36.0 MB"), { timeout: 1500 });
  expect(app.texts(btn).join(" ")).toContain("85%");
});

test("发现页独立博客与重点播客换一批从全库抽取并避开当前批次", async () => {
  const pool = Array.from({ length: 20 }, (_, i) => ({ id: `b-${i}`, url: `https://b${i}.test` }));
  const first = pool.slice(0, 6);
  const exclude = new Set(first.map((x) => x.url));
  const next = pickRandomBatch(pool, 6, exclude, (x) => x.url);
  expect(next.length).toBe(6);
  expect(next.every((x) => !exclude.has(x.url))).toBe(true);

  using app = await open("./DiscoverFixesFixture.tsx", { locale: "zh-CN" });
  await app.setViewport(1100, 900);
  await app.press("id:fixture-mode-discover");
  await app.waitFor("id:discover-overview-blogs-shuffle");
  await app.waitFor("text:独立博客 1");
  await app.press("id:discover-overview-blogs-shuffle");
  await app.waitFor("text:独立博客 24");
  expect(app.shows("text:独立博客 1")).toBe(false);

  await app.waitFor("id:discover-overview-media-shuffle");
  await app.press("id:discover-overview-media-shuffle");
  await app.wait(100);
  expect(app.shows("id:discover-overview-media-shuffle")).toBe(true);
});

test("DiscoverSourceCard 有头像时保留兜底占位，无头像时显示首字徽章", async () => {
  using app = await open("./DiscoverFixesFixture.tsx", { locale: "zh-CN" });
  await app.press("id:fixture-mode-avatar");
  await app.waitFor("id:avatar-card-with-url");
  await app.waitFor("id:avatar-card-empty");
  expect(app.texts("id:avatar-card-empty").join(" ")).toContain("无");
  expect(app.texts("id:avatar-card-with-url").join(" ")).toContain("新智元");
});

test("发现页群星闪耀时主视觉整卡可点，分页控件独立不触发跳转", async () => {
  using app = await open("./DiscoverFixesFixture.tsx", { locale: "zh-CN" });
  await app.setViewport(1100, 900);
  await app.press("id:fixture-mode-discover");
  await app.waitFor("id:discover-hero-spotlight");
  expect(app.accessibility("id:discover-hero-spotlight")?.role).toBe("button");

  await app.press("id:discover-hero-next");
  await app.waitFor("text:编辑推荐书单");
  expect(app.shows("id:discover-hero-spotlight")).toBe(true);

  await app.press("id:discover-hero-dot-0");
  await app.waitFor("text:群星闪耀时");
  expect(app.shows("id:discover-hero-spotlight")).toBe(true);

  await app.press("id:discover-hero-pagination", { position: { x: 2, y: 2 } });
  await app.wait(100);
  expect(app.shows("id:discover-hero-spotlight")).toBe(true);

  const box = app.layout("id:discover-hero-spotlight")!;
  await app.press("id:discover-hero-spotlight", {
    position: { x: Math.round(box.width * 0.85), y: 40 },
  });
  await app.waitFor("id:discover-luminaries-tab");

  await app.press("id:discover-tab-overview");
  await app.waitFor("id:discover-hero-cta-luminaries");
  await app.press("id:discover-hero-cta-luminaries");
  await app.waitFor("id:discover-luminaries-tab");
});
