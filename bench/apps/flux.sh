# Flux：Ctrl+Space 开右侧预览栏。默认超过 300 个文件自动切成列表，阈值设 0 才测得到图标视图。
helpers='^(gvfsd|gvfs-|glycin)'
skip_folders=1
preview_step=Down  # 预览栏打开后图标只剩一列，Right 不动
app_command() { cmd=(flux-fm "$1"); }
app_configure() {  # 只写几个键会让 [ui] 里其余的值变成 0，所以改热身时它自己写出的完整配置
    sed -i "1i default_list_mode = $([ "$VIEW" = list ] && echo true || echo false)" "$XDG_CONFIG_HOME/flux/config.toml"
    sed -i '/^\[ui\]$/a auto_list_threshold = 0' "$XDG_CONFIG_HOME/flux/config.toml"
}
app_preview_open() { key Down; sleep 0.5; key ctrl+space; }
app_preview_close() { key ctrl+space; }

# 文件网格一开始、换目录后都没有键盘焦点（按键没反应），先点一下第一行（只选中，不打开）。
app_focus_files() {
    local x y w h
    read -r x y w h <<<"$(window_rect)"
    input click "$((x + w / 3))" "$((y + 126))" > /dev/null
    wait_idle
}
app_enter() { app_focus_files; input key Return; }
# Alt+← 在测试里不起作用（键落在没有焦点的网格上），点工具栏的后退按钮。
app_back() {
    local x y w h
    read -r x y w h <<<"$(window_rect)"
    input click "$((x + 241))" "$((y + 59))"
}
app_paste() { app_focus_files; input key ctrl+v; }
