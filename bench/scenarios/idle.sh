# 空闲：打开 300 个混合文件的图标视图，忙完后静置 60 秒，记这段时间的 CPU、唤醒次数和线程数。
# 参数：目录
VIEW=icons
measure() {
    app_command "/corpus/$1"
    python3 "$BENCH_LIB/launch.py" "${cmd[@]}" > "$out/app.log" 2>&1 &
    local pid=$!
    APP_PID=$pid
    python3 "$BENCH_LIB/settle.py" 3 300 > "$out/settle.txt"
    sleep 5
    python3 - "$(extra_pattern)" 60 > "$out/idle.json" <<'PY'
import json, sys, time
sys.path.insert(0, "/bench/src/lib")
import proctree
extra, seconds = sys.argv[1], float(sys.argv[2])
def snapshot():
    rows = proctree.table()
    own, helpers = proctree.owned(extra, rows)
    pids = own | helpers
    return proctree.total_cpu_ms(), proctree.wakeups(pids), proctree.threads(pids), len(pids)
cpu0, wakes0, _, _ = snapshot()
time.sleep(seconds)
cpu1, wakes1, threads, processes = snapshot()
print(json.dumps({"seconds": seconds, "cpu_ms": round(cpu1 - cpu0, 1),
                  "wakeups_per_second": round(proctree.wakeups_between(wakes0, wakes1) / seconds, 2), "threads": threads,
                  "processes": processes}))
PY
    grim "$out/final.png"
    stop_app "$pid"
}
