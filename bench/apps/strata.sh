# Strata：空格开右侧预览栏；关掉启动时联网查更新。
helpers='^(gvfsd|gvfs-|glycin)'
skip_folders=1  # 空格按在文件夹上会直接进去
app_command() { cmd=(strata "$1"); }
app_configure() {
    mkdir -p "$XDG_CONFIG_HOME/strata"
    printf 'browser_mode = "%s"\ncheck_for_updates = false\n' "$VIEW" > "$XDG_CONFIG_HOME/strata/settings.toml"
}
app_preview_open() { key Down; sleep 0.5; key space; }
app_preview_close() { key Escape; }
# 边打边搜；回车会打开第一个结果（弹出「打开方式」），所以不按。
app_search() { key ctrl+f; wait_idle; input type "$1"; }
