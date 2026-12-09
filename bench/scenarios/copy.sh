# 复制小文件：打开 1 万个 0–64 KB 文件的目录，全选、复制，到 tmpfs 上的空目录粘贴。从粘贴键到目标里文件数和
# 总字节都对上用了多久、程序和它的后台用了多少 CPU。源文件先读一遍进页缓存：比的是文件管理器自己的开销，
# 不是硬盘。参数：目录
VIEW=list
measure() {
    local dir=/corpus/$1 target=/tmp/copy-target
    mkdir -p "$target"
    cat "$dir"/* > /dev/null
    app_command "$dir"
    python3 "$BENCH_LIB/launch.py" "${cmd[@]}" > "$out/app.log" 2>&1 &
    local pid=$!
    APP_PID=$pid
    python3 "$BENCH_LIB/settle.py" 2 120 > "$out/settle.txt"
    pointer_to_files
    app_focus_files
    app_copy_all
    wait_idle
    app_go_to "$target"
    wait_idle
    grim "$out/target.png"
    local before pasted
    before=$(cpu_ms)
    pasted=$(app_paste)
    python3 - "$dir" "$target" "$pasted" > "$out/copy.json" <<'PY'
import json, os, sys, time
source, target, pasted = sys.argv[1], sys.argv[2], float(sys.argv[3])
names = os.listdir(source)
want = (len(names), sum(os.path.getsize(f"{source}/{n}") for n in names))
while time.time() - pasted < 600:
    try:
        entries = list(os.scandir(target))
        have = (len(entries), sum(e.stat().st_size for e in entries if e.is_file()))
    except OSError:
        have = (0, 0)
    if have == want:
        print(json.dumps({"files": want[0], "bytes": want[1], "seconds": round(time.time() - pasted, 3)}))
        break
    time.sleep(0.02)
else:
    print(json.dumps({"error": "timeout", "have": have, "want": want}))
PY
    # 复制完程序可能还在收尾（刷新视图、关进度窗口），一起算到它停下来。
    python3 "$BENCH_LIB/settle.py" 1.5 120 > "$out/settle-after.txt"
    echo "$(( $(cpu_ms) - before ))" > "$out/copy-cpu-ms.txt"
    grim "$out/final.png"
    stop_app "$pid"
}
