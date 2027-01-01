#!/usr/bin/env bash
# 主机这一侧：建镜像、按显卡条件起容器、在容器里的 sway 会话中跑命令。
#   bench/run.sh build
#   bench/run.sh corpus                           （生成测试文件，只有这一步能写测试文件目录）
#   bench/run.sh amd|nvidia|software COMMAND...   （COMMAND 在容器里执行，脚本目录挂在 /bench/src）
# 一次测量：bench/run.sh amd bash /bench/src/measure.sh 场景 程序 第几次 [场景参数…]
# 主目录、/tmp 都是 tmpfs：设置、缓存、复制目标都不写主机硬盘。
# BENCH_MODE=3840x2160 BENCH_SCALE=2 换屏幕大小和缩放（默认 1920x1080、1）。点的位置按 1920×1080 的逻辑大小写死，
# 两个要一起换：内容大小不变，只是像素变多。BENCH_HZ 换刷新率（默认 60）：headless 输出按整毫秒计时，只有 60、120、
# 165、200、240 跑出来和写的差不多，144 实际是 167。
# 测试文件放在 BENCH_CORPUS（默认 ~/.cache/bennu-bench/corpus），结果写到 BENCH_RESULTS。
set -euo pipefail
src=$(cd "$(dirname "$0")" && pwd)
image=${BENCH_IMAGE:-bennu-bench}
corpus=${BENCH_CORPUS:-$HOME/.cache/bennu-bench/corpus}
results=${BENCH_RESULTS:-$HOME/.cache/bennu-bench/results}

# 按 PCI 厂商找渲染节点：只读 sysfs 里缓存的厂商号，不碰设备本身，不会唤醒断电的独显。
render_node() {
    local vendor=$1 node
    for node in /sys/class/drm/renderD*; do
        [ "$(cat "$node/device/vendor")" = "$vendor" ] && { echo "/dev/dri/${node##*/}"; return; }
    done
    echo "no render node from vendor $vendor" >&2
    exit 1
}

# 没给的卡在 sysfs 里的 drm 目录，每块一行；/sys/class/drm 下它的各项都链到这里。不盖住的话，容器里还看得到它接着的
# 屏幕：照「画桌面的是哪块卡」挑显卡的程序会挑中它，打不开，退回 CPU 画。盖住以后看起来就是只有一块卡的电脑。
other_cards() {
    local node
    for node in /sys/class/drm/renderD*; do
        [ "$(cat "$node/device/vendor")" = "$1" ] || dirname "$(readlink -f "$node")"
    done
}

build() {
    local context
    context=$(mktemp -d)
    trap 'rm -rf "$context"' RETURN
    cp "$src/Containerfile" "$context/"
    # 容器里的 NVIDIA 用户态库必须和主机内核模块同版本。
    local driver
    driver=$(pacman -Q nvidia-utils | awk '{print $2}')
    cp "/var/cache/pacman/pkg/nvidia-utils-$driver-x86_64.pkg.tar.zst" "$context/"
    local target
    for target in base nvidia; do
        docker build ${BENCH_MIRRORS:+--build-arg MIRRORS="$BENCH_MIRRORS"} --target "$target" -t "$image:$target" \
            -f "$context/Containerfile" "$context"
    done
}

run_in() {
    local gpu=$1; shift
    # 测试文件只读：被测程序哪一步按错了键（比如没跳到目标目录就粘贴）也改不了它们。只有生成它们时可写。
    local corpus_mode=${corpus_mode:-ro}
    local run_args=() tag=base node hidden
    case $gpu in
        amd)
            run_args=(--device "$(render_node 0x1002)")
            for hidden in $(other_cards 0x1002); do run_args+=(--mount "type=tmpfs,destination=$hidden"); done
            ;;
        nvidia)
            tag=nvidia
            run_args=(--device "$(render_node 0x10de)")
            for node in /dev/nvidia0 /dev/nvidiactl /dev/nvidia-modeset /dev/nvidia-uvm; do run_args+=(--device "$node"); done
            for hidden in $(other_cards 0x10de); do run_args+=(--mount "type=tmpfs,destination=$hidden"); done
            ;;
        software) ;;
        *) echo "unknown gpu condition: $gpu" >&2; exit 2 ;;
    esac
    # BENCH_BENNU_BUILD 指向本地构建目录（cargo 的 target/<profile>），用它的主程序和三个帮手换掉镜像里的
    # 发布包：开发时验证修复，或者测还没发版的提交。报告里的数用 `cargo build --release`（和发布包同一套
    # 编译设置），报告里写明是哪个提交。
    if [ -n "${BENCH_BENNU_BUILD:-}" ]; then
        run_args+=(-v "$BENCH_BENNU_BUILD/app-ui:/usr/bin/bennu:ro")
        local helper
        for helper in bennu-searchd bennu-decoder bennu-confine; do
            run_args+=(-v "$BENCH_BENNU_BUILD/$helper:/usr/lib/bennu/$helper:ro")
        done
    fi
    mkdir -p "$corpus" "$results"
    # 4 个不同的物理核，不给它们的 SMT 兄弟；bwrap（bennu-confine、glycin）要建用户命名空间、挂 proc，
    # docker 默认的 seccomp 和 /proc 遮挡都不让。sway 的可执行文件带 cap_sys_nice（真桌面上它靠这个提高
    # 自己的调度优先级），容器的权限集里没有它就根本起不来。SYS_ADMIN 只用来把容器自己的 cgroup 重新挂成
    # 可写、给被测程序和它的后台各建一组记 CPU（见 lib/proctree.py）。容器放在单独的 bench.slice 里：
    # 把 system.slice、user.slice 限制在别的核上，桌面和别的容器就不会挤到测试用的核上（见 README）。
    # 被 timeout、Ctrl+C 结束时连容器一起停：只结束 docker 客户端的话容器还在跑，占着名字，后面的测量全起不来。
    local name="bennu-bench-$gpu"
    trap 'docker kill "$name" > /dev/null 2>&1' TERM INT
    docker run --rm -i --name "$name" --user root --cgroup-parent=bench.slice \
        --cpuset-cpus="${BENCH_CPUS:-4-7}" --memory=8g --shm-size=1g --cap-add SYS_NICE --cap-add SYS_ADMIN \
        --security-opt seccomp=unconfined --security-opt systempaths=unconfined \
        --tmpfs /tmp:exec,size=4g --tmpfs /run/user/1000:mode=0700,uid=1000,gid=1000 \
        --tmpfs /home/bench:exec,size=2g,uid=1000,gid=1000 \
        -v "$src":/bench/src:ro -v "$corpus":/corpus:"$corpus_mode" -v "$results":/results \
        -e BENCH_GPU="$gpu" -e BENCH_MODE -e BENCH_SCALE -e BENCH_HZ "${run_args[@]}" \
        "$image:$tag" bash /bench/src/session.sh "$@" &
    wait $!
}

case ${1:-} in
    build) build ;;
    corpus) corpus_mode=rw run_in software bash /bench/src/corpus.sh ;;
    amd | nvidia | software) run_in "$@" ;;
    *) sed -n '2,5p' "$0" >&2; exit 2 ;;
esac
