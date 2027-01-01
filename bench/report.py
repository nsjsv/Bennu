#!/usr/bin/env python3
"""Turn a results directory into the report's data, charts and tables.

    bench/report.py RESULTS DOCS

RESULTS is what bench/matrix.sh wrote (RESULTS/<condition>/<scenario>/<program>/<label>/). DOCS is the
docs/ directory: the charts and results.csv go to DOCS/benchmark/, and in benchmark.md and benchmark.zh-CN.md
everything between <!-- bench:NAME --> and <!-- /bench:NAME --> is replaced, except for sections RESULTS has
nothing for: those keep the numbers they had. The prose around the markers is written by hand.

Every number is the median over the repeats of a measurement. A measurement that did not run (the program
cannot do it, or it failed) is left out of the chart and shown as "—" in the table, with the reason in the
results.csv.
"""
import csv
import json
import os
import statistics
import sys
from pathlib import Path

PROGRAMS = {
    "bennu": "Bennu", "dolphin": "Dolphin", "nautilus": "Nautilus", "thunar": "Thunar", "nemo": "Nemo",
    "caja": "Caja", "pcmanfm-qt": "PCManFM-Qt", "cosmic-files": "COSMIC Files", "strata": "Strata",
    "flux": "Flux", "yazi": "yazi", "ranger": "ranger",
}
CONDITIONS = ["amd", "nvidia", "software"]
CONDITION_NAMES = {
    "en": {"amd": "AMD GPU", "nvidia": "NVIDIA GPU", "software": "Software"},
    "zh": {"amd": "AMD 核显", "nvidia": "NVIDIA 独显", "software": "软件渲染"},
}


def median(values):
    values = [value for value in values if value is not None]
    return statistics.median(values) if values else None


def read_text(path):
    try:
        return Path(path).read_text().strip()
    except OSError:
        return None


def runs(results, condition, scenario, program, prefix=""):
    """The run directories of one measurement, in label order (rep 1, 2, 3 or one named label)."""
    base = Path(results, condition, scenario, program)
    if not base.is_dir():
        return []
    return sorted(path for path in base.iterdir() if path.is_dir() and path.name.startswith(prefix))


# Each reader takes one run directory and returns {metric: value} (value None when the run has no number) or a
# string saying why there is nothing.

def read_startup(run):
    rows = read_text(run / "startup.tsv")
    if not rows:
        return "no startup.tsv"
    lines = [line.split("\t") for line in rows.splitlines()[1:]]
    columns = ["mapped_ms", "settled_ms", "cpu_ms", "pss_mb"]
    values = {name: [float(line[index + 1]) for line in lines if line[index + 1] not in ("", "None")]
              for index, name in enumerate(columns)}
    if not values["mapped_ms"]:
        return "the window never appeared"
    return {name: median(found) for name, found in values.items()}


def read_memory(run):
    rows = read_text(run / "samples.tsv")
    if not rows:
        return "no samples.tsv"
    lines = rows.splitlines()
    header = lines[0].split("\t")
    samples = [dict(zip(header, line.split("\t"))) for line in lines[1:]]
    total = [(sample["phase"], (int(sample["own_pss"]) + int(sample["extra_pss"])) / 1024) for sample in samples]
    loaded = [pss for phase, pss in total if phase == "idle-loaded"]
    after = [pss for phase, pss in total if phase == "idle-after-preview"]
    last = samples[-1]
    return {
        "loaded_mb": median(loaded),
        "peak_mb": max(pss for _, pss in total),
        "after_mb": median(after),
        "cpu_ms": int(last["program_cpu_ms"]) + int(last["services_cpu_ms"]),
        # 用满容器的内存上限，被内核结束了（shell 报 Killed）：峰值就是上限，不是它要的全部。
        "killed": float("Killed" in (read_text(run / "container.log") or "")),
    }


def read_frames(run):
    if (run / "skipped").exists():
        return read_text(run / "skipped")
    found = read_text(run / "frames.json")
    if not found:
        return "no frames.json"
    frames = json.loads(found)
    return {key: frames[key] for key in ("shown_fps", "dropped_percent", "cpu_percent", "cpu_ms_per_shown_frame")}


