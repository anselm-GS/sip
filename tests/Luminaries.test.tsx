/**
 * [INPUT]: LuminariesFixture.tsx with deterministic in-memory sipApi stubs.
 * [OUTPUT]: verifies 「人物」directory wall, domain filter, follow toggle, magazine masthead + fixed platform chips, 4 crisp underline tabs (人物百科 / 动态与文章 / 访谈与视频 / 相关书籍), FxEmbed + Blog RSS + Bluesky feed, screening room alt sources, book jacket card + 站内找书, and custom person creation
 * [POS]: Headless NSH UI test suite for 「人物（Luminaries V2）」
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
import { expect, open, test } from "nsh/test";

test("人物 V2：筛选领域、关注切换、四栏真 Tab（百科/动态/访谈/书籍）与自定义创建", async () => {
  using app = await open("./LuminariesFixture.tsx", { locale: "zh-CN" });
  await app.setViewport(1200, 860);

  // 1. Directory renders renamed title 「人物」 and seeded people
  await app.waitFor("id:discover-luminaries-tab");
  await app.waitFor("text:人物");
  await app.waitFor("id:luminary-card-sam-altman");
  await app.waitFor("id:luminary-card-charlie-munger");

  // 2. Domain filter isolates investing category
  await app.press("id:luminaries-filter-business-invest");
  await app.waitFor("id:luminary-card-charlie-munger");
  for (let i = 0; i < 20 && app.shows("id:luminary-card-sam-altman"); i++) {
    await new Promise((r) => setTimeout(r, 40));
  }
  expect(app.shows("id:luminary-card-sam-altman")).toBe(false);
  await app.press("id:luminaries-filter-all");
  await app.waitFor("id:luminary-card-sam-altman");

  // 3. Follow toggle updates button state cleanly
  await app.press("id:luminary-follow-sam-altman");
  await app.waitFor("id:luminaries-filter-followed");

  // 4. Open Sam Altman profile: verify masthead, fixed platform strip, illustrated biography expand/collapse, no AI rewrite button, and clean 入坑必看 (no 第 01 站 / no 在 Sip 播放)
  await app.press("id:luminary-open-sam-altman");
  await app.waitFor("id:luminary-profile-view");
  await app.waitFor("id:luminary-official-sources");
  await app.waitFor("text:维基百科");
  await app.waitFor("text:@sama");
  await app.waitFor("id:luminary-panel-wiki");
  await app.waitFor("text:可读版人物志");
  await app.waitFor("text:指数复利优先");
  expect(app.shows("id:luminary-wiki-regenerate")).toBe(false);
  expect(app.shows("id:luminary-enrich-btn")).toBe(false);
  expect(app.shows("text:AI 重写百科")).toBe(false);
  await app.press("id:luminary-wiki-expand-btn");
  await app.waitFor("id:luminary-wiki-full-feature");
  await app.waitFor("text:一、圣路易斯少年与斯坦福的那个决定");
  await app.waitFor("id:luminary-feature-quote-1");
  await app.press("id:luminary-wiki-expand-btn");
  await app.waitFor("id:luminary-starter-guide");
  await app.waitFor("id:luminary-starter-item-0");
  await app.waitFor("id:luminary-starter-item-5");
  expect(app.shows("text:第 01 站")).toBe(false);
  expect(app.shows("text:在 Sip 播放")).toBe(false);
  await app.waitFor("text:主题关注与年度趋势");
  await app.waitFor("text:争议与治理复盘");

  // 5. Switch to 全集访谈 tab (tab 2): full archive search, picks filter, clickable thumb/title, NO 看视频 button, direct reader trigger
  await app.press("id:luminary-tab-media");
  await app.waitFor("id:luminary-archive-media-panel");
  await app.waitFor("id:luminary-archive-ep-0");
  await app.waitFor("id:luminary-archive-thumb-0");
  await app.waitFor("id:luminary-archive-open-0");
  expect(app.shows("text:看视频")).toBe(false);
  await app.press("id:luminary-archive-picks-toggle");
  await app.waitFor("text:Lex Fridman #419：董事会风波与 AGI");
  await app.waitFor("id:luminary-archive-transcript-0");
  expect(app.shows("id:luminary-archive-modal")).toBe(false);

  // 6. Switch to 相关书籍 tab (tab 3): book jacket card + mentioned books + movies + one-click 站内找书 (no unrelated books)
  await app.press("id:luminary-tab-books");
  await app.waitFor("id:luminary-panel-books");
  await app.waitFor("id:luminary-book-card-0");
  await app.waitFor("text:乐观主义者：山姆·奥特曼与 OpenAI");
  expect(app.shows("text:我看见的世界")).toBe(false);
  await app.waitFor("id:luminary-book-search-0");
  await app.waitFor("id:luminary-book-search-alt-0");
  await app.waitFor("text:搜中文版");
  await app.waitFor("text:访谈中亲口推荐的书");
  await app.waitFor("text:拿破仑思想录");
  await app.waitFor("text:访谈中聊过的电影与剧");

  // 7. Switch to 动态与文章 tab (tab 4): 2 social tabs (X latest 4 + Bluesky top 4) + bilingual toggle + blog RSS
  await app.press("id:luminary-tab-feed");
  await app.waitFor("id:luminary-panel-feed");
  await app.waitFor("id:luminary-feed-tab-x");
  await app.waitFor("id:luminary-feed-tab-bluesky");
  await app.waitFor("id:luminary-feed-panel-x");
  await app.waitFor("text:663万 关注者");
  await app.waitFor("text:模型翻译");
  await app.waitFor("text:这是人工智能发展的紧迫时刻。");
  await app.waitFor("text:This is an urgent moment for AI.");
  await app.press("id:luminary-feed-tab-bluesky");
  await app.waitFor("id:luminary-feed-panel-bluesky");
  await app.waitFor("text:关于算力与能源的精彩对谈。");
  await app.waitFor("text:温和奇点");
  await app.waitFor("text:The Gentle Singularity");
  await app.press("id:luminary-feed-bilingual-toggle");
  await app.waitFor("text:仅原文");
  await app.press("id:luminary-feed-bilingual-toggle");
  await app.waitFor("text:双语对照");

  // 8. Switch to 语录与预言 tab (tab 5): prediction tracker status filter + bilingual pull quotes
  await app.press("id:luminary-tab-quotes");
  await app.waitFor("id:luminary-panel-quotes");
  await app.waitFor("text:YC 将在五年内每年投资 716 家公司。");
  await app.waitFor("text:复利是商业世界里最接近魔法的力量。");
  await app.press("id:luminary-pred-filter-kept");
  await app.waitFor("text:AI 智能体将进入真实工作流。");

  // 8. Back to list & create custom person
  await app.press("id:luminary-back-btn");
  await app.waitFor("id:discover-luminaries-tab");
  await app.press("id:luminaries-add-person-btn");
  await app.waitFor("id:luminary-create-dialog");
  await app.type("id:luminary-create-name-input", "纳瓦尔");
  await app.type("id:luminary-create-name-en-input", "Naval Ravikant");
  await app.press("id:luminary-create-submit");
  await app.waitFor("id:luminary-profile-view");
  await app.waitFor("text:纳瓦尔");
  await app.waitFor("id:luminary-more-btn");
});

test("人物消歧与一键补全：李小龙候选锁定、隐藏空动态栏、补全图文档案与本地记录", async () => {
  using app = await open("./LuminariesFixture.tsx", { locale: "zh-CN" });
  await app.setViewport(1200, 860);

  await app.waitFor("id:discover-luminaries-tab");
  await app.press("id:luminaries-add-person-btn");
  await app.waitFor("id:luminary-create-dialog");

  // Type name to trigger debounced entity disambiguation
  await app.type("id:luminary-create-name-input", "李小龙");
  await app.waitFor("id:luminary-entity-candidates");
  await app.waitFor("id:luminary-candidate-Q16397");
  await app.waitFor("text:Bruce Lee");
  await app.waitFor("text:经典");

  // Select candidate to lock & auto-fill, then submit
  await app.press("id:luminary-candidate-Q16397");
  await app.waitFor("id:luminary-selected-candidate");
  await app.press("id:luminary-create-submit");

  // Verify classic custom profile hides empty feed tab and shows enrich button
  await app.waitFor("id:luminary-profile-view");
  await app.waitFor("text:李小龙");
  await app.waitFor("id:luminary-enrich-btn");
  expect(app.shows("id:luminary-tab-feed")).toBe(false);

  // Trigger enrich button and verify summary, mental models, local mentions & books
  await app.press("id:luminary-enrich-btn");
  await app.waitFor("text:李小龙将中国武术、哲学思辨与电影叙事融为一体，创立截拳道并深刻影响全球动作电影。");
  await app.waitFor("text:像水一样流动");
  await app.waitFor("id:luminary-local-mentions");
  await app.waitFor("text:你在 Sip 里的相关记录");
  await app.waitFor("id:luminary-mention-book-0");
  await app.waitFor("id:luminary-mention-article-0");
  await app.waitFor("text:重读李小龙的哲学笔记：从截拳道到创造力");

  // Switch to books tab and confirm enriched book appears
  await app.press("id:luminary-tab-books");
  await app.waitFor("id:luminary-panel-books");
  await app.waitFor("id:luminary-book-card-0");
  await app.waitFor("text:截拳道之道");
});

test("人物页面各 Tab 与精读弹窗文字均支持拖选复制，且可点条目仍正常响应点击", async () => {
  using app = await open("./LuminariesFixture.tsx", {
    platform: "macos",
    locale: "zh-CN",
    width: 1200,
    height: 860,
  });

  async function expectSelectableCopy(selector: string, expectedSubstr: string) {
    const box = app.layout(selector);
    expect(box).not.toBeNull();
    // app.drag starts at the center of selector; drag left to the left edge and copy.
    const dx = -Math.max(40, Math.round(box!.width * 0.5));
    await app.drag(selector, { x: dx, y: 0 }, { hold: 20 });
    await app.keyboard.press("mod+c");
    const clip = app.clipboard() ?? "";
    expect(clip.length).toBeGreaterThan(0);
    expect(clip).toContain(expectedSubstr);
  }

  await app.waitFor("id:luminary-open-sam-altman");
  await app.press("id:luminary-open-sam-altman");
  await app.waitFor("id:luminary-profile-view");

  // Masthead tagline
  await expectSelectableCopy("text:OpenAI CEO · 通用人工智能时代的核心推手", "通用人工智能");

  // Tab 1 (Wiki): key-facts metrics & biography narrative
  await app.waitFor("id:luminary-panel-wiki");
  await expectSelectableCopy("text:YC 前总裁", "YC");
  await expectSelectableCopy(
    "text:山姆·奥特曼 19 岁从斯坦福辍学创业，2014 年接任 YC 总裁。",
    "斯坦福",
  );

  // Tab 2 (Media archive): episode title/summary selectable
  await app.press("id:luminary-tab-media");
  await app.waitFor("id:luminary-archive-open-0");
  await expectSelectableCopy("id:luminary-archive-open-0", "AGI");

  // Tab 3 (Books): book title & blurb
  await app.press("id:luminary-tab-books");
  await app.waitFor("id:luminary-book-card-0");
  await expectSelectableCopy("text:基于百余位亲历者访谈撰写的深度传记。", "亲历者");

  // Tab 4 (Feed): X post, Bluesky post, and Blog RSS post
  await app.press("id:luminary-tab-feed");
  await app.waitFor("id:luminary-feed-panel-x");
  await expectSelectableCopy("text:这是人工智能发展的紧迫时刻。", "人工智能");
  await app.press("id:luminary-feed-tab-bluesky");
  await app.waitFor("id:luminary-feed-panel-bluesky");
  await expectSelectableCopy("text:关于算力与能源的精彩对谈。", "算力");
  await expectSelectableCopy("text:温和奇点", "温和");

  // Tab 5 (Quotes & Predictions): prediction claim & pull quote
  await app.press("id:luminary-tab-quotes");
  await app.waitFor("id:luminary-panel-quotes");
  await expectSelectableCopy("text:YC 将在五年内每年投资 716 家公司。", "五年内");
  await expectSelectableCopy("text:复利是商业世界里最接近魔法的力量。", "商业世界");

  // Archive deepread modal body
  await app.press("id:fixture-open-archive-modal");
  await app.waitFor("id:luminary-archive-modal");
  await expectSelectableCopy("text:这是一篇测试用的中文精读段落。", "精读");
  await app.press("id:luminary-archive-modal-close");
  await app.waitUntil(() => !app.shows("id:luminary-archive-modal"));

  // Click-to-open still works on selectable media episode row
  await app.press("id:luminary-tab-media");
  await app.waitFor("id:luminary-archive-open-0");
  await app.press("id:luminary-archive-open-0");
  await app.waitUntil(() => (app.texts("id:fixture-preview-url")[0] ?? "").length > 0);
});
