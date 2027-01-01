/**
 * [INPUT]: WechatCatalogEveryInfra.tsx 夹具。
 * [OUTPUT]: 验证未配置 API 时仅在无本地匹配时推荐 EveryInfra，配置后无需极致了即可搜全网公众号并订阅。
 * [POS]: 公众号目录 EveryInfra 交互回归。
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
import { expect, open, test } from "nsh/test";

test("未配置时仅在本地无匹配时推荐 EveryInfra；配置后支持搜全网公众号并订阅", async () => {
  using app = await open("./WechatCatalogEveryInfra.tsx", { platform: "macos", locale: "zh-CN" });

  await app.waitFor("text:阮一峰的网络日志");
  expect(app.shows("id:discover-wechat-remote-search-btn")).toBe(false);
  expect(app.shows("id:wechat-empty-open-everyinfra-settings")).toBe(false);
  expect(app.shows("id:wechat-empty-register-everyinfra")).toBe(false);

  await app.type("id:discover-wechat-filter-input", "不存在的某公众号");
  await app.waitFor("id:wechat-empty-open-everyinfra-settings");
  expect(app.shows("id:wechat-empty-register-everyinfra")).toBe(true);

  await app.press("id:toggle-ei-on");
  await app.waitFor("text:找公众号");
  expect(app.shows("text:搜全网文章")).toBe(true);
  expect(app.shows("id:wechat-empty-register-everyinfra")).toBe(false);

  await app.clear("id:discover-wechat-filter-input");
  await app.type("id:discover-wechat-filter-input", "乔木");
  await app.waitFor("id:discover-wechat-remote-search-btn");
  expect(app.shows("text:搜全网公众号")).toBe(true);
  expect(app.shows("text:搜前 5 个候选（≤¥1）")).toBe(false);

  await app.press("id:discover-wechat-remote-search-btn");
  await app.waitFor("text:全网公众号结果 · 「乔木」（1）");
  await app.waitFor("text:乔木官方号");
  await app.press("text:订阅");
  await app.waitFor("text:SUB_PAYLOAD:乔木官方号|gh_ei_fixture");
  await app.waitFor("text:已订阅");
});