def read_thumbnails(run):
    settled = read_text(run / "settle.txt")
    if not settled or settled == "timeout":
        return "did not settle within 600 s"
    seconds, cpu_ms = settled.split()
    return {"seconds": float(seconds), "cpu_ms": float(cpu_ms),
            "count": int(read_text(run / "thumbnail-count.txt") or 0)}


def read_idle(run):
    found = read_text(run / "idle.json")
    if not found:
        return "no idle.json"
    idle = json.loads(found)
    return {"cpu_ms": idle["cpu_ms"], "wakeups": idle["wakeups_per_second"], "threads": idle["threads"],
            "processes": idle["processes"]}


def read_switch(run):
    if (run / "skipped").exists():
        return read_text(run / "skipped")
    found = read_text(run / "latency.json")
    if not found:
        return "no latency.json"
    latency = json.loads(found)
    return {"enter_first_ms": latency["enter"]["first_median_ms"], "enter_ms": latency["enter"]["done_median_ms"],
            "back_ms": latency["back"]["done_median_ms"],
            "missed": latency["enter"]["missed"] + latency["back"]["missed"]}


def read_copy(run):
    found = read_text(run / "copy.json")
    if not found:
        return "no copy.json"
    copy = json.loads(found)
    if "seconds" not in copy:
        return f"not all files arrived: {copy.get('have')} of {copy.get('want')}"
    return {"seconds": copy["seconds"], "cpu_ms": float(read_text(run / "copy-cpu-ms.txt"))}


def read_search(run):
    if (run / "skipped").exists():
        return read_text(run / "skipped")
    found = read_text(run / "search.json")
    if not found:
        return "no search.json"
    search = json.loads(found)
    return {"seconds": search["seconds"], "cpu_ms": search["cpu_ms"]}


# (scenario, label prefix, reader): one row of measurements per program.
MEASUREMENTS = {
    "startup-warm": ("startup", "warm", read_startup),
    "startup-cold": ("startup", "cold", read_startup),
    "open-100k-warm": ("startup", "100k-warm", read_startup),
    "open-100k-cold": ("startup", "100k-cold", read_startup),
    "memory-300-icons": ("memory", "mixed-300-icons", read_memory),
    "memory-300-list": ("memory", "mixed-300-list", read_memory),
    "memory-3k-icons": ("memory", "mixed-3k-icons", read_memory),
    "memory-20k-icons": ("memory", "mixed-20k-icons", read_memory),
    "memory-photos": ("memory", "photos-icons", read_memory),
    "memory-100k-list": ("memory", "flat-100k-list", read_memory),
    "scroll-list": ("scroll", "list-", read_frames),
    "scroll-icons": ("scroll", "icons-", read_frames),
    "thumbnails": ("thumbnails", "", read_thumbnails),
    "idle": ("idle", "", read_idle),
    "switch": ("switch", "", read_switch),
    "switch-still": ("switch-still", "", read_switch),
    "copy": ("copy", "", read_copy),
    "search": ("search", "", read_search),
}


def collect(results):
    """{(measurement, condition, program): {metric: median} or reason}."""
    collected = {}
    for name, (scenario, prefix, reader) in MEASUREMENTS.items():
        for condition in CONDITIONS:
            for program in PROGRAMS:
                found = [reader(run) for run in runs(results, condition, scenario, program, prefix)]
                if not found:
                    continue
                measured = [run for run in found if isinstance(run, dict)]
                if not measured:
                    collected[name, condition, program] = found[0]
                    continue
                collected[name, condition, program] = {
                    metric: median([run[metric] for run in measured]) for metric in measured[0]}
    return collected


def write_csv(collected, path):
    with open(path, "w", newline="") as sink:
        writer = csv.writer(sink)
        writer.writerow(["measurement", "condition", "program", "metric", "value", "note"])
        for (name, condition, program), found in sorted(collected.items()):
            if isinstance(found, str):
                writer.writerow([name, condition, program, "", "", found])
                continue
            for metric, value in found.items():
                writer.writerow([name, condition, program, metric, "" if value is None else round(value, 3), ""])


