#!/usr/bin/env python3
# 每 0.25 秒记一次程序和它的后台的内存、累计 CPU 毫秒，直到被测进程退出。阶段名由场景脚本写在 /tmp/bench-phase。
# 用法：sampler.py OUT ROOT_PID EXTRA_REGEX
import sys
import time

import proctree

out, root, extra = sys.argv[1], int(sys.argv[2]), sys.argv[3]
with open(out, "w") as sink:
    sink.write("t\tphase\town_rss\town_pss\town_anon\textra_rss\textra_pss\textra_anon\tprogram_cpu_ms\tservices_cpu_ms\tpss_by_name\n")
    start = time.time()
    while True:
        rows = proctree.table()
        if root not in rows:
            break
        own, helpers = proctree.owned(extra, rows)
        counted = set(proctree.distinct_address_spaces(own | helpers))
        own, helpers = own & counted, helpers & counted
        own_memory = [proctree.memory_kb(pid) for pid in own]
        helper_memory = [proctree.memory_kb(pid) for pid in helpers]
        by_name = {}
        for pid, memory in zip(list(own) + list(helpers), own_memory + helper_memory):
            name = rows[pid][0]
            by_name[name] = by_name.get(name, 0) + memory["Pss"]
        try:
            phase = open("/tmp/bench-phase").read().strip()
        except OSError:
            phase = "?"
        sums = [sum(m[key] for m in group) for group in (own_memory, helper_memory) for key in ("Rss", "Pss", "Anonymous")]
        sink.write(f"{time.time() - start:.2f}\t{phase}\t" + "\t".join(map(str, sums))
                   + f"\t{proctree.cpu_ms('program'):.0f}\t{proctree.cpu_ms('services'):.0f}\t"
                   + ",".join(f"{name}={kb}" for name, kb in sorted(by_name.items())) + "\n")
        sink.flush()
        time.sleep(0.25)
