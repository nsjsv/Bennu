# Dolphin：缩略图开着，信息面板（F11）当预览栏。
export QT_QPA_PLATFORM=wayland
helpers='^(kioworker|kiod6|kded6|baloo_file|thumbnail)'
app_command() { cmd=(dolphin --new-window "$1"); }
app_configure() {
    local mode
    mode=$([ "$VIEW" = icons ] && echo 0 || echo 1)
    mkdir -p "$XDG_DATA_HOME/dolphin/view_properties/global"
    printf '[Dolphin]\nPreviewsShown=true\nViewMode=%s\nVersion=4\n' "$mode" > "$XDG_DATA_HOME/dolphin/view_properties/global/.directory"
    printf '[General]\nGlobalViewProps=true\nShowFullPath=true\n' > "$XDG_CONFIG_HOME/dolphinrc"
}
app_preview_open() { key F11; sleep 1; key Down; }
app_preview_close() { key F11; }
SCROLL_SPEED=295  # 见 common.sh