# Charts: ranked horizontal bars, one per program, Bennu in the accent and the others gray, the value at the
# tip of every bar (the table under each chart carries the same numbers). One SVG per GitHub theme.
THEMES = {
    "light": {"accent": "#2a78d6", "other": "#a9a7a0", "ink": "#0b0b0b", "label": "#52514e", "axis": "#c3c2b7"},
    "dark": {"accent": "#3987e5", "other": "#6b6a65", "ink": "#f0efec", "label": "#c3c2b7", "axis": "#383835"},
}
ROW, BAR, NAME_WIDTH, BAR_WIDTH, VALUE_WIDTH = 26, 16, 112, 380, 96


def bar_path(x, y, width, height, radius=4):
    """A bar from the baseline at x, square there and rounded at the data end."""
    radius = min(radius, width / 2, height / 2)
    if width <= 0:
        return ""
    return (f"M{x:.1f},{y:.1f}h{width - radius:.1f}a{radius},{radius} 0 0 1 {radius},{radius}"
            f"v{height - 2 * radius:.1f}a{radius},{radius} 0 0 1 {-radius},{radius}h{radius - width:.1f}z")


def chart(rows, theme, unit_format, names=PROGRAMS, accented="bennu"):
    """rows: [(program, value)] best first. The UI library part of the report draws its charts with this too."""
    colors = THEMES[theme]
    width = NAME_WIDTH + BAR_WIDTH + VALUE_WIDTH
    height = ROW * len(rows) + 8
    scale = BAR_WIDTH / max(value for _, value in rows)
    parts = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" '
             f'viewBox="0 0 {width} {height}" font-family="system-ui, -apple-system, Segoe UI, sans-serif" '
             f'font-size="13">']
    for index, (program, value) in enumerate(rows):
        top = 4 + index * ROW
        middle = top + ROW / 2
        ours = program == accented
        weight = ' font-weight="600"' if ours else ""
        parts.append(f'<text x="{NAME_WIDTH - 10}" y="{middle:.1f}" dy="0.35em" text-anchor="end" '
                     f'fill="{colors["ink" if ours else "label"]}"{weight}>{names[program]}</text>')
        bar_width = max(value * scale, 2)
        parts.append(f'<path d="{bar_path(NAME_WIDTH, middle - BAR / 2, bar_width, BAR)}" '
                     f'fill="{colors["accent" if ours else "other"]}"/>')
        parts.append(f'<text x="{NAME_WIDTH + bar_width + 6:.1f}" y="{middle:.1f}" dy="0.35em" '
                     f'fill="{colors["ink" if ours else "label"]}"{weight} '
                     f'style="font-variant-numeric: tabular-nums">{unit_format(value)}</text>')
    parts.append(f'<line x1="{NAME_WIDTH}" y1="2" x2="{NAME_WIDTH}" y2="{height - 2}" '
                 f'stroke="{colors["axis"]}" stroke-width="1"/>')
    parts.append("</svg>\n")
    return "\n".join(parts)


def ms(value):
    return f"{value:,.0f} ms"


def seconds(value):
    return f"{value:.2f} s"


def megabytes(value):
    return f"{value:,.0f} MB"


def plain(value):
    return f"{value:,.0f}"


def fps(value):
    return f"{value:.1f} fps"


def per_second(value):
    return f"{value:.2f}/s"


def one_decimal(value):
    return f"{value:.1f}"


def ms_one_decimal(value):
    return f"{value:.1f} ms"


FRAMES = (one_decimal, ms_one_decimal)  # 每秒显示的帧 / 每帧 CPU


def column(en, zh, measurement, metrics, condition, formats):
    """One table column: the metrics of a measurement under one condition; two metrics share a cell as "a / b".
    formats is one format for every metric or one per metric."""
    if callable(formats):
        formats = (formats,) * len(metrics)
    return {"en": en, "zh": zh}, measurement, metrics, condition, formats


