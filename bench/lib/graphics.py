#!/usr/bin/env python3
# 程序和它的后台这一刻占的内存，把画面算全；还有到现在一共用了显卡多少毫秒。一行 JSON：
#   pss_mb     普通内存（和 sampler.py 一样按 PSS 算）
#   screen_mb  PSS 漏掉的窗口画面：和合成器共用的那几块，PSS 只算一半，这里补上另一半
#   gpu_mb     显存。核显没有自己的显存，用的就是内存，可 PSS 里看不到
#   gpu_ms     显卡画它用的时间：client 编号 -> 毫秒。中途关掉的 client 前后一减就没了，所以分开记
# 用显卡画的和用 CPU 画的各占各的地方，不全算上的话，分辨率越高越偏向用显卡画的。
# 用法：graphics.py EXTRA_REGEX
import json
import os
import re
import sys

import proctree

MAPPING = re.compile(r"^[0-9a-f]+-[0-9a-f]+ ...(.) \S+ \S+ (\d+)\s+(.*)$")


def shared_screen_kb(pids):
    """inode -> [这几个进程里最大的 Rss, Pss 合计]，只看共享的匿名文件（窗口画面就放在里面）。"""
    found = {}
    for pid in pids:
        current = None
        try:
            lines = open(f"/proc/{pid}/smaps").readlines()
        except OSError:
            continue
        sizes = {}
        for line in lines:
            if mapping := MAPPING.match(line):
                kind, inode, name = mapping.groups()
                current = inode if kind == "s" and ("memfd:" in name or "/dev/shm/" in name or "wayland" in name) else None
            elif current and line.startswith(("Rss:", "Pss:")):
                size = sizes.setdefault(current, {"Rss": 0, "Pss": 0})
                size[line[:3]] += int(line.split()[1])
        for inode, size in sizes.items():
            entry = found.setdefault(inode, [0, 0])
            entry[0] = max(entry[0], size["Rss"])
            entry[1] += size["Pss"]
    return found


def graphics_clients(pids):
    """client 编号 -> (显存 KB, 显卡毫秒)"""
    clients = {}
    for pid in pids:
        try:
            files = os.listdir(f"/proc/{pid}/fdinfo")
        except OSError:
            continue
        for file in files:
            try:
                text = open(f"/proc/{pid}/fdinfo/{file}").read()
            except OSError:
                continue
            if "drm-client-id:" not in text:
                continue
            values = dict(line.split(":", 1) for line in text.splitlines() if ":" in line)
            memory = sum(int(values[key].split()[0]) * {"KiB": 1, "MiB": 1024}[values[key].split()[1]]
                         for key in ("drm-memory-vram", "drm-memory-gtt") if key in values)
            busy = sum(int(value.split()[0]) for key, value in values.items()
                       if key in ("drm-engine-gfx", "drm-engine-compute")) / 1e6
            clients[values["drm-client-id"].strip()] = (memory, busy)
    return clients


own, helpers = proctree.owned(sys.argv[1], proctree.table())
pids = proctree.distinct_address_spaces(own | helpers)
screen = shared_screen_kb(pids)
clients = graphics_clients(pids)
print(json.dumps({
    "pss_mb": round(sum(proctree.memory_kb(pid)["Pss"] for pid in pids) / 1024, 1),
    "screen_mb": round(sum(largest - counted for largest, counted in screen.values() if largest > counted) / 1024, 1),
    "gpu_mb": round(sum(memory for memory, _ in clients.values()) / 1024, 1),
    "gpu_ms": {client: round(busy, 1) for client, (_, busy) in clients.items()},
}))
