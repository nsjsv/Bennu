#!/usr/bin/env python3
# 启动计时，连续启动 RUNS 次。每轮一行：出窗口 ms（sway 的 window new 事件，即第一次带画面的提交）、
# 忙完 ms（程序和它的后台的 CPU 停下来之前最后一次增长）、到忙完用的 CPU ms、忙完时 PSS MB。
# 每轮之间关掉程序、它留下的进程和它的 D-Bus 后台（下一轮重新拉起，和第一次打开时一样）；COLD=1 时每轮
# 前把程序用到的文件和要打开的目录从页缓存里清掉。
# 用法：startup.py OUT RUNS COLD EXTRA_REGEX HELPERS_REGEX DIR -- 命令…
import json
import os
import select
import subprocess
import sys
import time

import proctree
from launch import join_program_group

out, runs, cold, extra, helpers_pattern, directory = sys.argv[1:7]
command = sys.argv[sys.argv.index("--") + 1:]
QUIET_WINDOW, LIMIT = 1.5, 60.0
here = os.path.dirname(os.path.abspath(__file__))

with open(out, "w") as sink:
    sink.write("run\tmapped_ms\tsettled_ms\tcpu_ms\tpss_mb\n")
    for run in range(int(runs)):
        if cold == "1":
            subprocess.run([sys.executable, f"{here}/evict.py", "@/tmp/app-files.txt", directory], check=True)
        time.sleep(1.5)
        events = subprocess.Popen(["swaymsg", "-r", "-m", "-t", "subscribe", '["window"]'],
                                  stdout=subprocess.PIPE, text=True)
        time.sleep(0.5)
        start = time.monotonic()
        # 进 program 组在 fork 出的子进程里做，不多一层 Python 的启动时间。
        app = subprocess.Popen(command, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                               preexec_fn=join_program_group)
        mapped = None
        samples = []  # (秒, 累计 CPU 毫秒)
        while time.monotonic() - start < LIMIT:
            ready, _, _ = select.select([events.stdout], [], [], 0.02)
            if ready and mapped is None:
                event = json.loads(events.stdout.readline())
                if event.get("change") == "new" and event["container"].get("pid") in proctree.program_pids():
                    mapped = time.monotonic() - start
            now = time.monotonic() - start
            samples.append((now, proctree.total_cpu_ms()))
            if mapped is None:
                continue
            recent = [sample for sample in samples if sample[0] >= now - QUIET_WINDOW]
            if now - QUIET_WINDOW > mapped and recent[-1][1] - recent[0][1] <= proctree.QUIET_MS:
                break
        quiet_start = samples[-1][0] - QUIET_WINDOW
        busy = [sample for sample in samples if sample[0] <= quiet_start]
        settled, cpu_ms = busy[-1] if busy else samples[-1]
        cpu_ms -= samples[0][1]  # 常驻服务（bennu-searchd）在这轮之前用的不算
        rows = proctree.table()
        own, helpers = proctree.owned(extra, rows)
        pss = sum(proctree.memory_kb(pid)["Pss"] for pid in proctree.distinct_address_spaces(own | helpers)) / 1024
        app.terminate()
        try:
            app.wait(5)
        except subprocess.TimeoutExpired:
            app.kill()
            app.wait()
        proctree.kill_program_leftovers()
        subprocess.run(["pkill", helpers_pattern])
        events.terminate()
        line = (f"{run}\t{mapped * 1000 if mapped else float('nan'):.0f}\t{settled * 1000:.0f}"
                f"\t{cpu_ms:.0f}\t{pss:.1f}")
        print(line, flush=True)
        sink.write(line + "\n")
        sink.flush()
