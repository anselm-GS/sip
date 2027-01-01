/**
 * [INPUT]: CommandWechatSubscribe.tsx 夹具。
 * [OUTPUT]: 验证 Cmd+K 公众号订阅后按钮立即变为「已订阅」，点击后打开对应订阅源。
 * [POS]: Cmd+K 公众号订阅状态回归测试。
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
import { expect, open, test } from "nsh/test";

test("Cmd+K 公众号订阅后按钮切换为已订阅，再次点击打开订阅", async () => {
  using app = await open("./CommandWechatSubscribe.tsx", { platform: "macos", locale: "zh-CN" });

  await app.waitFor("id:cmd-wechat-remote-search");
  await app.press("id:cmd-wechat-remote-search");
  await app.waitFor("id:cmd-wechat-sub-gh_d1de99b0444d");
  expect(app.shows("text:订阅")).toBe(true);

  await app.press("id:cmd-wechat-sub-gh_d1de99b0444d");
  await app.waitFor("text:已订阅");

  await app.press("id:cmd-wechat-sub-gh_d1de99b0444d");
  await app.waitFor("text:OPENED:rss|wechat-mp://MzI0MTI=|清清");
});
