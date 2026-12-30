# 切文件夹：列表视图打开 20 个子文件夹（各 1000 个文件）的目录，键盘进子文件夹、退回，各 20 次。
# 每次从按键到主窗口第一次提交（有反应）和最后一次提交（画完，之后 0.5 秒内不再提交），从 Wayland 调试日志里算。
# 0.5 秒：过渡动画、加载时的重画间隔都远小于它；悬停提示这类过一阵才出现的不算进来。
# 终端里的程序由终端画，不测。参数：目录
VIEW=list
measure_switch() {
    if [ -n "${terminal:-}" ]; then
        echo "drawn by the terminal" > "$out/skipped"
        return 0
    fi
    app_command "/corpus/$1"
    WAYLAND_DEBUG=client python3 "$BENCH_LIB/launch.py" "${cmd[@]}" > "$out/app.log" 2> /tmp/wayland.log &
    local pid=$!
    APP_PID=$pid
    python3 "$BENCH_LIB/settle.py" 2 120 > "$out/settle.txt"
    app_focus_files
    key Down
    sleep 1
    : > "$out/keys.txt"
    for ((i = 0; i < 20; i++)); do
        echo "enter $(app_enter)" >> "$out/keys.txt"
        sleep 1.5
        [ "$i" = 0 ] && grim "$out/inside.png"
        echo "back $(app_back)" >> "$out/keys.txt"
        sleep 1.5
        # 选下一个文件夹的这一下也记上：它引起的重画不能算到「退回」头上。
        echo "select $(input key Down)" >> "$out/keys.txt"
        sleep 0.5
    done
    grim "$out/final.png"
    stop_app "$pid"
    gzip -c /tmp/wayland.log > "$out/wayland.log.gz"
    python3 "$BENCH_LIB/latency.py" /tmp/wayland.log "$out/keys.txt" 0.5 > "$out/latency.json"
}
measure() { measure_switch "$@"; }
