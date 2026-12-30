# 滚动帧率：等目录加载完、缩略图生成完，再匀速滚 5 秒下、5 秒上（输入比刷新率快，见 lib/input.py），
# 从 Wayland 调试日志里取主窗口每次提交的时间。终端里的程序由终端画，测的不是它自己，不测。
# 参数：目录 视图
VIEW=$2
measure() {
    if [ -n "${terminal:-}" ]; then
        echo "drawn by the terminal" > "$out/skipped"
        return 0
    fi
    app_command "/corpus/$1"
    WAYLAND_DEBUG=client python3 "$BENCH_LIB/launch.py" "${cmd[@]}" > "$out/app.log" 2> /tmp/wayland.log &
    local pid=$!
    APP_PID=$pid
    sleep 3
    python3 "$BENCH_LIB/settle.py" 2 180 > "$out/settle.txt"
    pointer_to_files
    sleep 1
    local before after start end
    before=$(cpu_ms)
    start=$(date +%s.%N)
    input scroll 5 "${SCROLL_SPEED:-$CONTENT_SPEED}" "${SCROLL_RATE:-240}" >/dev/null
    end=$(input scroll 5 "-${SCROLL_SPEED:-$CONTENT_SPEED}" "${SCROLL_RATE:-240}")
    after=$(cpu_ms)
    grim "$out/final.png"
    stop_app "$pid"
    echo "$start $end $((after - before))" > "$out/window.txt"
    gzip -c /tmp/wayland.log > "$out/wayland.log.gz"  # 留着改了算法能重算，不公开
    python3 "$BENCH_LIB/frames.py" /tmp/wayland.log "$start" "$end" "$((after - before))" > "$out/frames.json"
}
