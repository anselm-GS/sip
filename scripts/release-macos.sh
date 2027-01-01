#!/usr/bin/env bash
# [INPUT]: sip-native 的精确版本与本机 NSH CLI。rustup 所选的工具链与 ext/sip-cli/launcher.rs。release.sh 的签名应用、架构、归档路径、dmg-background.swift/dmg-settings.py 和 Apple 公证配置（优先文件型 App Store Connect API Key `.p8`，回退 Keychain profile）。
# [OUTPUT]: 本次构建使用原生 Cargo 和同版 LLVM。sip_resolve_notary_auth 统一解析免锁屏 `.p8` 公证参数与 Keychain 回退。sip_prepare_macos_dmg_assets 与 sip_create_macos_dmg 渲染 HiDPI 拖拽安装背景并用 dmgbuild 制作布局 DMG（单测或 SIP_DMG_PLAIN=1 时回退 hdiutil）。应用和镜像逐步验收。失败时停止该架构，保留首个错误。仅缓存和移交通过公证的产物。
# [POS]: 本机安装和发布共用工具链选择。仅 release.sh 调用公证。每个子任务只写所属架构的文件。
# [PROTOCOL]: Update this header on change, then check AGENTS.md
# -- 打包前核对 CLI、宿主与原生库使用同一补丁版本。 --
sip_check_nsh_version() {
  local cli core
  cli="$(nsh --version | awk 'NR == 1 {print $2}')" || return 1
  core="$(sed -nE 's/^nsh-core[[:space:]]*=[[:space:]]*"=([0-9]+\.[0-9]+\.[0-9]+)".*/\1/p' ext/sip-native/Cargo.toml)" || return 1
  if [[ -z "$core" || "$cli" != "$core" ]]; then
    echo "请核对 NSH 版本。当前 CLI 为 ${cli:-未知}，sip-native 要求 ${core:-未精确指定}。" >&2
    return 1
  fi
}

# -- 在 Bash 内恢复所选工具链。系统启动脚本时会移除外层 DYLD 变量。 --
sip_use_macos_rust() {
  local cargo_path lib_dir
  cargo_path="$(rustup which cargo 2>/dev/null)" || return 0
  [[ "$cargo_path" == /*/bin/cargo ]] || return 0
  export PATH="${cargo_path%/*}:$PATH"
  lib_dir="${cargo_path%/bin/cargo}/lib"
  if [[ -f "$lib_dir/libLLVM.dylib" ]]; then
    export DYLD_FALLBACK_LIBRARY_PATH="$lib_dir:${DYLD_FALLBACK_LIBRARY_PATH:-/usr/local/lib:/usr/lib}"
  fi
}

# 只编译一个小型启动器。命令处理和数据库、媒体引擎由同目录的 Sip 提供。
sip_build_cli_launcher() {
  local app="$1" target="${2:-}"
  local -a flags=(--edition=2024 -C opt-level=s -C panic=abort -C strip=symbols)
  if [[ -n "$target" ]]; then
    flags+=(--target "$target")
  fi
  rustc "${flags[@]}" "$ROOT_DIR/ext/sip-cli/launcher.rs" -o "$app/Contents/MacOS/sip-cli"
}

# 纯 Bash 解析 Apple 公证凭据（避免锁屏锁定 Data Protection Keychain 导致后台发版中断）。
# 优先级：1) NOTARY_KEY_PATH/ID/ISSUER 环境变量 2) notary.env 或 ~/.appstoreconnect/{sip,subcast,qmreader}.env 3) --keychain-profile。
NOTARY_AUTH_ARGS=()
NOTARY_AUTH_DESC=""

_sip_trim_value() {
  local v="$1"
  v="${v%$'\r'}"
  while [[ "$v" == [[:space:]]* ]]; do v="${v#?}"; done
  while [[ "$v" == *[[:space:]] ]]; do v="${v%?}"; done
  if [[ ( "$v" == \"*\" && "$v" == *\" ) || ( "$v" == \'*\' && "$v" == *\' ) ]]; then
    v="${v#?}"
    v="${v%?}"
  fi
  printf '%s' "$v"
}

sip_resolve_notary_auth() {
  NOTARY_AUTH_ARGS=()
  NOTARY_AUTH_DESC=""
  if [[ -n "${NOTARY_KEY_PATH:-}" && -r "${NOTARY_KEY_PATH}" && -n "${NOTARY_KEY_ID:-}" && -n "${NOTARY_ISSUER_ID:-}" ]]; then
    NOTARY_AUTH_ARGS=(--key "$NOTARY_KEY_PATH" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER_ID")
    NOTARY_AUTH_DESC="api-key:${NOTARY_KEY_ID}"
    return 0
  fi

  if [[ "${NOTARY_USE_KEYCHAIN_ONLY:-0}" != "1" ]]; then
    local key_dir="${KEY_DIR:-$HOME/.config/sip-release-keys}"
    local -a env_files=(
      "$key_dir/notary.env"
      "$HOME/.appstoreconnect/sip.env"
      "$HOME/.appstoreconnect/subcast.env"
      "$HOME/.appstoreconnect/qmreader.env"
    )
    local env_file line k v key_id issuer_id key_path cand
    for env_file in "${env_files[@]}"; do
      [[ -r "$env_file" ]] || continue
      key_id=""
      issuer_id=""
      key_path=""
      while IFS= read -r line || [[ -n "$line" ]]; do
        line="${line%$'\r'}"
        while [[ "$line" == [[:space:]]* ]]; do line="${line#?}"; done
        [[ -z "$line" || "$line" == \#* ]] && continue
        if [[ "$line" == export[[:space:]]* ]]; then
          line="${line#export}"
          while [[ "$line" == [[:space:]]* ]]; do line="${line#?}"; done
        fi
        [[ "$line" == *=* ]] || continue
        k="${line%%=*}"
        v="$(_sip_trim_value "${line#*=}")"
        while [[ "$k" == *[[:space:]] ]]; do k="${k%?}"; done
        case "$k" in
          NOTARY_KEY_ID|ASC_KEY_ID) [[ -z "$key_id" ]] && key_id="$v" ;;
          NOTARY_ISSUER_ID|ASC_ISSUER_ID) [[ -z "$issuer_id" ]] && issuer_id="$v" ;;
          NOTARY_KEY_PATH|ASC_KEY_PATH) [[ -z "$key_path" ]] && key_path="$v" ;;
        esac
      done < "$env_file"
      if [[ -z "$key_path" && -n "$key_id" ]]; then
        for cand in "$key_dir/AuthKey_${key_id}.p8" "$HOME/.appstoreconnect/private_keys/AuthKey_${key_id}.p8"; do
          if [[ -r "$cand" ]]; then
            key_path="$cand"
            break
          fi
        done
      fi
      if [[ -n "$key_id" && -n "$issuer_id" && -n "$key_path" && -r "$key_path" ]]; then
        NOTARY_AUTH_ARGS=(--key "$key_path" --key-id "$key_id" --issuer "$issuer_id")
        NOTARY_AUTH_DESC="api-key:${key_id} (${env_file##*/})"
        return 0
      fi
    done
  fi

  local profile="${NOTARY_PROFILE:-notary}"
  NOTARY_AUTH_ARGS=(--keychain-profile "$profile")
  NOTARY_AUTH_DESC="profile=${profile}"
}

