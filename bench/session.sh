#!/usr/bin/env bash
# 容器里：起 D-Bus 会话和 headless sway，在这个会话里执行参数给的命令，完了关掉 sway。
# 合成器按 BENCH_GPU 选渲染方式：显卡条件用容器里唯一那个渲染节点，软件条件用 pixman。
set -euo pipefail
# 容器以 root 进来只为两件事，然后换成普通用户（测试本身不以 root 跑，Dolphin 也拒绝以 root 运行）：
# - 建记 CPU 的两组 cgroup（为什么见 lib/proctree.py），交给普通用户往里放进程；
# - 起系统总线（真桌面上一直在；没有它 GTK 的门户后台起不来，GTK 程序启动时干等）。
cgroup=/sys/fs/cgroup
if [ "$(id -u)" = 0 ]; then
    mount -o remount,rw "$cgroup"
    mkdir "$cgroup/program" "$cgroup/services"
    chown bench "$cgroup/cgroup.procs" "$cgroup"/{program,services}/cgroup.{procs,kill}
    mkdir -p /run/dbus
    (echo "$BASHPID" > "$cgroup/services/cgroup.procs" && exec dbus-daemon --system --fork)
    exec runuser -u bench -- "$0" "$@"
fi
# 会话总线拉起的服务继承总线启动时的环境，XDG_RUNTIME_DIR 要在它之前设好，不然它们找不到 Wayland 连接。
export XDG_RUNTIME_DIR=/run/user/1000 XDG_SESSION_TYPE=wayland
if [ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]; then
    # 会话总线和它拉起的服务都在 services 组；总线起好、回到这个脚本后自己再回根组。
    echo $$ > "$cgroup/services/cgroup.procs"
    exec dbus-run-session -- "$0" "$@"
fi
echo $$ > "$cgroup/cgroup.procs"
export WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=1
{
    echo "set \$mode ${BENCH_MODE:-1920x1080}@${BENCH_HZ:-60}Hz"
    echo "set \$scale ${BENCH_SCALE:-1}"
    cat /bench/src/sway.conf
} > /tmp/sway.conf
sway_args=(-c /tmp/sway.conf)
case $BENCH_GPU in
    amd) export WLR_RENDERER=gles2 ;;
    nvidia) export WLR_RENDERER=gles2; sway_args+=(--unsupported-gpu) ;;
    software) export WLR_RENDERER=pixman ;;
esac
nodes=(/dev/dri/renderD*)
# 给了两块卡的（桌面用核显、程序用独显）由外面说合成器用哪块。
[ -e "${nodes[0]}" ] && export WLR_RENDER_DRM_DEVICE=${WLR_RENDER_DRM_DEVICE:-${nodes[0]}}
sway "${sway_args[@]}" > /tmp/sway.log 2>&1 &
sway_pid=$!
socket=
for _ in $(seq 100); do
    for candidate in "$XDG_RUNTIME_DIR"/sway-ipc.*.sock; do
        [ -S "$candidate" ] && socket=$candidate
    done
    [ -n "$socket" ] && [ -S "$XDG_RUNTIME_DIR/wayland-1" ] && break
    sleep 0.1
done
if [ -z "$socket" ]; then
    cat /tmp/sway.log >&2
    exit 1
fi
export SWAYSOCK=$socket WAYLAND_DISPLAY=wayland-1 XDG_CURRENT_DESKTOP=sway
# D-Bus 拉起的服务（门户、gvfsd、缩略图服务）继承的是总线启动时的环境，那时还没有 sway；
# 真桌面上 sway 的配置也会做这一步，不做的话门户连不上显示、GTK 程序启动时干等它。
dbus-update-activation-environment WAYLAND_DISPLAY SWAYSOCK XDG_CURRENT_DESKTOP XDG_SESSION_TYPE
# 鼠标键盘在程序启动前就在，和真桌面一样（见 lib/input.py 开头）。
mkdir -p /tmp/input
python3 /bench/src/lib/input.py serve /tmp/input > /tmp/input.log 2>&1 &
input_pid=$!
for _ in $(seq 100); do
    [ -p /tmp/input/reply ] && break
    sleep 0.1
done
if [ ! -p /tmp/input/reply ]; then
    cat /tmp/input.log >&2
    exit 1
fi
status=0
"$@" || status=$?
kill "$input_pid" "$sway_pid"
wait "$sway_pid" 2>/dev/null || true
exit "$status"
