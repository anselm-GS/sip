/**
 * [INPUT]: UpdateProgress.tsx 的真实设置页、模拟传输与合成 macOS 安装状态。
 * [OUTPUT]: 全平台确认 Beta 开关已移除，验证 macOS 安装提示横幅仅在 needsMove=true 时出现且按 canAutoMove/错误态切换，核对下载按钮位置、准备安装期间的操作和就绪状态。
 * [POS]: 与 Updater.test.ts 分别验证界面几何、显隐条件和下载策略。
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
import { expect, open, test } from "nsh/test";

for (const [platform, width] of [["macos", 680], ["windows", 490], ["windows", 680]] as const) {
  test(`更新进度与速度变化时按钮不跳动，准备安装后隐藏取消 · ${platform} ${width}`, async () => {
    using app = await open("./UpdateProgress.tsx", { platform, locale: "zh-CN", width, height: 850 });
    const id = "id:about-apply-update-btn";
    await app.waitFor(id);
    await app.waitFor("id:about-auto-download-switch");
    expect(app.layout("id:about-beta-channel-switch")).toBe(null);
    expect(app.layout("id:about-macos-install-banner")).toBe(null);
    if (platform === "windows") await app.waitFor("Windows x64");
    const start = app.layout(id)!;
    // 跨过普通按钮的转圈延迟，捕获下载标签替换造成的位移。
    await app.wait(300);
    for (let pct = 9; pct <= 97; pct += 8) {
      await app.press("id:step");
      await app.waitFor(`下一步 ${pct}`);
      const box = app.layout(id)!;
      expect(box.y).toBe(start.y);
      expect(box.x).toBe(start.x);
    }
    await app.waitFor("取消下载");
    await app.press("id:step");
    await app.waitFor("准备安装");
    expect(app.layout("取消下载")).toBe(null);
    await app.press("id:step");
    await app.waitFor("立即重启生效");
  });
}

test("macOS 安装提示横幅仅在 needsMove 为 true 时渲染并区分自动/手动与错误态", async () => {
  using app = await open("./UpdateProgress.tsx", { platform: "macos", locale: "zh-CN", width: 680, height: 850 });
  await app.waitFor("id:about-auto-download-switch");
  expect(app.layout("id:about-beta-channel-switch")).toBe(null);
  expect(app.layout("id:about-macos-install-banner")).toBe(null);

  await app.press("id:install-ok");
  await app.wait(50);
  expect(app.layout("id:about-macos-install-banner")).toBe(null);

  await app.press("id:install-auto");
  await app.waitFor("id:about-macos-install-banner");
  await app.waitFor("id:about-macos-move-btn");
  expect(app.layout("id:about-macos-open-apps-btn")).toBe(null);
  expect(app.layout("permission denied")).toBe(null);

  await app.press("id:install-error");
  await app.waitFor("permission denied");

  await app.press("id:install-manual");
  await app.waitFor("id:about-macos-open-apps-btn");
  expect(app.layout("id:about-macos-move-btn")).toBe(null);

  await app.press("id:install-ok");
  await app.wait(50);
  expect(app.layout("id:about-macos-install-banner")).toBe(null);
});
