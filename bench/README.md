# File manager benchmark

Scripts behind [docs/benchmark.md](../docs/benchmark.md). Every file manager runs in the same Arch Linux
container, inside a headless sway session, with the same input and the same test files. Each measurement
starts a fresh container, so settings, caches and D-Bus services never carry over from one run to the next.

## Requirements

- Linux with Docker (rootless is not tested) and a btrfs or XFS home directory for the test files
  (`cp --reflink` keeps them small; other file systems work but use about 15 GB).
- For the `nvidia` condition: the NVIDIA driver on the host and its `nvidia-utils` package in pacman's cache
  (Arch). The container gets the same user-space driver version as the host kernel module.

## Running

```sh
bench/run.sh build                                     # images bennu-bench:base and bennu-bench:nvidia
bench/run.sh corpus                                    # test files, once (mounted read-only afterwards)
bench/matrix.sh amd                                    # or nvidia, software; resumes where it stopped
```

`BENCH_MIRRORS` picks the Arch mirrors for the build (space-separated; the default is the Arch Linux Archive
snapshot named in the `Containerfile`); `BENCH_CORPUS` and `BENCH_RESULTS` move the test files and results
(default `~/.cache/bennu-bench/`); `BENCH_CPUS` changes the CPU set (default `4-7`, four physical cores on
the machine the published numbers come from).

Keep everything else off those cores and their SMT siblings while measuring: a browser tab or a game on the
same cores changed copy times by a factor of two. The containers run in their own `bench.slice`, so the rest
of the system can be moved aside for the duration (here CPUs 4–7 and their siblings 12–15 stay free):

```sh
for slice in system.slice user.slice init.scope; do sudo systemctl set-property --runtime $slice AllowedCPUs=0-3,8-11; done
# afterwards: name every CPU, clearing the property alone leaves the old limit in the kernel
for slice in system.slice user.slice init.scope; do sudo systemctl set-property --runtime $slice AllowedCPUs=0-$(($(nproc --all) - 1)); done
```

## Conditions

| Condition | Devices given to the container | Compositor renders with |
|---|---|---|
| `amd` | the AMD render node | GLES2 on the GPU |
| `nvidia` | the NVIDIA render node and `/dev/nvidia*` | GLES2 on the GPU |
| `software` | none | pixman |

Programs pick their own rendering path on what they are given; no rendering variables are set for them.

The screen is 1920×1080 at 60 Hz. `BENCH_MODE=3840x2160 BENCH_SCALE=2` changes its size and `BENCH_HZ=240` its
refresh rate. Keep the logical size at 1920×1080 (1.333333 for 2560×1440, 2.666667 for 5120×2880, 4 for 7680×4320):
the pointer positions assume it, and then every size shows the same content with more pixels. The headless output
times frames in whole milliseconds, so only 60, 120, 165, 200 and 240 Hz come out close to what was asked; 144 runs
at 167.

## What is measured

See the "Method" section of the report. In short: start-up (`scenarios/startup.sh`), opening 100 000 files,
memory over a browse–scroll–preview session (`memory.sh`), scrolling (`scroll.sh`, which also reads graphics memory and time, `lib/graphics.py`), thumbnails
(`thumbnails.sh`), idle (`idle.sh`), entering and leaving folders (`switch.sh`), copying small files
(`copy.sh`) and searching by name (`search.sh`). `switch-still.sh` is
`switch.sh` with animations turned off in the desktop settings. `apps/<program>.sh` holds what differs between programs:
how to start it, how to switch views, which keys open the preview, location bar and search, and which
background services count towards its memory. CPU time is read from two cgroups instead of adding up
per-process times: one holds everything the program starts, the other the D-Bus buses and every service
they start (`lib/proctree.py`). Per-process times lose processes that exit while being measured.

`garbled-names.py` makes a folder of long names in every script, with control characters and invalid UTF-8,
to scroll by hand: each new row is full of characters no earlier row had.

The same touchpad input scrolls up to ten times as far in one program as in another, so each `apps/<program>.sh`
sets the input that moves its content at 3,000 pixels per second (`SCROLL_SPEED`, see `lib/common.sh`). Caja,
PCManFM-Qt, COSMIC Files, Strata and Flux are not calibrated yet: do not compare their scrolling.

`install-size.sh` asks pacman in a clean container how many packages each program brings along and how big they are.

Input goes through `lib/input.py`, a virtual keyboard and pointer that stay connected for the whole session
(like a real keyboard and mouse) and only reach the compositor inside the container.
