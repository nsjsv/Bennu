# Benchmark

[简体中文](benchmark.zh-CN.md)

Bennu, Dolphin, Nautilus, Thunar and Nemo measured on the same computer with the same files. The scripts are in [`bench/`](../bench/README.md), so you can run them yourself; the raw numbers are in [`benchmark/results.csv`](benchmark/results.csv).

Measured on 29 and 30 December 2026 with Bennu 0.7.0-rc.7 (the released package), Dolphin 26.12.0, Nautilus 51.2, Thunar 4.20.11 and Nemo 6.8.7. In every chart shorter is better, and each table follows the order of its chart.

## Where Bennu does not win

- **Copying 10,000 small files**: as fast as Nautilus and Nemo, not faster, though with much less CPU time.
- **Memory while looking through photos**: Nemo uses less. It has no preview and skips thumbnails for large pictures; among the programs that do preview, Bennu uses the least.
- **Making thumbnails**: Nemo finishes sooner, for the same reason. Dolphin and Nautilus take longer partly because they also make thumbnails for files that are off screen, see the "Thumbnails made" column.
- **Searching**: as fast as Dolphin.
- **Threads**: Dolphin keeps 19 open, Bennu 40 including its search service; when idle, none of Bennu's wake up.
- **Entering and leaving folders**: Bennu animates the change, so it takes longer until the picture stops moving. Only with animations off does the time show how fast a folder is read and drawn. Both are listed.

## Start-up

Opening an almost empty folder. "Window" is the first time the window shows anything, "done" is when neither the program nor its services use the CPU any more. Before a cold start the program's files are dropped from the memory cache, which is close to the first start after booting.

<!-- bench:startup -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/startup-dark.svg">
  <img alt="Time until the first window appears, warm start, AMD GPU" src="benchmark/startup-light.svg">
</picture>

| | Warm: window | Warm: done | Cold: window | Cold: done | CPU | Memory | Warm: window, NVIDIA |
|---|---:|---:|---:|---:|---:|---:|---:|
| **Bennu** | 55 ms | 61 ms | 101 ms | 126 ms | 42 ms | 58 MB | 54 ms |
| Dolphin | 138 ms | 322 ms | 266 ms | 516 ms | 154 ms | 86 MB | 141 ms |
| Nautilus | 198 ms | 292 ms | 296 ms | 408 ms | 402 ms | 141 MB | 402 ms |
| Thunar | 200 ms | 202 ms | 255 ms | 327 ms | 221 ms | 95 MB | 200 ms |
| Nemo | 287 ms | 374 ms | 385 ms | 469 ms | 342 ms | 71 MB | 288 ms |
<!-- /bench:startup -->

## Opening a folder of 100,000 files

List view.

<!-- bench:open-100k -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/open-100k-dark.svg">
  <img alt="Time until a folder of 100,000 files is open and the program is idle, AMD GPU" src="benchmark/open-100k-light.svg">
</picture>

| | Window | Done | Cold: done | CPU | Memory |
|---|---:|---:|---:|---:|---:|
| **Bennu** | 50 ms | 209 ms | 236 ms | 320 ms | 100 MB |
| Dolphin | 126 ms | 876 ms | 976 ms | 1,039 ms | 198 MB |
| Nautilus | 192 ms | 2,153 ms | 2,346 ms | 2,727 ms | 318 MB |
| Thunar | 211 ms | 7,802 ms | 8,094 ms | 8,597 ms | 454 MB |
| Nemo | 287 ms | 11,355 ms | 11,289 ms | 14,072 ms | 227 MB |
<!-- /bench:open-100k -->

## Memory

Open the folder, wait, scroll, preview 25 files in a row, wait again. The first number in each cell is after opening, once things are quiet; the second is the highest during the whole run, in MB. It counts the program and all of its own services: thumbnails, previews, indexing, network locations. Bennu's search service is included. Shared libraries are divided among the programs using them (PSS).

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

Scrolling down at a steady speed for 5 seconds and back up for 5 seconds on a 60 Hz screen. The same touchpad movement scrolls up to ten times as far in one program as in another, so the input is divided by each program's factor and the content moves at about 3,000 pixels per second everywhere. Each cell is the number of frames per second that really reached the screen, and the CPU time per displayed frame. The icon view holds 3,000 mixed files and is scrolled once the program is idle. Where no thumbnails exist yet, all five draw the type icon; Nautilus and Thunar also make thumbnails in the background while scrolling, which is most of their CPU use. NVIDIA is left out here: the test desktop itself only refreshed about 56 times per second on it, so the frame counts cannot be compared.

