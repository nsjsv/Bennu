# Nemo：没有窗口内预览，预览阶段只移动选中。
helpers='^(gvfsd|gvfs-|nemo-|glycin)'
app_command() { cmd=(nemo "$1"); }
app_configure() {
    gsettings_keyfile '[org/nemo/preferences]' "default-folder-viewer='$([ "$VIEW" = icons ] && echo icon-view || echo list-view)'"
}
SCROLL_SPEED=316  # 见 common.sh
