# 按名字搜：打开 10 万个文件、4 层目录的树，搜 needle（正好 100 个文件名里有），从关键词打完到程序和它的后台忙完。
# 这张表不建索引：树在各家索引器不管的地方，大家都当场扫。参数：目录
VIEW=list
measure() {
    app_command "/corpus/$1"
    python3 "$BENCH_LIB/launch.py" "${cmd[@]}" > "$out/app.log" 2>&1 &
    local pid=$!
    APP_PID=$pid
    python3 "$BENCH_LIB/settle.py" 2 120 > "$out/settle.txt"
    if ! declare -F app_search >/dev/null; then
        echo "no recursive search" > "$out/skipped"
    else
        local before typed waiting settled
        app_focus_files
        before=$(cpu_ms)
        typed=$(app_search needle)
        waiting=$(date +%s.%N)
        read -r settled _ < <(python3 "$BENCH_LIB/settle.py" 1.5 300)
        # 忙完的时刻 = 开始等的时刻 + 等到它最后一次用 CPU；从打完关键词算起。
        python3 -c 'import json, sys; typed, waiting, settled, cpu_ms = sys.argv[1:]
print(json.dumps({"seconds": round(float(waiting) - float(typed) + float(settled), 3), "cpu_ms": int(cpu_ms)}))' \
            "$typed" "$waiting" "$settled" "$(( $(cpu_ms) - before ))" > "$out/search.json"
    fi
    grim "$out/final.png"
    stop_app "$pid"
}
