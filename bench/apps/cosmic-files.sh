# COSMIC Files：空格开预览。
helpers='^(gvfsd|gvfs-)'
skip_folders=1  # 空格按在文件夹上不会预览，从文件开始
app_command() { cmd=(cosmic-files --no-daemon "$1"); }
app_configure() {
    mkdir -p "$XDG_CONFIG_HOME/cosmic/com.system76.CosmicFiles/v1"
    echo "(view: $([ "$VIEW" = icons ] && echo Grid || echo List))" > "$XDG_CONFIG_HOME/cosmic/com.system76.CosmicFiles/v1/tab"
}
app_preview_open() { key Down; sleep 0.5; key space; }
app_preview_close() { key Escape; }
