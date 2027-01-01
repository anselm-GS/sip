/**
 * [INPUT]: SettingsAboutSection、updaterState 与 macosInstall 状态。使用固定版本和合成进度。
 * [OUTPUT]: 在同一窗口推进传输、准备安装和退出安装，并切换 macOS 安装状态验证横幅显隐与动作按钮。
 * [POS]: UpdateProgress.test.tsx 使用真实更新组件，不调用系统安装器。
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
import "../src/store/firstTouch";
import "../src/store/briefingVideo";
import { mount, Scroll, Text, View } from "nsh";
import { Window } from "nsh/desktop";
import { SettingsAboutSection } from "../src/components/SettingsAboutPanel";
import { macosInstallError, macosInstallStatus } from "../src/store/macosInstall";
import { updaterState } from "../src/store/updater";
import { formatUpdateProgressText } from "../src/utils/updater";

const update = { kind: "app" as const, version: "1.2.3", canInstall: true, url: "", shell: false };
function progress(pct: number) {
  const { text } = formatUpdateProgressText(pct * 1e6, 100e6,
    pct > 8 ? { speedBps: 13e6, etaSeconds: 25 } : {});
  updaterState.set({ ...updaterState(), phase: "downloading", update, pct, progressText: text });
}

function advance() {
  const state = updaterState();
  if (state.phase === "preparing") {
    updaterState.set({ ...state, phase: "scheduled", progressText: "已就绪" });
  } else if (state.pct >= 97) {
    updaterState.set({ ...state, phase: "preparing", pct: 100, progressText: "准备安装" });
  } else {
    progress(state.pct + 8);
  }
}

function setInstallState(kind: "ok" | "auto" | "manual") {
  macosInstallError.set(null);
  if (kind === "ok") {
    macosInstallStatus.set({
      needsMove: false,
      reason: null,
      appPath: "/Applications/Sip.app",
      targetPath: "/Applications/Sip.app",
      targetDir: "/Applications",
      volumePath: null,
      currentVersion: "0.5.18",
      existingTargetVersion: null,
      canAutoMove: false,
    });
    return;
  }
  macosInstallStatus.set({
    needsMove: true,
    reason: "disk_image",
    appPath: "/Volumes/Sip/Sip.app",
    targetPath: "/Applications/Sip.app",
    targetDir: "/Applications",
    volumePath: "/Volumes/Sip",
    currentVersion: "0.5.18",
    existingTargetVersion: null,
    canAutoMove: kind === "auto",
  });
}

progress(1);
mount(() => (
  <Window id="main" title="更新进度" defaultSize={{ width: 680, height: 850 }}>
    <View class="flex-1 bg-background">
      <View class="flex-row gap-2">
        <View role="button" testID="step" onPress={advance}>
          <Text>{() => `下一步 ${updaterState().pct}`}</Text>
        </View>
        <View role="button" testID="install-ok" onPress={() => setInstallState("ok")}>
          <Text>已安装</Text>
        </View>
        <View role="button" testID="install-auto" onPress={() => setInstallState("auto")}>
          <Text>需移入可自动</Text>
        </View>
        <View role="button" testID="install-manual" onPress={() => setInstallState("manual")}>
          <Text>需移入仅手动</Text>
        </View>
        <View role="button" testID="install-error" onPress={() => macosInstallError.set("permission denied")}>
          <Text>移入失败</Text>
        </View>
      </View>
      <Scroll class="flex-1"><SettingsAboutSection /></Scroll>
    </View>
  </Window>
));
