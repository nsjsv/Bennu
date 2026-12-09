#!/usr/bin/env python3
# 等程序忙完：它和它的后台（proctree.py 里的两组）在 QUIET 秒里用的 CPU 不超过 QUIET_MS。
# 打印从开始等到「最后一次 CPU 增长」的秒数和这段时间用的 CPU 毫秒数；等到 LIMIT 秒还没停就打印 timeout。
# 用法：settle.py [QUIET=1.5] [LIMIT=120]
import sys
import time

import proctree

quiet = float(sys.argv[1]) if len(sys.argv) > 1 else 1.5
limit = float(sys.argv[2]) if len(sys.argv) > 2 else 120
start = time.monotonic()
samples = []  # (秒, 累计 CPU 毫秒)
while True:
    now = time.monotonic() - start
    samples.append((now, proctree.total_cpu_ms()))
    recent = [sample for sample in samples if sample[0] >= now - quiet]
    if now > quiet and recent[-1][1] - recent[0][1] <= proctree.QUIET_MS:
        break
    if now > limit:
        print("timeout")
        sys.exit(1)
    time.sleep(0.05)
busy = [sample for sample in samples if sample[0] <= samples[-1][0] - quiet]
settled = busy[-1] if busy else samples[0]
print(f"{settled[0]:.3f} {settled[1] - samples[0][1]:.0f}")
