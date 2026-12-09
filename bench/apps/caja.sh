# Caja：没有窗口内预览，预览阶段只移动选中。
helpers='^(gvfsd|gvfs-|caja-)'
app_command() { cmd=(caja --no-desktop "$1"); }
app_configure() {
    gsettings_keyfile '[org/mate/caja/preferences]' "default-folder-viewer='$([ "$VIEW" = icons ] && echo icon-view || echo list-view)'"
}