def both(en, zh):
    return {"en": en, "zh": zh}


# A section is one marker in the documents: a chart of one metric under one condition, ranked best first, and a
# table with the programs in the chart's order. Table headers name their condition when it is not AMD.
SECTIONS = [
    {"marker": "startup", "chart": ("startup-warm", "mapped_ms", "amd", ms, True),
     "alt": both("Time until the first window appears, warm start, AMD GPU",
                 "热启动到第一次出窗口的时间，AMD 核显"),
     "columns": [
         column("Warm: window", "热启动：出窗口", "startup-warm", ("mapped_ms",), "amd", ms),
         column("Warm: done", "热启动：忙完", "startup-warm", ("settled_ms",), "amd", ms),
         column("Cold: window", "冷启动：出窗口", "startup-cold", ("mapped_ms",), "amd", ms),
         column("Cold: done", "冷启动：忙完", "startup-cold", ("settled_ms",), "amd", ms),
         column("CPU", "CPU", "startup-warm", ("cpu_ms",), "amd", ms),
         column("Memory", "内存", "startup-warm", ("pss_mb",), "amd", megabytes),
         column("Warm: window, NVIDIA", "热启动出窗口：NVIDIA", "startup-warm", ("mapped_ms",), "nvidia", ms),
         column("Warm: window, software", "热启动出窗口：软件渲染", "startup-warm", ("mapped_ms",), "software", ms),
     ]},
    {"marker": "open-100k", "chart": ("open-100k-warm", "settled_ms", "amd", ms, True),
     "alt": both("Time until a folder of 100,000 files is open and the program is idle, AMD GPU",
                 "打开 10 万个文件的文件夹到程序忙完的时间，AMD 核显"),
     "columns": [
         column("Window", "出窗口", "open-100k-warm", ("mapped_ms",), "amd", ms),
         column("Done", "忙完", "open-100k-warm", ("settled_ms",), "amd", ms),
         column("Cold: done", "冷启动：忙完", "open-100k-cold", ("settled_ms",), "amd", ms),
         column("CPU", "CPU", "open-100k-warm", ("cpu_ms",), "amd", ms),
         column("Memory", "内存", "open-100k-warm", ("pss_mb",), "amd", megabytes),
         column("Done, software", "忙完：软件渲染", "open-100k-warm", ("settled_ms",), "software", ms),
     ]},
    {"marker": "memory", "chart": ("memory-3k-icons", "loaded_mb", "amd", megabytes, True),
     "alt": both("Memory (PSS of the program and its services) once 3,000 files are shown as icons, AMD GPU",
                 "图标视图打开 3000 个文件、静下来以后的内存（程序加它的后台服务的 PSS），AMD 核显"),
     "columns": [
         column("300 icons", "300 个，图标", "memory-300-icons", ("loaded_mb", "peak_mb"), "amd", plain),
         column("300 list", "300 个，列表", "memory-300-list", ("loaded_mb", "peak_mb"), "amd", plain),
         column("3,000 icons", "3000 个，图标", "memory-3k-icons", ("loaded_mb", "peak_mb"), "amd", plain),
         column("20,000 icons", "2 万个，图标", "memory-20k-icons", ("loaded_mb", "peak_mb"), "amd", plain),
         column("Photos", "大照片", "memory-photos", ("loaded_mb", "peak_mb"), "amd", plain),
         column("100,000 list", "10 万个，列表", "memory-100k-list", ("loaded_mb", "peak_mb"), "amd", plain),
     ]},
    # 不列 NVIDIA：headless sway 在它上面一秒只发 56 次左右的帧回调，等回调的程序再快也只有 56 帧，不等回调的
    # （Dolphin 一秒交近 300 次）看着是 60，比的不是程序。
    {"marker": "scroll", "chart": ("scroll-icons", "cpu_ms_per_shown_frame", "amd", ms_one_decimal, True),
     "alt": both("CPU time per displayed frame scrolling 3,000 files shown as icons, AMD GPU",
                 "滚动图标视图里的 3000 个文件，每显示一帧用的 CPU，AMD 核显"),
     "columns": [
         column("List, software", "列表：软件渲染", "scroll-list", ("shown_fps", "cpu_ms_per_shown_frame"),
                "software", FRAMES),
         column("List, AMD", "列表：AMD", "scroll-list", ("shown_fps", "cpu_ms_per_shown_frame"), "amd", FRAMES),
         column("Icons, software", "图标：软件渲染", "scroll-icons", ("shown_fps", "cpu_ms_per_shown_frame"),
                "software", FRAMES),
         column("Icons, AMD", "图标：AMD", "scroll-icons", ("shown_fps", "cpu_ms_per_shown_frame"), "amd", FRAMES),
     ]},
    {"marker": "thumbnails", "chart": ("thumbnails", "seconds", "amd", seconds, True),
     "alt": both("Time until a 3,000-file folder shown as icons has its thumbnails and the program is idle, AMD GPU",
                 "图标视图打开 3000 个文件到缩略图做完、程序忙完的时间，AMD 核显"),
     "columns": [
         column("Time", "用时", "thumbnails", ("seconds",), "amd", seconds),
         column("CPU", "CPU", "thumbnails", ("cpu_ms",), "amd", ms),
         column("Thumbnails made", "做了几张", "thumbnails", ("count",), "amd", plain),
         column("Time, software", "用时：软件渲染", "thumbnails", ("seconds",), "software", seconds),
     ]},
    {"marker": "idle", "chart": ("idle", "cpu_ms", "amd", ms, True),
     "alt": both("CPU time used in 60 idle seconds, AMD GPU", "静置 60 秒用的 CPU，AMD 核显"),
     "columns": [
         column("CPU in 60 s", "60 秒 CPU", "idle", ("cpu_ms",), "amd", ms),
         column("Wakeups", "唤醒", "idle", ("wakeups",), "amd", per_second),
         column("Threads", "线程", "idle", ("threads",), "amd", plain),
         column("Processes", "进程", "idle", ("processes",), "amd", plain),
         column("CPU in 60 s, software", "60 秒 CPU：软件渲染", "idle", ("cpu_ms",), "software", ms),
     ]},
    {"marker": "switch", "chart": ("switch-still", "enter_ms", "amd", ms, True),
     "alt": both("Time from the key press until a 1,000-file folder is drawn, animations off, AMD GPU",
                 "从按键到 1000 个文件的子文件夹画完的时间，系统里关了动画，AMD 核显"),
     "columns": [
         column("Enter, animations off", "进入：关了动画", "switch-still", ("enter_ms",), "amd", ms),
         column("Back, animations off", "退回：关了动画", "switch-still", ("back_ms",), "amd", ms),
         column("Enter: first response", "进入：有反应", "switch", ("enter_first_ms",), "amd", ms_one_decimal),
         column("Enter: done", "进入：画完", "switch", ("enter_ms",), "amd", ms),
         column("Back: done", "退回：画完", "switch", ("back_ms",), "amd", ms),
         column("Enter: done, NVIDIA", "进入画完：NVIDIA", "switch", ("enter_ms",), "nvidia", ms),
         column("Enter: done, software", "进入画完：软件渲染", "switch", ("enter_ms",), "software", ms),
     ]},
    {"marker": "copy", "chart": ("copy", "seconds", "amd", seconds, True),
     "alt": both("Time to copy 10,000 small files, AMD GPU", "复制 1 万个小文件的用时，AMD 核显"),
     "columns": [
         column("Time", "用时", "copy", ("seconds",), "amd", seconds),
         column("CPU", "CPU", "copy", ("cpu_ms",), "amd", ms),
         column("Time, software", "用时：软件渲染", "copy", ("seconds",), "software", seconds),
         column("CPU, software", "CPU：软件渲染", "copy", ("cpu_ms",), "software", ms),
     ]},
    {"marker": "search", "chart": ("search", "seconds", "amd", seconds, True),
     "alt": both("Time to search 100,000 files by name without an index, AMD GPU",
                 "不用索引按名字搜 10 万个文件的用时，AMD 核显"),
     "columns": [
         column("Time", "用时", "search", ("seconds",), "amd", seconds),
         column("CPU", "CPU", "search", ("cpu_ms",), "amd", ms),
         column("Time, software", "用时：软件渲染", "search", ("seconds",), "software", seconds),
     ]},
]


