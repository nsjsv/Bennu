# 性能对比

[English](benchmark.md)

Bennu 和 Dolphin、Nautilus、Thunar、Nemo 在同一台电脑、同一批文件上的实测。量的脚本在 [`bench/`](../bench/README.md)，可以自己跑一遍；原始数在 [`benchmark/results.csv`](benchmark/results.csv)，早先那次的在 [`benchmark/results-532f9db7.csv`](benchmark/results-532f9db7.csv)。

2026-12-31 量的，Bennu 截止到提交 [`ef6854c0`](https://github.com/nsjsv/Bennu/commit/ef6854c00d58f2751dbc116c2a5894a9aa1af214)，别家是 Dolphin 26.12.0、Nautilus 51.2、Thunar 4.20.11、Nemo 6.8.7。每张图里越短越好，表按图里的名次排。

这次没重量的，留着 2026-12-29 到 30 日的数，那时 Bennu 截止到提交 [`532f9db7`](https://github.com/nsjsv/Bennu/commit/532f9db7)，别家版本一样；这些表都标了「早先那次」。两次的条件不一样（见[怎么量的](#怎么量的)），只能在同一张表里比，不要跨表比。

## 没赢的

- **看照片时的内存**：Nemo 更低。它没有预览，也跳过大图的缩略图；会预览的几家里 Bennu 最低。
- **做缩略图**：Nemo 更早做完，原因同上。Dolphin、Nautilus 用时长，一部分是因为连屏幕外面的也做了，看「做了几张」那一列。
- **搜索**：0.17 秒，Dolphin 0.23 秒。脚本每 0.05 秒才看一次，差这么点分不出谁快。
- **滚动时的帧数**：Dolphin 一帧没漏；Bennu 滚列表时大约 100 帧漏 1 帧，滚图标时 200 帧漏 1 帧。
- **线程数**：Dolphin 开着 19 个，Bennu 连搜索服务一共 40 个；放着不动时 Bennu 的一个都不醒。
- **进出文件夹**：Bennu 换文件夹有过渡动画，算到动画停下要更久：220 毫秒，Dolphin 91 毫秒；关掉动画才能比谁读得快、画得快，两种都列了。

## 启动

打开一个几乎空的文件夹。「出窗口」是窗口第一次有画面，「忙完」是程序和它的后台都不再用 CPU。

<!-- bench:startup -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/startup-dark.svg">
  <img alt="热启动到第一次出窗口的时间，AMD 核显" src="benchmark/startup-light.svg">
</picture>

| | 热启动：出窗口 | 热启动：忙完 | CPU | 内存 |
|---|---:|---:|---:|---:|
| **Bennu** | 57 ms | 73 ms | 40 ms | 57 MB |
| Dolphin | 155 ms | 359 ms | 185 ms | 86 MB |
| Nautilus | 232 ms | 332 ms | 467 ms | 143 MB |
| Thunar | 253 ms | 253 ms | 266 ms | 96 MB |
| Nemo | 369 ms | 488 ms | 436 ms | 72 MB |
<!-- /bench:startup -->

冷启动和 NVIDIA，早先那次。冷启动前把程序用到的文件从内存缓存里清掉，和开机后第一次打开差不多。

| | 冷启动：出窗口 | 冷启动：忙完 | 冷启动，10 万个文件：忙完 | 热启动出窗口：NVIDIA |
|---|---:|---:|---:|---:|
| **Bennu** | 101 ms | 126 ms | 236 ms | 54 ms |
| Thunar | 255 ms | 327 ms | 8,094 ms | 200 ms |
| Dolphin | 266 ms | 516 ms | 976 ms | 141 ms |
| Nautilus | 296 ms | 408 ms | 2,346 ms | 402 ms |
| Nemo | 385 ms | 469 ms | 11,289 ms | 288 ms |

## 打开 10 万个文件的文件夹

列表视图。

<!-- bench:open-100k -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/open-100k-dark.svg">
  <img alt="打开 10 万个文件的文件夹到程序忙完的时间，AMD 核显" src="benchmark/open-100k-light.svg">
</picture>

| | 出窗口 | 忙完 | CPU | 内存 |
|---|---:|---:|---:|---:|
| **Bennu** | 49 ms | 250 ms | 362 ms | 99 MB |
| Dolphin | 184 ms | 983 ms | 1,165 ms | 200 MB |
| Nautilus | 236 ms | 2,525 ms | 3,155 ms | 317 MB |
| Thunar | 261 ms | 9,102 ms | 10,007 ms | 454 MB |
| Nemo | 360 ms | 13,293 ms | 16,243 ms | 225 MB |
<!-- /bench:open-100k -->

## 内存

早先那次。打开文件夹、静置、滚动、连着预览 25 个文件、再静置。每格前一个数是打开后静下来的，后一个是整个过程里最高的，单位 MB。算的是程序加上它自己的全部后台：缩略图、预览、索引、网络位置这些；Bennu 的搜索服务也算在里面。共用的库按用到的程序平摊（PSS），显存没算。这次量完以后 Bennu 改成滚动时用显卡画，会多占 40 MB 左右显存，停下 10 秒后还掉。

<!-- bench:memory -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/memory-dark.svg">
  <img alt="图标视图打开 3000 个文件、静下来以后的内存（程序加它的后台服务的 PSS），AMD 核显" src="benchmark/memory-light.svg">
</picture>

| | 300 个，图标 | 300 个，列表 | 3000 个，图标 | 2 万个，图标 | 大照片 | 10 万个，列表 |
|---|---:|---:|---:|---:|---:|---:|
| **Bennu** | 68 / 158 | 60 / 173 | 68 / 195 | 71 / 191 | 69 / 125 | 101 / 106 |
| Nemo | 77 / 98 | 79 / 100 | 88 / 157 | 162 / 302 | 70 / 85 | 227 / 229 |
| Dolphin | 261 / 1,833 | 248 / 1,875 | 267 / 1,892 | 269 / 2,606 | 161 / 1,837 | 197 / 219 |
| Thunar | 325 / 2,289 | 282 / 2,387 | 297 / 2,674 | 154 / 2,699 | 345 / 1,253 | 454 / 454 |
| Nautilus | 265 / 1,505 | 278 / 936 | 373 / 1,181 | 411 / 1,289 | 154 / 2,513 | 281 / 401 |
<!-- /bench:memory -->

混合文件里有照片（最大 12000×9000）、视频、PDF、压缩包、代码和表格。Nemo 没有预览，那一步只是移动选中。

## 滚动

匀速往下滚 5 秒、再往上 5 秒，屏幕 60 Hz。同样的触摸板动作，各家走的距离能差十倍，所以给每家的输入按它的倍数除过，内容都以每秒约 3000 像素动。每格是每秒真正显示出来的帧数，和每显示一帧用的 CPU；显卡干的活不算在里面，滚动时用显卡画的是 Bennu 和 Nautilus。图标视图是 3000 个混合文件，等程序忙完再滚。滚过还没做缩略图的地方，五家都先画类型图标；Nautilus 和 Thunar 同时在后台做缩略图，它们的 CPU 大半花在这上面。NVIDIA 没列：在它上面，测试用的虚拟桌面自己每秒只刷新 56 次左右，帧数比不了。

<!-- bench:scroll -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/scroll-dark.svg">
  <img alt="滚动图标视图里的 3000 个文件，每显示一帧用的 CPU，AMD 核显" src="benchmark/scroll-light.svg">
</picture>

| | 列表：AMD | 图标：AMD |
|---|---:|---:|
| **Bennu** | 59.2 / 2.2 ms | 59.8 / 2.6 ms |
| Nemo | 58.8 / 9.3 ms | 58.9 / 6.3 ms |
| Dolphin | 60.0 / 6.1 ms | 60.0 / 14.7 ms |
| Nautilus | 58.5 / 6.1 ms | 54.1 / 36.4 ms |
| Thunar | 57.5 / 10.4 ms | 58.1 / 63.8 ms |
<!-- /bench:scroll -->

## 缩略图

图标视图打开 3000 个混合文件，之前没有任何缩略图，到程序忙完为止。各家做几张不一样：有的只做看得见的，有的跳过大图，有的连看不见的也做，所以时间要和张数一起看。

<!-- bench:thumbnails -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/thumbnails-dark.svg">
  <img alt="图标视图打开 3000 个文件到缩略图做完、程序忙完的时间，AMD 核显" src="benchmark/thumbnails-light.svg">
</picture>

| | 用时 | CPU | 做了几张 |
|---|---:|---:|---:|
| Nemo | 1.91 s | 3,050 ms | 35 |
| **Bennu** | 2.27 s | 5,517 ms | 31 |
| Thunar | 16.70 s | 26,672 ms | 72 |
| Dolphin | 18.23 s | 65,469 ms | 248 |
| Nautilus | 34.28 s | 67,224 ms | 354 |
<!-- /bench:thumbnails -->

## 放着不动

早先那次。图标视图打开 300 个混合文件，静置 60 秒。

<!-- bench:idle -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/idle-dark.svg">
  <img alt="静置 60 秒用的 CPU，AMD 核显" src="benchmark/idle-light.svg">
</picture>

| | 60 秒 CPU | 唤醒 | 线程 | 进程 |
|---|---:|---:|---:|---:|
| **Bennu** | 4 ms | 0.00/s | 40 | 8 |
| Nemo | 10 ms | 0.85/s | 39 | 14 |
| Dolphin | 10 ms | 0.05/s | 19 | 10 |
| Nautilus | 18 ms | 0.92/s | 67 | 22 |
| Thunar | 19 ms | 1.80/s | 62 | 18 |
<!-- /bench:idle -->

## 进出文件夹

列表视图里用键盘进一个 1000 个文件的子文件夹、再退回来，系统里关了动画，从按键算到画面不再变。

<!-- bench:switch -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/switch-dark.svg">
  <img alt="从按键到 1000 个文件的子文件夹画完的时间，系统里关了动画，AMD 核显" src="benchmark/switch-light.svg">
</picture>

| | 进入：关了动画 | 退回：关了动画 |
|---|---:|---:|
| **Bennu** | 22 ms | 22 ms |
| Dolphin | 96 ms | 487 ms |
| Nautilus | 168 ms | 327 ms |
| Thunar | 195 ms | 174 ms |
| Nemo | 472 ms | 421 ms |
<!-- /bench:switch -->

开着动画，早先那次。「有反应」是按键到画面第一次变，「画完」把过渡动画也算在里面。

| | 进入：有反应 | 进入：画完 | 退回：画完 | 进入画完：NVIDIA |
|---|---:|---:|---:|---:|
| Dolphin | 6.5 ms | 91 ms | 474 ms | 98 ms |
| Nautilus | 19.3 ms | 147 ms | 313 ms | 136 ms |
| Thunar | 7.9 ms | 203 ms | 173 ms | 191 ms |
| **Bennu** | 2.7 ms | 220 ms | 395 ms | 227 ms |
| Nemo | 4.8 ms | 469 ms | 420 ms | 465 ms |

## 复制 1 万个小文件

每个 0 到 64 KB，全选、复制，粘贴进开着的空文件夹，到文件数和总大小都对上为止。读写都在内存里，比的是程序自己的开销，不是硬盘。

<!-- bench:copy -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/copy-dark.svg">
  <img alt="复制 1 万个小文件的用时，AMD 核显" src="benchmark/copy-light.svg">
</picture>

| | 用时 | CPU |
|---|---:|---:|
| **Bennu** | 0.55 s | 1,324 ms |
| Nemo | 0.91 s | 12,687 ms |
| Nautilus | 1.02 s | 11,555 ms |
| Dolphin | 3.02 s | 4,519 ms |
| Thunar | 47.37 s | 81,190 ms |
<!-- /bench:copy -->

## 按名字搜 10 万个文件

4 层文件夹，正好 100 个文件名里有要搜的词，几家都不用索引，从打完字到搜完为止。

<!-- bench:search -->
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/search-dark.svg">
  <img alt="不用索引按名字搜 10 万个文件的用时，AMD 核显" src="benchmark/search-light.svg">
</picture>

| | 用时 | CPU |
|---|---:|---:|
| **Bennu** | 0.17 s | 169 ms |
| Dolphin | 0.23 s | 748 ms |
| Thunar | 0.47 s | 688 ms |
| Nautilus | 1.12 s | 745 ms |
| Nemo | 1.23 s | 1,359 ms |
<!-- /bench:search -->

## 装下来多大

在只有基本系统的 Arch Linux 上装，连同一起要装的包，算装好以后占的地方。Bennu 是提交 `532f9db7` 的安装包，新的那个提交没有出安装包。

| | 只装它 | 包 | 装全 | 包 |
|---|---:|---:|---:|---:|
| **Bennu** | 220 MB | 52 | 886 MB | 198 |
| Thunar | 477 MB | 101 | 1024 MB | 245 |
| Nemo | 659 MB | 158 | 1011 MB | 247 |
| Nautilus | 1204 MB | 277 | 1354 MB | 298 |
| Dolphin | 1248 MB | 274 | 1317 MB | 291 |

- 「只装它」是包管理器一定会带进来的。
- 「装全」再加上图片、视频、PDF 的缩略图，压缩包，网络共享和手机要用的可选包。Bennu 预览 Office 文件另外要 LibreOffice，没算在内。
- 已经在用 KDE 或 GNOME 的话，大部分包本来就在，要多装的会少很多。

## 怎么量的

- 电脑：Ryzen 9 7940H 笔记本，插电、性能模式。AMD 是核显 Radeon 780M，NVIDIA 是 RTX 4060。系统是 Arch Linux，内核 6.18。
- 每量一次都起一个全新的容器：设置、缓存、后台都是新的。容器里是一个 1920×1080、60 Hz 的 sway 桌面，没有真的屏幕。
- 早先那次给测试单独留了 4 个核，别的程序全部挪开。12 月 31 日这次桌面也在用这几个核，别家四个的数大多慢了 10% 到 30%。
- 几家用一样的文件、一样的键盘和滚动输入，轮流着量，都取中位数。12 月 31 日：启动 5 次，打开 10 万个文件 3 次，进出文件夹各 8 次，复制、搜索各 3 次，滚动、缩略图各 2 遍；早先那次每项 3 到 10 次，内存那张表每个场景 1 次。
- 12 月 31 日 Bennu 头一遍打开 10 万个文件、进文件夹时抖得厉害（272 和 36 毫秒），又多量了 16 次和 32 次，别家没有跟着多量。表里是三遍的中位数。
- 提交 `ef6854c0` 的 Bennu 是在本机按发布的方式编的，不是发出去的安装包。
- 都用默认设置，只改了视图，打开了自带的预览栏。界面是英文；换成中文，Thunar 打开 10 万个文件会再慢一秒多。
- 别家的后台（缩略图、索引、网络位置）是跟着它一起跑起来的才算进去，CPU 用内核的 cgroup 记，中途退出的进程也不会漏。
- 这是一台电脑上的数。硬件不同、文件不同，结果会不一样。
