# [INPUT]: dmgbuild 通过 -D 传入 app、background（HiDPI TIFF）与 size。
# [OUTPUT]: 生成带拖拽引导布局与图标位置的 macOS ULFO/HFS+ DMG（禁止 hide_extensions 以防破坏 Sip.app 严格签名）。
# [POS]: 供 scripts/release-macos.sh 在正式发版制镜时调用。
# [PROTOCOL]: Update this header on change, then check AGENTS.md
import os.path

app = defines["app"]  # noqa: F821
appname = os.path.basename(app)

format = "ULFO"
filesystem = "HFS+"
size = defines["size"]  # noqa: F821
files = [app]
symlinks = {"Applications": "/Applications"}
app_icon = os.path.join(app, "Contents/Resources/AppIcon.icns")
if os.path.isfile(app_icon):
    icon = app_icon

background = defines["background"]  # noqa: F821
window_rect = ((200, 160), (660, 420))
default_view = "icon-view"
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
show_icon_preview = False
icon_size = 112
text_size = 13
icon_locations = {appname: (180, 188), "Applications": (480, 188)}
