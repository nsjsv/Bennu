# 滚动帧率：等目录加载完、缩略图生成完，再匀速滚 5 秒下、5 秒上（输入比刷新率快，见 lib/input.py），
# 从 Wayland 调试日志里取主窗口每次提交的时间。终端里的程序由终端画，测的不是它自己，不测。
# 参数：目录 视图
VIEW=$2
graphics() { python3 "$BENCH_LIB/graphics.py" "$(extra_pattern)"; }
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
    local before after start end hz=${BENCH_HZ:-60}
    # 每次刷新至少来两个输入事件，不然高刷新率下是输入不够，不是画不过来。
    local rate=$((hz * 2 > 240 ? hz * 2 : 240))
    graphics > "$out/graphics-before.json"
    before=$(cpu_ms)
    start=$(date +%s.%N)
    input scroll 5 "${SCROLL_SPEED:-$CONTENT_SPEED}" "$rate" >/dev/null
    end=$(input scroll 5 "-${SCROLL_SPEED:-$CONTENT_SPEED}" "$rate")
    after=$(cpu_ms)
    graphics > "$out/graphics-after.json"
    # 正滚着时、停下以后各占多少：另外再滚一下来量，读内存会卡住程序几毫秒，不能算进上面的帧数。内存不随刷新率变，
    # 只在 60 Hz 时量。
    if [ "$hz" = 60 ]; then
        input scroll 1.5 "${SCROLL_SPEED:-$CONTENT_SPEED}" "$rate" >/dev/null &
        sleep 0.8
        graphics > "$out/graphics-scrolling.json"
        wait $!
        # 有的程序停下 10 秒才把显卡放开，等它放完。
        sleep 15
        graphics > "$out/graphics-idle.json"
    fi
    grim "$out/final.png"
    stop_app "$pid"
    echo "$start $end $((after - before))" > "$out/window.txt"
    gzip -c /tmp/wayland.log > "$out/wayland.log.gz"  # 留着改了算法能重算，不公开
    python3 "$BENCH_LIB/frames.py" /tmp/wayland.log "$start" "$end" "$((after - before))" "$hz" > "$out/frames.json"
}
