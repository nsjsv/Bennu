#!/usr/bin/env python3
# 从 WAYLAND_DEBUG=client 的日志里取 [开始, 结束] 之间主窗口的提交（wl_surface.commit），按屏幕看到的算帧：
# 时间切成刷新周期的格子，一格里提交一次还是几次，屏幕都只更新一次。有的工具包每个输入事件都提交
# （一秒几百次），只数提交次数会把画了也显示不出来的帧当成流畅；它多花的 CPU 在 cpu_percent 里。
# 主窗口 = 提交最多的那个顶层窗口的 surface（子 surface、弹出菜单不算）。
# 用法：frames.py 日志 开始 结束 这段时间用的CPU毫秒 [刷新率=60]   （开始、结束是墙上时间的秒数）
import json
import re
import sys
import time

log, start, end, cpu_ms = sys.argv[1], float(sys.argv[2]), float(sys.argv[3]), int(sys.argv[4])
period = 1 / float(sys.argv[5]) if len(sys.argv) > 5 else 1 / 60
STAMP = re.compile(r"^\[(\d\d):(\d\d):(\d\d\.\d+)\]")
XDG_SURFACE = re.compile(r"get_xdg_surface\(new id xdg_surface#(\d+), wl_surface#(\d+)\)")
TOPLEVEL = re.compile(r"-> xdg_surface#(\d+)\.get_toplevel\(")
COMMIT = re.compile(r"-> wl_surface#(\d+)\.commit\(\)")


def time_of_day(epoch):
    # libwayland 打的是本地时间的时:分:秒；容器里没有设时区，就是 UTC。按 UTC 换算，在别的机器上重算也对。
    utc = time.gmtime(epoch)
    return utc.tm_hour * 3600 + utc.tm_min * 60 + utc.tm_sec + epoch % 1


begin, finish = time_of_day(start), time_of_day(end)
surfaces_of_xdg, toplevels, commits = {}, set(), {}
for line in open(log, errors="replace"):
    stamp = STAMP.match(line)
    if not stamp:
        continue
    if match := XDG_SURFACE.search(line):
        surfaces_of_xdg[match[1]] = match[2]
    elif match := TOPLEVEL.search(line):
        toplevels.add(surfaces_of_xdg.get(match[1]))
    elif match := COMMIT.search(line):
        moment = int(stamp[1]) * 3600 + int(stamp[2]) * 60 + float(stamp[3])
        if begin <= moment <= finish:
            commits.setdefault(match[1], []).append(moment)

candidates = {surface: moments for surface, moments in commits.items() if surface in toplevels}
if not candidates:
    print(json.dumps({"error": "no toplevel commits in the window"}))
    sys.exit(1)
surface, moments = max(candidates.items(), key=lambda item: len(item[1]))
slots = int((finish - begin) / period) - 1


def shown(phase):
    origin = begin + phase
    return sorted({int((moment - origin) / period) for moment in moments if 0 <= moment - origin < slots * period})


# 格子的起点不知道和合成器真正的刷新时刻差多少：每次刷新正好提交一次的程序，提交时间稍一抖就可能跨格，
# 被当成掉帧。让起点在一个周期里滑动，取对得上最多的相位。
updated = max((shown(period * step / 32) for step in range(32)), key=len)
gaps = sorted((b - a) * period * 1000 for a, b in zip(updated, updated[1:]))


def percentile(p):
    return gaps[min(len(gaps) - 1, int(p / 100 * len(gaps)))]


duration = finish - begin
print(json.dumps({
    "surface": surface, "seconds": round(duration, 3), "commits": len(moments),
    "shown_frames": len(updated), "shown_fps": round(len(updated) / (slots * period), 1),
    "dropped_percent": round(100 * (1 - len(updated) / slots), 1),
    "interval_p50_ms": round(percentile(50), 1), "interval_p95_ms": round(percentile(95), 1),
    "interval_max_ms": round(gaps[-1], 1),
    "cpu_ms": round(cpu_ms), "cpu_percent": round(100 * cpu_ms / 1000 / duration, 1),
    "cpu_ms_per_shown_frame": round(cpu_ms / len(updated), 2),
}))