KILLED_NOTE = {
    "en": "† Ran out of the container's 8 GB memory limit and was ended by the kernel; the peak is the limit.",
    "zh": "† 用满了容器 8 GB 的内存上限，被内核结束；峰值就是这个上限。",
}


def metric_value(collected, measurement, metric, condition, program):
    found = collected.get((measurement, condition, program))
    return found.get(metric) if isinstance(found, dict) else None


def section_block(collected, section, language, docs):
    marker = section["marker"]
    measurement, metric, condition, unit_format, lower_better = section["chart"]
    ranked = sorted(((program, metric_value(collected, measurement, metric, condition, program))
                     for program in PROGRAMS
                     if metric_value(collected, measurement, metric, condition, program) is not None),
                    key=lambda row: row[1], reverse=not lower_better)
    lines = []
    if ranked:
        for theme in THEMES:
            Path(docs, "benchmark", f"{marker}-{theme}.svg").write_text(chart(ranked, theme, unit_format))
        lines += ["<picture>",
                  f'  <source media="(prefers-color-scheme: dark)" srcset="benchmark/{marker}-dark.svg">',
                  f'  <img alt="{section["alt"][language]}" src="benchmark/{marker}-light.svg">',
                  "</picture>", ""]
    # 一种条件还没测的列不出。
    columns = [found for found in section["columns"]
               if any((found[1], found[3], program) in collected for program in PROGRAMS)]
    lines.append("| | " + " | ".join(header[language] for header, *_ in columns) + " |")
    lines.append("|---|" + "---:|" * len(columns))
    killed = False
    # 这一轮一项都没测的程序不列出；测了但这项没有数的列「—」。
    tested = {program for _, _, program in collected}
    order = [program for program, _ in ranked]
    order += [program for program in PROGRAMS if program in tested and program not in order]
    for program in order:
        cells = []
        for _, column_measurement, metrics, column_condition, formats in columns:
            values = [metric_value(collected, column_measurement, name, column_condition, program) for name in metrics]
            cell = ("—" if any(value is None for value in values)
                    else " / ".join(form(value) for form, value in zip(formats, values)))
            if metric_value(collected, column_measurement, "killed", column_condition, program):
                cell += " †"
                killed = True
            cells.append(cell)
        name = f"**{PROGRAMS[program]}**" if program == "bennu" else PROGRAMS[program]
        lines.append(f"| {name} | " + " | ".join(cells) + " |")
    if killed:
        lines += ["", KILLED_NOTE[language]]
    return "\n".join(lines)


def fill_markers(document, blocks):
    text = Path(document).read_text()
    for marker, block in blocks.items():
        start, end = f"<!-- bench:{marker} -->", f"<!-- /bench:{marker} -->"
        if start not in text:
            continue
        head, rest = text.split(start, 1)
        _, tail = rest.split(end, 1)
        text = f"{head}{start}\n{block}\n{end}{tail}"
    Path(document).write_text(text)


def main():
    results, docs = sys.argv[1], sys.argv[2]
    collected = collect(results)
    os.makedirs(Path(docs, "benchmark"), exist_ok=True)
    write_csv(collected, Path(docs, "benchmark", "results.csv"))
    for language, document in (("en", "benchmark.md"), ("zh", "benchmark.zh-CN.md")):
        if Path(docs, document).exists():
            fill_markers(Path(docs, document), {
                section["marker"]: section_block(collected, section, language, docs) for section in SECTIONS
                if any(name == section["chart"][0] for name, _, _ in collected)})


if __name__ == "__main__":
    main()