notarize() {
  # 等待公证结束，再检查输出。避免 grep 提前退出打断凭据读取。
  if (( ${#NOTARY_AUTH_ARGS[@]} == 0 )); then
    sip_resolve_notary_auth
  fi
  local out sub_id rc=0
  out=$(xcrun notarytool submit "$1" "${NOTARY_AUTH_ARGS[@]}" --wait 2>&1) || rc=$?
  printf '%s\n' "$out" >&2
  if (( rc != 0 )) || ! grep -Eq 'status:[[:space:]]+Accepted[[:space:]]*$' <<<"$out"; then
    echo "❌ Apple 公证未通过（$1），已停止装订。" >&2
    if grep -Eiq 'No Keychain password|keychain|user interaction is not allowed' <<<"$out"; then
      echo "请解锁 Mac 和登录钥匙串，或改用免锁屏的 .p8 API Key（~/.config/sip-release-keys/notary.env 或 ~/.appstoreconnect/sip.env）。本机 CI 请执行 sip-ci retry。" >&2
      return 1
    fi
    sub_id=$(awk '/^[[:space:]]*id:/ {print $2; exit}' <<<"$out")
    if [[ -n "$sub_id" ]]; then
      xcrun notarytool log "$sub_id" "${NOTARY_AUTH_ARGS[@]}" >&2 || true
    fi
    return 1
  fi
}

# 预备跨工作树共享的 dmgbuild venv 与 HiDPI 背景图；无模板脚本或 SIP_DMG_PLAIN=1 时跳过。
sip_prepare_macos_dmg_assets() {
  if [[ "${SIP_DMG_PLAIN:-0}" == "1" ]]; then
    return 0
  fi
  local bg_script="$ROOT_DIR/scripts/dmg-background.swift"
  local settings_script="$ROOT_DIR/scripts/dmg-settings.py"
  if [[ ! -f "$bg_script" || ! -f "$settings_script" ]]; then
    return 0
  fi
  local dmg_venv="${SIP_DMG_VENV:-$HOME/.cache/sip-dmgbuild-venv}"
  local lock_dir="${dmg_venv}.lock"
  local waited=0
  if [[ ! -x "$dmg_venv/bin/dmgbuild" ]]; then
    mkdir -p "$(dirname "$dmg_venv")" || return 1
    while ! mkdir "$lock_dir" 2>/dev/null; do
      if [[ -x "$dmg_venv/bin/dmgbuild" ]]; then
        break
      fi
      sleep 0.5
      waited=$((waited + 1))
      if (( waited >= 180 )); then
        echo "❌ 等待 dmgbuild 虚拟环境安装锁超时：$lock_dir" >&2
        return 1
      fi
    done
    if [[ ! -x "$dmg_venv/bin/dmgbuild" ]]; then
      if ! (
        python3 -m venv "$dmg_venv" &&
        "$dmg_venv/bin/pip" install --quiet "dmgbuild==1.6.5"
      ); then
        rmdir "$lock_dir" 2>/dev/null || true
        echo "❌ 安装 dmgbuild==1.6.5 失败" >&2
        return 1
      fi
    fi
    rmdir "$lock_dir" 2>/dev/null || true
  fi
  local bg_dir="$ROOT_DIR/.nsh/dmg-assets"
  mkdir -p "$bg_dir" || return 1
  local bg1="$bg_dir/dmg-bg-1x.png"
  local bg2="$bg_dir/dmg-bg-2x.png"
  local bg_tiff="$bg_dir/dmg-background.tiff"
  swift "$bg_script" "$bg1" "$bg2" || { rm -f "$bg1" "$bg2"; return 1; }
  tiffutil -cathidpicheck "$bg1" "$bg2" -out "$bg_tiff" >/dev/null || { rm -f "$bg1" "$bg2" "$bg_tiff"; return 1; }
  rm -f "$bg1" "$bg2"
}

sip_create_macos_dmg() {
  local app_bundle="$1" dmg_ver_file="$2" dmg_stage="$3"
  local stage_kb dmg_mb
  local settings_script="$ROOT_DIR/scripts/dmg-settings.py"
  local dmg_venv="${SIP_DMG_VENV:-$HOME/.cache/sip-dmgbuild-venv}"
  local bg_tiff="$ROOT_DIR/.nsh/dmg-assets/dmg-background.tiff"
  if [[ "${SIP_DMG_PLAIN:-0}" != "1" && -f "$settings_script" ]]; then
    if [[ ! -x "$dmg_venv/bin/dmgbuild" || ! -s "$bg_tiff" ]]; then
      sip_prepare_macos_dmg_assets || return 1
    fi
    stage_kb="$(du -sk "$app_bundle" | awk '{print $1}')" || return 1
    # APFS/HFS+ 自动估算在大应用上可能偏小，为文件系统与签名预留 128 MiB。
    dmg_mb="$((stage_kb / 1024 + 128))"
    rm -f "$dmg_ver_file" || return 1
    "$dmg_venv/bin/dmgbuild" -s "$settings_script" \
      -D "app=$app_bundle" \
      -D "background=$bg_tiff" \
      -D "size=${dmg_mb}M" \
      "Sip" "$dmg_ver_file" || return 1
    return 0
  fi
  rm -rf "$dmg_stage" || return 1
  mkdir -p "$dmg_stage" || return 1
  cp -R "$app_bundle" "$dmg_stage/Sip.app" || return 1
  ln -s /Applications "$dmg_stage/Applications" || return 1
  # APFS 自动估算在大应用上会低估镜像容量。为文件系统和签名预留空间。
  stage_kb="$(du -sk "$dmg_stage" | awk '{print $1}')" || return 1
  dmg_mb="$((stage_kb / 1024 + 128))"
  hdiutil create -size "${dmg_mb}m" -fs HFS+ -volname "Sip" -srcfolder "$dmg_stage" -ov -format ULFO "$dmg_ver_file" >/dev/null || return 1
  rm -rf "$dmg_stage" || return 1
}

# NSH 共用构建目录。签名后，各架构只读写各自的应用和归档。
finish_macos_arch() {
  local arch="$1" TAR_FILE="$2"
  local ARCH_OUT="$ROOT_DIR/.nsh/out-$arch"
  local APP_BUNDLE="$ARCH_OUT/Sip.app"
  local ZIP_DIR APP_ZIP DMG_STAGE STAGE_KB DMG_MB
  local DMG_VER_FILE="$OUT_DIR/Sip-${NEW_VER}-macos-${arch}.dmg"
  local DMG_LATEST_FILE="$OUT_DIR/Sip-macos-${arch}.dmg"
  local -a cache_args=("$arch" "$APP_BUNDLE" "$TAR_FILE" "$DMG_VER_FILE")
  if [[ "$DO_NOTARIZE" == 1 && "${SIP_REUSE_NOTARIZED:-1}" == 1 ]] &&
     python3 -B scripts/notarized_cache.py restore "${cache_args[@]}"; then
    cp "$DMG_VER_FILE" "$DMG_LATEST_FILE" || return 1
    elapsed "[$arch] 复验应用、镜像和公证票据通过，复用已公证产物"
    return
  fi
  if [[ "$DO_NOTARIZE" == "1" ]]; then
    if (( ${#NOTARY_AUTH_ARGS[@]} == 0 )); then
      sip_resolve_notary_auth
    fi
    echo "    ↳ [arch=$arch] 提交 Apple 公证 Sip.app 并装订 (${NOTARY_AUTH_DESC:-profile=$NOTARY_PROFILE})..."
    ZIP_DIR="$(mktemp -d)" || return 1
    APP_ZIP="$ZIP_DIR/Sip-$arch.zip"
    if ! ditto -c -k --keepParent "$APP_BUNDLE" "$APP_ZIP" || ! notarize "$APP_ZIP"; then
      rm -rf "$ZIP_DIR"
      return 1
    fi
    rm -rf "$ZIP_DIR" || return 1
    xcrun stapler staple "$APP_BUNDLE" || return 1
    xcrun stapler validate "$APP_BUNDLE" || return 1
    spctl -a -t exec -vv "$APP_BUNDLE" 2>&1 || return 1
  fi

  local TAR_PID=""
  make_tar_archive() {
    if command -v pigz >/dev/null 2>&1; then
      COPYFILE_DISABLE=1 tar -I pigz -cf "$TAR_FILE.part" -C "$ARCH_OUT" Sip.app || return 1
    else
      COPYFILE_DISABLE=1 tar -czf "$TAR_FILE.part" -C "$ARCH_OUT" Sip.app || return 1
    fi
    mv "$TAR_FILE.part" "$TAR_FILE" || return 1
    elapsed "[$arch] 应用归档就绪"
  }
  wait_tar_archive() {
    if [[ -n "$TAR_PID" ]]; then
      local rc=0
      wait "$TAR_PID" || rc=$?
      TAR_PID=""
      return "$rc"
    fi
  }
  rm -f "$TAR_FILE.part" || return 1
  make_tar_archive &
  TAR_PID=$!

  DMG_STAGE="$OUT_DIR/dmg-stage-${arch}"
  # 条件中的子 shell 会忽略 errexit。每一步显式退出，避免后续命令掩盖首次失败。
  if ! (
    set -uo pipefail
    sip_create_macos_dmg "$APP_BUNDLE" "$DMG_VER_FILE" "$DMG_STAGE" || exit 1
    if [[ -n "$SIGN_ID" ]]; then
      codesign --force --sign "$SIGN_ID" --timestamp "$DMG_VER_FILE" || exit 1
    fi
    if [[ "$DO_NOTARIZE" == "1" ]]; then
      echo "    ↳ [arch=$arch] 提交 Apple 公证 DMG 并装订..."
      notarize "$DMG_VER_FILE" || exit 1
      xcrun stapler staple "$DMG_VER_FILE" || exit 1
      xcrun stapler validate "$DMG_VER_FILE" || exit 1
      spctl -a -t open --context context:primary-signature -v "$DMG_VER_FILE" 2>&1 || exit 1
    fi
  ); then
    rm -rf "$DMG_STAGE"
    wait_tar_archive || true
    rm -f "$TAR_FILE.part" "$DMG_VER_FILE"
    return 1
  fi
  if ! wait_tar_archive; then
    rm -f "$TAR_FILE.part" "$DMG_VER_FILE"
    return 1
  fi
  if [[ "$DO_NOTARIZE" == "1" ]]; then
    python3 -B scripts/notarized_cache.py save "${cache_args[@]}" || return 1
  fi
  cp "$DMG_VER_FILE" "$DMG_LATEST_FILE" || return 1
  elapsed "[$arch] 制镜与验证完成"
}

finish_macos_packages() {
  local i failed=0
  # 所有任务通过后才移交清单。
  for i in "${!MAC_WORKERS[@]}"; do
    if ! wait "${MAC_WORKERS[$i]}"; then
      echo "❌ [arch=${MAC_ARCHES[$i]}] 公证或打包失败" >&2
      failed=1
    fi
  done
  MAC_WORKERS=()
  if [[ "$failed" == 0 && " $SIP_MACOS_ARCHES " == *" arm64 "* ]]; then
    rm -rf "$ROOT_DIR/.nsh/out/Sip.app"
    mkdir -p "$ROOT_DIR/.nsh/out"
    cp -R "$ROOT_DIR/.nsh/out-arm64/Sip.app" "$ROOT_DIR/.nsh/out/Sip.app"
  fi
  return "$failed"
}
