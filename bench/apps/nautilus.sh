# Nautilus：空格开 sushi 预览窗口；localsearch 是它自己经 D-Bus 拉起的，算它的。
helpers='^(gvfsd|gvfs-|localsearch|tinysparql|sushi|org\.gnome\.Nau|glycin|gjs$)'
app_command() { cmd=(nautilus --new-window "$1"); }
app_configure() {
    gsettings_keyfile '[org/gnome/nautilus/preferences]' "default-folder-viewer='$([ "$VIEW" = icons ] && echo icon-view || echo list-view)'"
}
app_preview_open() { key Down; sleep 0.5; key space; }
app_preview_close() { key Escape; }
# 边打边搜；回车会打开第一个结果，所以不按。
app_search() { key ctrl+f; wait_idle; input type "$1"; }
SCROLL_SPEED=1200  # 见 common.sh
