# Benchmark

[简体中文](benchmark.zh-CN.md)

Bennu, Dolphin, Nautilus, Thunar and Nemo measured on the same computer with the same files. The scripts are in [`bench/`](../bench/README.md), so you can run them yourself; the raw numbers are in [`benchmark/results.csv`](benchmark/results.csv), the earlier ones in [`benchmark/results-532f9db7.csv`](benchmark/results-532f9db7.csv).

Measured on 31 December 2026 with Bennu as of commit [`ef6854c0`](https://github.com/nsjsv/Bennu/commit/ef6854c00d58f2751dbc116c2a5894a9aa1af214), Dolphin 26.12.0, Nautilus 51.2, Thunar 4.20.11 and Nemo 6.8.7. In every chart shorter is better, and each table follows the order of its chart.

What was not measured again keeps the numbers of 29 and 30 December 2026, with Bennu as of commit [`532f9db7`](https://github.com/nsjsv/Bennu/commit/532f9db7) and the same versions of the others. Those tables say "earlier run". The two runs were not made under the same conditions (see [Method](#method)), so compare within a table, not between them.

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

## Method

- Computer: a Ryzen 9 7940H laptop, plugged in, performance mode. AMD is the integrated Radeon 780M, NVIDIA is an RTX 4060. Arch Linux with kernel 6.18.
- Every measurement starts a new container, so settings, caches and services are new each time. The container runs a sway desktop at 1920×1080 and 60 Hz without a real screen.
- In the earlier run the tests had 4 cores to themselves and everything else was moved to other cores. In the run of 31 December the desktop kept using those cores too, which made most numbers of the other four 10 to 30% higher.
- All programs get the same files and the same keyboard and scroll input and take turns. Each number is a median: 31 December 5 starts, 3 openings of the 100,000 files, 8 times in and out of a folder, 3 copies, 3 searches, 2 rounds of scrolling and thumbnails; earlier run 3 to 10 each, and one per case in the memory table.
- On 31 December Bennu's first round of opening the 100,000 files and of entering folders was unsteady (272 ms and 36 ms), so it was measured again, 16 and 32 more times, without repeating the others. The tables show the median of all three rounds.
- Bennu as of `ef6854c0` is a local release build of that commit, not a published package.
- Everything is on default settings, except for the view and each program's own preview panel, which is switched on. The interface language is English; in Chinese, Thunar needs over a second longer to open the 100,000 files.
- Services such as thumbnailers, indexers and network locations count only when the program itself started them. CPU time comes from kernel cgroups, so processes that exit in between are not missed.
- These are numbers from one computer. Other hardware and other files will give other results.
