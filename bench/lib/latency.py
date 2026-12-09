#!/usr/bin/env python3
# 按键到主窗口提交的延迟：每次按键之后到第一次提交（有反应）、到最后一次提交（画完：之后 QUIET 秒内不再提交）。
# 用法：latency.py WAYLAND日志 按键清单 QUIET    （按键清单每行「名字 墙上时间」）
import json
import re
import sys
import time

log, keys_file, quiet = sys.argv[1], sys.argv[2], float(sys.argv[3])
STAMP = re.compile(r"^\[(\d\d):(\d\d):(\d\d\.\d+)\]")
XDG_SURFACE = re.compile(r"get_xdg_surface\(new id xdg_surface#(\d+), wl_surface#(\d+)\)")
TOPLEVEL = re.compile(r"-> xdg_surface#(\d+)\.get_toplevel\(")
COMMIT = re.compile(r"-> wl_surface#(\d+)\.commit\(\)")


def time_of_day(epoch):
    # 容器里没有设时区，libwayland 打的本地时间就是 UTC（见 frames.py）。
    utc = time.gmtime(epoch)
    return utc.tm_hour * 3600 + utc.tm_min * 60 + utc.tm_sec + epoch % 1


surfaces_of_xdg, toplevels, commits = {}, [], []
for line in open(log, errors="replace"):
    stamp = STAMP.match(line)
    if not stamp:
        continue
    if match := XDG_SURFACE.search(line):
        surfaces_of_xdg[match[1]] = match[2]
    elif match := TOPLEVEL.search(line):
        toplevels.append(surfaces_of_xdg.get(match[1]))
    elif (match := COMMIT.search(line)) and toplevels and match[1] == toplevels[0]:
        commits.append(int(stamp[1]) * 3600 + int(stamp[2]) * 60 + float(stamp[3]))

presses = [(name, time_of_day(float(moment))) for name, moment in (line.split() for line in open(keys_file))]
results = {}
for index, (name, moment) in enumerate(presses):
    following = presses[index + 1][1] if index + 1 < len(presses) else float("inf")
    after = [c for c in commits if moment < c < following]
    if not after:
        results.setdefault(name, []).append(None)
        continue
    last = after[0]
    for commit in after[1:]:
        if commit - last > quiet:
            break
        last = commit
    results.setdefault(name, []).append(((after[0] - moment) * 1000, (last - moment) * 1000))


def summary(values):
    answered = sorted(v for v in values if v is not None)
    if not answered:
        return {"missed": len(values)}
    first = sorted(v[0] for v in answered)
    done = sorted(v[1] for v in answered)
    middle = len(answered) // 2
    return {"count": len(answered), "missed": len(values) - len(answered),
            "first_median_ms": round(first[middle], 1), "done_median_ms": round(done[middle], 1),
            "done_p95_ms": round(done[min(len(done) - 1, int(0.95 * len(done)))], 1),
            "done_max_ms": round(done[-1], 1)}


print(json.dumps({name: summary(values) for name, values in results.items()}))
