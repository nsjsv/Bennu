# 内存流程：进目录 → 静置 → 滚动 → 静置 → 预览 25 个文件 → 静置，0.25 秒记一次程序和它的后台的内存、CPU。
# 参数：目录 视图
VIEW=$2
measure() {
    local dir=/corpus/$1
    app_command "$dir"
    python3 "$BENCH_LIB/evict.py" "$dir"
    phase load
    python3 "$BENCH_LIB/launch.py" "${cmd[@]}" > "$out/app.log" 2>&1 &
    local pid=$!
    APP_PID=$pid
    python3 "$BENCH_LIB/sampler.py" "$out/samples.tsv" "$pid" "$(extra_pattern)" &
    sleep 15
    phase idle-loaded; sleep 10
    phase scroll; scroll_for 30
    phase idle-after-scroll; sleep 15
    phase preview
    app_focus_files
    # 目录开头是文件夹；预览按在文件夹上会直接进去的程序，先走过这些文件夹（多走的几行也还是文件）。
    if [ -n "${skip_folders:-}" ]; then
        keys "$(($(find "$dir" -mindepth 1 -maxdepth 1 -type d | wc -l) + 1))" 0.03 Down
    fi
    if declare -F app_preview_open >/dev/null; then app_preview_open; else key Down; fi
    sleep 3
    window_titles > "$out/titles"
    grim "$out/preview.png"
    keys 25 0.6 "${preview_step:-$([ "$VIEW" = icons ] && echo Right || echo Down)}"
    sleep 3
    window_titles >> "$out/titles"
    phase idle-in-preview; sleep 10
    if declare -F app_preview_close >/dev/null; then app_preview_close; fi
    sleep 1
    phase idle-after-preview; sleep 20
    grim "$out/final.png"
    stop_app "$pid"
}
