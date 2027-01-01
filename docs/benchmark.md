# Benchmark

[简体中文](benchmark.zh-CN.md)

Bennu, Dolphin, Nautilus, Thunar and Nemo measured on the same computer with the same files. The scripts are in [`bench/`](../bench/README.md), so you can run them yourself; the raw numbers are in [`benchmark/results.csv`](benchmark/results.csv), the earlier ones in [`benchmark/results-532f9db7.csv`](benchmark/results-532f9db7.csv).

Measured on 31 December 2026 with Bennu as of commit [`ef6854c0`](https://github.com/nsjsv/Bennu/commit/ef6854c00d58f2751dbc116c2a5894a9aa1af214), Dolphin 26.12.0, Nautilus 51.2, Thunar 4.20.11 and Nemo 6.8.7. In every chart shorter is better, and each table follows the order of its chart.

What was not measured again keeps the numbers of 29 and 30 December 2026, with Bennu as of commit [`532f9db7`](https://github.com/nsjsv/Bennu/commit/532f9db7) and the same versions of the others. Those tables say "earlier run". The two runs were not made under the same conditions (see [Method](#method)), so compare within a table, not between them.

The library that draws Bennu's windows is compared with other UI libraries in a part of its own: [UI library](#ui-library).

## Where Bennu does not win

- **Memory while looking through photos**: Nemo uses less. It has no preview and skips thumbnails for large pictures; among the programs that do preview, Bennu uses the least.
- **Making thumbnails**: Nemo finishes sooner, for the same reason. Dolphin and Nautilus take longer partly because they also make thumbnails for files that are off screen, see the "Thumbnails made" column.
- **Searching**: 0.17 s against 0.23 s for Dolphin is too close to call, since the scripts only look every 0.05 s.
- **Frames while scrolling**: Dolphin showed every frame. Bennu missed about 1 in 100 in the list and 1 in 200 in the icon view.
- **Threads**: Dolphin keeps 19 open, Bennu 40 including its search service; when idle, none of Bennu's wake up.
- **Entering and leaving folders**: Bennu animates the change, so it takes longer until the picture stops moving: 220 ms, against 91 ms in Dolphin. Only with animations off does the time show how fast a folder is read and drawn. Both are listed.

## Start-up

Opening an almost empty folder. "Window" is the first time the window shows anything, "done" is when neither the program nor its services use the CPU any more.

<!-- bench:startup -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/startup-dark.svg">
  <img alt="Time until the first window appears, warm start, AMD GPU" src="benchmark/startup-light.svg">
</picture>

| | Warm: window | Warm: done | CPU | Memory |
|---|---:|---:|---:|---:|
| **Bennu** | 57 ms | 73 ms | 40 ms | 57 MB |
| Dolphin | 155 ms | 359 ms | 185 ms | 86 MB |
| Nautilus | 232 ms | 332 ms | 467 ms | 143 MB |
| Thunar | 253 ms | 253 ms | 266 ms | 96 MB |
| Nemo | 369 ms | 488 ms | 436 ms | 72 MB |
<!-- /bench:startup -->

Cold starts and NVIDIA, earlier run. Before a cold start the program's files are dropped from the memory cache, which is close to the first start after booting.

| | Cold: window | Cold: done | Cold, 100,000 files: done | Warm: window, NVIDIA |
|---|---:|---:|---:|---:|
| **Bennu** | 101 ms | 126 ms | 236 ms | 54 ms |
| Thunar | 255 ms | 327 ms | 8,094 ms | 200 ms |
| Dolphin | 266 ms | 516 ms | 976 ms | 141 ms |
| Nautilus | 296 ms | 408 ms | 2,346 ms | 402 ms |
| Nemo | 385 ms | 469 ms | 11,289 ms | 288 ms |

## Opening a folder of 100,000 files

List view.

<!-- bench:open-100k -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/open-100k-dark.svg">
  <img alt="Time until a folder of 100,000 files is open and the program is idle, AMD GPU" src="benchmark/open-100k-light.svg">
</picture>

| | Window | Done | CPU | Memory |
|---|---:|---:|---:|---:|
| **Bennu** | 49 ms | 250 ms | 362 ms | 99 MB |
| Dolphin | 184 ms | 983 ms | 1,165 ms | 200 MB |
| Nautilus | 236 ms | 2,525 ms | 3,155 ms | 317 MB |
| Thunar | 261 ms | 9,102 ms | 10,007 ms | 454 MB |
| Nemo | 360 ms | 13,293 ms | 16,243 ms | 225 MB |
<!-- /bench:open-100k -->

## Memory

Earlier run. Open the folder, wait, scroll, preview 25 files in a row, wait again. The first number in each cell is after opening, once things are quiet; the second is the highest during the whole run, in MB. It counts the program and all of its own services: thumbnails, previews, indexing, network locations. Bennu's search service is included. Shared libraries are divided among the programs using them (PSS). Graphics memory is not counted. Since this run Bennu has started to draw with the graphics chip while scrolling, which takes about 40 MB of graphics memory until 10 seconds after it stops.

<!-- bench:memory -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/memory-dark.svg">
  <img alt="Memory (PSS of the program and its services) once 3,000 files are shown as icons, AMD GPU" src="benchmark/memory-light.svg">
</picture>

| | 300 icons | 300 list | 3,000 icons | 20,000 icons | Photos | 100,000 list |
|---|---:|---:|---:|---:|---:|---:|
| **Bennu** | 68 / 158 | 60 / 173 | 68 / 195 | 71 / 191 | 69 / 125 | 101 / 106 |
| Nemo | 77 / 98 | 79 / 100 | 88 / 157 | 162 / 302 | 70 / 85 | 227 / 229 |
| Dolphin | 261 / 1,833 | 248 / 1,875 | 267 / 1,892 | 269 / 2,606 | 161 / 1,837 | 197 / 219 |
| Thunar | 325 / 2,289 | 282 / 2,387 | 297 / 2,674 | 154 / 2,699 | 345 / 1,253 | 454 / 454 |
| Nautilus | 265 / 1,505 | 278 / 936 | 373 / 1,181 | 411 / 1,289 | 154 / 2,513 | 281 / 401 |
<!-- /bench:memory -->

The mixed files are photos (up to 12000×9000), videos, PDFs, archives, source code and spreadsheets. Nemo has no preview, so that step only moves the selection.

## Scrolling

Scrolling down at a steady speed for 5 seconds and back up for 5 seconds on a 60 Hz screen. The same touchpad movement scrolls up to ten times as far in one program as in another, so the input is divided by each program's factor and the content moves at about 3,000 pixels per second everywhere. Each cell is the number of frames per second that really reached the screen, and the CPU time per displayed frame; work done by the graphics chip is not in it, and Bennu and Nautilus draw with that while scrolling. The icon view holds 3,000 mixed files and is scrolled once the program is idle. Where no thumbnails exist yet, all five draw the type icon; Nautilus and Thunar also make thumbnails in the background while scrolling, which is most of their CPU use. NVIDIA is left out here: the test desktop itself only refreshed about 56 times per second on it, so the frame counts cannot be compared.

<!-- bench:scroll -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/scroll-dark.svg">
  <img alt="CPU time per displayed frame scrolling 3,000 files shown as icons, AMD GPU" src="benchmark/scroll-light.svg">
</picture>

| | List, AMD | Icons, AMD |
|---|---:|---:|
| **Bennu** | 59.2 / 2.2 ms | 59.8 / 2.6 ms |
| Nemo | 58.8 / 9.3 ms | 58.9 / 6.3 ms |
| Dolphin | 60.0 / 6.1 ms | 60.0 / 14.7 ms |
| Nautilus | 58.5 / 6.1 ms | 54.1 / 36.4 ms |
| Thunar | 57.5 / 10.4 ms | 58.1 / 63.8 ms |
<!-- /bench:scroll -->

## Thumbnails

Opening 3,000 mixed files in the icon view with no thumbnails made before, until the program is done. The programs make different numbers of thumbnails: some only for what is visible, some skip large pictures, some also do what is off screen. Read the time together with the count.

<!-- bench:thumbnails -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/thumbnails-dark.svg">
  <img alt="Time until a 3,000-file folder shown as icons has its thumbnails and the program is idle, AMD GPU" src="benchmark/thumbnails-light.svg">
</picture>

| | Time | CPU | Thumbnails made |
|---|---:|---:|---:|
| Nemo | 1.91 s | 3,050 ms | 35 |
| **Bennu** | 2.27 s | 5,517 ms | 31 |
| Thunar | 16.70 s | 26,672 ms | 72 |
| Dolphin | 18.23 s | 65,469 ms | 248 |
| Nautilus | 34.28 s | 67,224 ms | 354 |
<!-- /bench:thumbnails -->

## Idle

Earlier run. 300 mixed files open in the icon view, left alone for 60 seconds.

<!-- bench:idle -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/idle-dark.svg">
  <img alt="CPU time used in 60 idle seconds, AMD GPU" src="benchmark/idle-light.svg">
</picture>

| | CPU in 60 s | Wakeups | Threads | Processes |
|---|---:|---:|---:|---:|
| **Bennu** | 4 ms | 0.00/s | 40 | 8 |
| Nemo | 10 ms | 0.85/s | 39 | 14 |
| Dolphin | 10 ms | 0.05/s | 19 | 10 |
| Nautilus | 18 ms | 0.92/s | 67 | 22 |
| Thunar | 19 ms | 1.80/s | 62 | 18 |
<!-- /bench:idle -->

## Entering and leaving folders

From the keyboard in the list view, with animations turned off in the system: into a subfolder of 1,000 files and back, from the key press until nothing on screen changes any more.

<!-- bench:switch -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/switch-dark.svg">
  <img alt="Time from the key press until a 1,000-file folder is drawn, animations off, AMD GPU" src="benchmark/switch-light.svg">
</picture>

| | Enter, animations off | Back, animations off |
|---|---:|---:|
| **Bennu** | 22 ms | 22 ms |
| Dolphin | 96 ms | 487 ms |
| Nautilus | 168 ms | 327 ms |
| Thunar | 195 ms | 174 ms |
| Nemo | 472 ms | 421 ms |
<!-- /bench:switch -->

With animations on, earlier run. "First response" is from the key press to the first change on screen; "done" includes the transitions.

| | Enter: first response | Enter: done | Back: done | Enter: done, NVIDIA |
|---|---:|---:|---:|---:|
| Dolphin | 6.5 ms | 91 ms | 474 ms | 98 ms |
| Nautilus | 19.3 ms | 147 ms | 313 ms | 136 ms |
| Thunar | 7.9 ms | 203 ms | 173 ms | 191 ms |
| **Bennu** | 2.7 ms | 220 ms | 395 ms | 227 ms |
| Nemo | 4.8 ms | 469 ms | 420 ms | 465 ms |

## Copying 10,000 small files

0 to 64 KB each: select all, copy, paste into an open empty folder, until the number of files and the total size match. Everything is read from and written to memory, so this compares the programs, not the disk.

<!-- bench:copy -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/copy-dark.svg">
  <img alt="Time to copy 10,000 small files, AMD GPU" src="benchmark/copy-light.svg">
</picture>

| | Time | CPU |
|---|---:|---:|
| **Bennu** | 0.55 s | 1,324 ms |
| Nemo | 0.91 s | 12,687 ms |
| Nautilus | 1.02 s | 11,555 ms |
| Dolphin | 3.02 s | 4,519 ms |
| Thunar | 47.37 s | 81,190 ms |
<!-- /bench:copy -->

## Searching 100,000 files by name

Folders four levels deep, with the searched word in exactly 100 file names. Nobody uses an index. Measured from the last typed letter until the search is done.

<!-- bench:search -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/search-dark.svg">
  <img alt="Time to search 100,000 files by name without an index, AMD GPU" src="benchmark/search-light.svg">
</picture>

| | Time | CPU |
|---|---:|---:|
| **Bennu** | 0.17 s | 169 ms |
| Dolphin | 0.23 s | 748 ms |
| Thunar | 0.47 s | 688 ms |
| Nautilus | 1.12 s | 745 ms |
| Nemo | 1.23 s | 1,359 ms |
<!-- /bench:search -->

## Installed size

Installed on an Arch Linux that has only the base system: the program and every package that has to come with it, counted by the space they take once installed. For Bennu this is the package built from commit `532f9db7`; there is no package of the newer one.

| | On its own | Packages | With everything | Packages |
|---|---:|---:|---:|---:|
| **Bennu** | 220 MB | 52 | 886 MB | 198 |
| Thunar | 477 MB | 101 | 1024 MB | 245 |
| Nemo | 659 MB | 158 | 1011 MB | 247 |
| Nautilus | 1204 MB | 277 | 1354 MB | 298 |
| Dolphin | 1248 MB | 274 | 1317 MB | 291 |

- "On its own" is what the package manager always brings in.
- "With everything" adds the optional packages for picture, video and PDF thumbnails, archives, network shares and phones. Previewing Office files in Bennu also needs LibreOffice, which is not counted.
- On a computer that already runs KDE or GNOME most of these packages are there anyway, so much less is added.

## UI library

Bennu draws its windows with its own UI library, Tondo. Here it is beside MyGo, GPUI, nsh, zgui and Rune, all drawing the same three pictures in a window that fills the screen: a list of 100,000 rows that keeps scrolling, a long text that is wrapped to a new width in every frame, and 600 cells whose numbers and colours all change in every frame.

Measured on 1 January 2027 with Tondo as of commit [`ef6854c0`](https://github.com/nsjsv/Bennu/commit/ef6854c00d58f2751dbc116c2a5894a9aa1af214), MyGo [`a51cbd6`](https://github.com/egoist/mygo/tree/a51cbd6aed231f19409c385d1d0102918cc614ce/benchmarks), GPUI 0.2.2, nsh 0.8.0, zgui 0.1.0 and Rune 0.0.1. The raw numbers, with every combination of screen, refresh rate and graphics, are in [`benchmark/ui-results.csv`](benchmark/ui-results.csv).

Keep in mind:

- The programs of the other five come from MyGo's repository, not from each library's own authors, so they may not use the fastest way. Tondo's test program is not published.
- To run here, nsh was switched to its Linux backend, and on discrete graphics MyGo runs with `GDK_DISABLE=offload`.

Where Tondo does not win:

- **Memory on discrete graphics**: nsh uses less in 35 of 36 cases, because it needs far less graphics memory.
- **Opening a window**: Rune is a little faster, though both vary by more than the difference.
- **CPU on discrete graphics, list at 4K**: about the same as zgui.
- **Main memory alone**: GPUI uses slightly less with the list and the text, and far more graphics memory.

### Scrolling a list at 4K and 240 Hz

Integrated graphics. 100% is one CPU core kept busy. The CPU numbers in this part include what the desktop spends on putting the picture on the screen.

<!-- bench:ui-list -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/ui-list-dark.svg">
  <img alt="CPU use scrolling a list at 4K and 240 Hz, integrated graphics" src="benchmark/ui-list-light.svg">
</picture>

| | CPU | Frames per second | Graphics chip, per frame | Memory | Graphics memory |
|---|---:|---:|---:|---:|---:|
| **Tondo** | 14% | 243 | 0.38 ms | 43 MB | 82 MB |
| Rune | 20% | 240 | 2.1 ms | 67 MB | 146 MB |
| MyGo | 21% | 240 | 0.80 ms | 69 MB | 248 MB |
| zgui | 22% | 240 | 2.0 ms | 59 MB | 243 MB |
| GPUI | 31% | 242 | 0.86 ms | 42 MB | 313 MB |
| nsh | 32% | 242 | 1.1 ms | 89 MB | 107 MB |
<!-- /bench:ui-list -->

CPU use at other refresh rates, also at 4K:

<!-- bench:ui-rates -->
| | 60 Hz | 120 Hz | 165 Hz | 240 Hz |
|---|---:|---:|---:|---:|
| **Tondo** | 6% | 10% | 13% | 14% |
| Rune | 7% | 13% | 17% | 20% |
| MyGo | 10% | 16% | 18% | 21% |
| zgui | 7% | 11% | 13% | 22% |
| GPUI | 10% | 20% | 25% | 31% |
| nsh | 11% | 18% | 23% | 32% |
<!-- /bench:ui-rates -->

### Other screen sizes

Scrolling the list at 240 Hz on integrated graphics: CPU use, and memory plus graphics memory. The chart shows the memory at 4K. 1440p is scaled by 1.5 and 4K by 2.

<!-- bench:ui-screens -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/ui-screens-dark.svg">
  <img alt="Memory plus graphics memory scrolling a list at 4K, integrated graphics" src="benchmark/ui-screens-light.svg">
</picture>

| | 1080p | 1440p | 4K |
|---|---:|---:|---:|
| **Tondo** | 13% / 78 MB | 14% / 88 MB | 14% / 125 MB |
| nsh | 30% / 148 MB | 27% / 160 MB | 32% / 196 MB |
| Rune | 24% / 117 MB | 20% / 137 MB | 20% / 213 MB |
| zgui | 18% / 166 MB | 19% / 254 MB | 22% / 302 MB |
| MyGo | 21% / 151 MB | 21% / 188 MB | 21% / 317 MB |
| GPUI | 35% / 168 MB | 30% / 243 MB | 31% / 355 MB |
<!-- /bench:ui-screens -->

### Other pictures

At 4K and 240 Hz on integrated graphics: frames per second, and CPU time per frame.

<!-- bench:ui-pictures -->
| | List | Long text | 600 cells |
|---|---:|---:|---:|
| **Tondo** | 243 / 0.58 ms | 242 / 0.98 ms | 243 / 1.6 ms |
| MyGo | 240 / 0.88 ms | 179 / 1.5 ms | 238 / 2.3 ms |
| Rune | 240 / 0.83 ms | 240 / 2.4 ms | 142 / 7.1 ms |
| GPUI | 242 / 1.3 ms | 173 / 2.9 ms | 71 / 14.1 ms |
| nsh | 242 / 1.3 ms | 137 / 3.1 ms | 60 / 15.9 ms |
| zgui | 240 / 0.91 ms | 240 / 2.0 ms | 47 / 34.4 ms |
<!-- /bench:ui-pictures -->

### Without a graphics chip

Everything drawn by the CPU, 4K and 240 Hz. Several cores share the work, so a frame can take more CPU time than it lasts. GPUI, zgui and Rune cannot do this.

<!-- bench:ui-none -->
| | List | Long text | 600 cells | Memory, list |
|---|---:|---:|---:|---:|
| **Tondo** | 227 / 4.4 ms | 241 / 4.3 ms | 242 / 5.1 ms | 27 MB |
| nsh | 127 / 8.1 ms | 151 / 7.3 ms | 69 / 24.6 ms | 56 MB |
| MyGo | 50 / 46.1 ms | 74 / 38.4 ms | 60 / 43.0 ms | 185 MB |
<!-- /bench:ui-none -->

### Discrete graphics

The programs draw with the RTX 4060 while the desktop stays on the integrated graphics, as on most laptops. 4K and 240 Hz.

<!-- bench:ui-discrete -->
| | List | Long text | 600 cells | Memory, list | Graphics memory, list |
|---|---:|---:|---:|---:|---:|
| nsh | 241 / 1.5 ms | 126 / 3.2 ms | 59 / 15.4 ms | 102 MB | 43 MB |
| Rune | 240 / 0.99 ms | 240 / 2.3 ms | 146 / 6.9 ms | 128 MB | 118 MB |
| **Tondo** | 241 / 0.71 ms | 240 / 1.2 ms | 241 / 1.8 ms | 86 MB | 177 MB |
| zgui | 242 / 0.79 ms | 248 / 2.1 ms | 49 / 33.5 ms | 122 MB | 218 MB |
| MyGo | 242 / 1.7 ms | 177 / 2.2 ms | 237 / 3.0 ms | 149 MB | 239 MB |
| GPUI | 242 / 1.4 ms | 172 / 3.1 ms | 71 / 14.2 ms | 176 MB | 334 MB |
<!-- /bench:ui-discrete -->

### Opening a window

A window with one number and a few buttons, at 1440p on integrated graphics. "Window" is when the window appears; it may not be completely drawn yet.

<!-- bench:ui-opening -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/ui-opening-dark.svg">
  <img alt="Time until the window appears, integrated graphics" src="benchmark/ui-opening-light.svg">
</picture>

| | Window | CPU | Memory | Graphics memory |
|---|---:|---:|---:|---:|
| Rune | 32 ms | 55 ms | 50 MB | 71 MB |
| **Tondo** | 42 ms | 44 ms | 45 MB | 10 MB |
| zgui | 77 ms | 67 ms | 52 MB | 97 MB |
| GPUI | 88 ms | 80 ms | 37 MB | 170 MB |
| MyGo | 120 ms | 112 ms | 64 MB | 90 MB |
| nsh | 156 ms | 136 ms | 82 MB | 68 MB |
<!-- /bench:ui-opening -->

## Method

- Computer: a Ryzen 9 7940H laptop with 32 GB of memory, integrated Radeon 780M and discrete RTX 4060, plugged in, performance mode. Arch Linux, kernel 6.18.
- Everything runs in a container that is new each time, on a virtual 1920×1080 screen at 60 Hz.
- Same files, same input, default settings, taking turns; each number is a median. Bennu got a few extra rounds of opening the 100,000 files and of entering folders.
- For the earlier run everything else was moved out of the way, so its numbers are a little lower.
- These are results from one computer.