<!-- bench:scroll -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/scroll-dark.svg">
  <img alt="CPU time per displayed frame scrolling 3,000 files shown as icons, AMD GPU" src="benchmark/scroll-light.svg">
</picture>

| | List, AMD | Icons, AMD |
|---|---:|---:|
| **Bennu** | 60.0 / 2.7 ms | 60.0 / 2.8 ms |
| Nemo | 60.0 / 7.6 ms | 60.0 / 5.0 ms |
| Dolphin | 60.0 / 4.3 ms | 60.0 / 11.9 ms |
| Nautilus | 59.8 / 5.2 ms | 55.5 / 35.5 ms |
| Thunar | 59.1 / 8.6 ms | 59.1 / 63.8 ms |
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
| Nemo | 1.76 s | 2,705 ms | 35 |
| **Bennu** | 2.17 s | 5,288 ms | 31 |
| Thunar | 14.79 s | 23,408 ms | 72 |
| Dolphin | 15.46 s | 55,536 ms | 248 |
| Nautilus | 29.30 s | 58,135 ms | 354 |
<!-- /bench:thumbnails -->

## Idle

300 mixed files open in the icon view, left alone for 60 seconds.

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

From the keyboard in the list view: into a subfolder of 1,000 files and back, 20 times each, median. "First response" is from the key press to the first change on screen, "done" is until nothing changes any more, transitions included.

<!-- bench:switch -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/switch-dark.svg">
  <img alt="Time from the key press until a 1,000-file folder is drawn, animations off, AMD GPU" src="benchmark/switch-light.svg">
</picture>

| | Enter, animations off | Back, animations off | Enter: first response | Enter: done | Back: done | Enter: done, NVIDIA |
|---|---:|---:|---:|---:|---:|---:|
| **Bennu** | 21 ms | 22 ms | 2.7 ms | 220 ms | 395 ms | 227 ms |
| Dolphin | 92 ms | 472 ms | 6.5 ms | 91 ms | 474 ms | 98 ms |
| Nautilus | 146 ms | 312 ms | 19.3 ms | 147 ms | 313 ms | 136 ms |
| Thunar | 192 ms | 173 ms | 7.9 ms | 203 ms | 173 ms | 191 ms |
| Nemo | 468 ms | 420 ms | 4.8 ms | 469 ms | 420 ms | 465 ms |
<!-- /bench:switch -->

## Copying 10,000 small files

0 to 64 KB each: select all, copy, paste into an open empty folder, until the number of files and the total size match. Everything is read from and written to memory, so this compares the programs, not the disk.

<!-- bench:copy -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/copy-dark.svg">
  <img alt="Time to copy 10,000 small files, AMD GPU" src="benchmark/copy-light.svg">
</picture>

| | Time | CPU |
|---|---:|---:|
| **Bennu** | 0.74 s | 1,792 ms |
| Nautilus | 0.74 s | 9,775 ms |
| Nemo | 0.75 s | 10,811 ms |
| Dolphin | 2.60 s | 4,101 ms |
| Thunar | 39.79 s | 62,479 ms |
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
| **Bennu** | 0.17 s | 178 ms |
| Dolphin | 0.17 s | 696 ms |
| Thunar | 0.43 s | 646 ms |
| Nemo | 1.23 s | 1,272 ms |
| Nautilus | 1.63 s | 698 ms |
<!-- /bench:search -->

## Installed size

Installed on an Arch Linux that has only the base system: the program and every package that has to come with it, counted by the space they take once installed.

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

- Computer: a Ryzen 9 7940H laptop, plugged in, performance mode. The tests had 4 cores to themselves; everything else was moved to other cores. AMD is the integrated Radeon 780M, NVIDIA is an RTX 4060. Arch Linux with kernel 6.18.
- Every measurement starts a new container, so settings, caches and services are new each time. The container runs a sway desktop at 1920×1080 and 60 Hz without a real screen.
- All programs get the same files and the same keyboard and scroll input and take turns. Each number is the median of 3 to 10 runs; the memory table is one run per case.
- Everything is on default settings, except for the view and each program's own preview panel, which is switched on. The interface language is English; in Chinese, Thunar needs over a second longer to open the 100,000 files.
- Services such as thumbnailers, indexers and network locations count only when the program itself started them. CPU time comes from kernel cgroups, so processes that exit in between are not missed.
- These are numbers from one computer. Other hardware and other files will give other results.
