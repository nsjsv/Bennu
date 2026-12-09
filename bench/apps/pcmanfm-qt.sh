# PCManFM-Qt：没有窗口内预览，预览阶段只移动选中。
export QT_QPA_PLATFORM=wayland
helpers='^(gvfsd|gvfs-|menu-cached)'
app_command() { cmd=(pcmanfm-qt "$1"); }
app_configure() {
    mkdir -p "$XDG_CONFIG_HOME/pcmanfm-qt/default"
    printf '[View]\nMode=%s\n' "$([ "$VIEW" = icons ] && echo icon || echo detailed)" > "$XDG_CONFIG_HOME/pcmanfm-qt/default/settings.conf"
}
# 搜索在单独的「Search Files」对话框里，默认不搜子目录：勾上「Search in subdirectories」（测试用的
# 1920×1080 输出上，对话框平铺在右半边时它在这个位置），按回车开始；从回车算起。
app_search() {
    key ctrl+f
    wait_idle
    input type "$1" > /dev/null
    input click 1001 975 > /dev/null
    wait_idle
    input key Return
}
