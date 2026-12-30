# 容器里各场景脚本共用：结果目录、阶段标记、被测窗口的位置、按键和滚动。
# 每次测量都在一个新起的容器里跑（bench/run.sh），D-Bus 后台、设置、缓存都是新的，不用在两次之间清场。
BENCH_LIB=/bench/src/lib

# 输入都经会话里常驻的 input.py（见那个文件开头为什么常驻）；返回事件发出时的墙上时间（秒）。
input() {
    local reply
    echo "$*" > /tmp/input/cmd
    read -r reply < /tmp/input/reply
    case $reply in
        ok\ *) echo "${reply#ok }" ;;
        *) echo "input $*: $reply" >&2; return 1 ;;
    esac
}
key() { input key "$1" >/dev/null; }

# 结果目录：/results/<条件>/<场景>/<程序>/<第几次>
run_dir() {
    out=/results/$BENCH_GPU/$1/$2/$3
    rm -rf "$out"
    mkdir -p "$out"
}
phase() { echo "$1" > /tmp/bench-phase; }

# 被测窗口在输出上的矩形（x y 宽 高）；容器里的 sway 上只有被测程序的窗口，取第一个。
window_rect() {
    swaymsg -t get_tree | python3 -c "
import json, sys
def walk(n):
    if n.get('pid') and n.get('type') in ('con', 'floating_con'):
        r = n['rect']; print(r['x'], r['y'], r['width'], r['height']); sys.exit()
    for c in n.get('nodes', []) + n.get('floating_nodes', []): walk(c)
walk(json.load(sys.stdin))"
}

# 把指针移到文件列表上：默认窗口正中；双面板、三栏的程序在自己的 apps 文件里改 SCROLL_AT。
SCROLL_AT=${SCROLL_AT:-0.5}
pointer_to_files() {
    local x y w h
    read -r x y w h <<<"$(window_rect)"
    input move "$(awk -v x="$x" -v w="$w" -v at="$SCROLL_AT" 'BEGIN { print int(x + w * at) }')" "$((y + h / 2))" >/dev/null
}

# 滚动按内容算每秒 3000 像素。同样的触摸板输入，各家走的距离差十倍（GTK3 约 9.5 倍、Dolphin 约 10 倍、GTK4 2.5 倍、
# Bennu 一比一）：给一样的输入，快的一两秒就滚到底，后面没东西可画，帧数、CPU 都比不了。各家在自己的 apps 文件里把输入
# 除回去；是滚着时隔 2.5 秒截两张图、读文件编号算出来的，两种视图都在 2950 到 3120 之间。没写的那几家还没量过，它们
# 的滚动、内存数先别用。
CONTENT_SPEED=3000
# 往下滚 $1 秒，再往上滚一半时间。
scroll_for() {
    pointer_to_files
    input scroll "$1" "${SCROLL_SPEED:-$CONTENT_SPEED}" "${SCROLL_RATE:-240}" >/dev/null
    input scroll "$(($1 / 2))" "-${SCROLL_SPEED:-$CONTENT_SPEED}" "${SCROLL_RATE:-240}" >/dev/null
}

# 关掉被测程序和它留下的进程（见 proctree.kill_program_leftovers）；它被 SIGTERM 结束的退出码不是测量的结果。
stop_app() {
    kill "$1"
    wait "$1" 2>/dev/null || true
    python3 -c 'import sys; sys.path.insert(0, "/bench/src/lib"); import proctree; proctree.kill_program_leftovers()'
}

keys() {  # keys 次数 间隔秒 键
    local count=$1 interval=$2
    for ((i = 0; i < count; i++)); do key "$3"; sleep "$interval"; done
}

# 每个窗口的程序 pid、app_id 和标题，用来确认预览窗口真的开了、跟着换了文件。
window_titles() {
    swaymsg -t get_tree | python3 -c "
import json, sys
def walk(n):
    if n.get('pid') and n.get('type') in ('con', 'floating_con'):
        print(n['pid'], n.get('app_id'), n.get('name'))
    for c in n.get('nodes', []) + n.get('floating_nodes', []): walk(c)
walk(json.load(sys.stdin))"
}

# GSettings 走程序自己 XDG_CONFIG_HOME 里的 keyfile：每次测量的设置都从干净的文件开始，也不多起一个 dconf 后台。
gsettings_keyfile() {
    mkdir -p "$XDG_CONFIG_HOME/glib-2.0/settings"
    printf '%s\n' "$@" > "$XDG_CONFIG_HOME/glib-2.0/settings/keyfile"
    export GSETTINGS_BACKEND=keyfile
}

# 照各个桌面自己的「关掉动画」设：GNOME 的开关（门户也从它报「减少动画」）、GTK 的 settings.ini、KDE 的动画时长。
# 在 app_configure 之后调（keyfile 是接着写的）；门户热身时已经起来了，关掉让它按新设置重新拉起。
turn_off_animations() {
    mkdir -p "$XDG_CONFIG_HOME"/{glib-2.0/settings,gtk-3.0,gtk-4.0}
    printf '%s\n' '[org/gnome/desktop/interface]' 'enable-animations=false' >> "$XDG_CONFIG_HOME/glib-2.0/settings/keyfile"
    printf '[Settings]\ngtk-enable-animations=0\n' | tee "$XDG_CONFIG_HOME/gtk-3.0/settings.ini" > "$XDG_CONFIG_HOME/gtk-4.0/settings.ini"
    printf '[KDE]\nAnimationDurationFactor=0\n' >> "$XDG_CONFIG_HOME/kdeglobals"
    export GSETTINGS_BACKEND=keyfile
    dbus-update-activation-environment GSETTINGS_BACKEND
    # 标准的「减少动画」由 still_portal.py 报（为什么见那个文件）。
    mkdir -p "$XDG_DATA_HOME/xdg-desktop-portal/portals" "$XDG_CONFIG_HOME/xdg-desktop-portal"
    printf '[portal]\nDBusName=org.freedesktop.impl.portal.desktop.still\nInterfaces=org.freedesktop.impl.portal.Settings;\n' \
        > "$XDG_DATA_HOME/xdg-desktop-portal/portals/still.portal"
    printf '[preferred]\ndefault=gtk\norg.freedesktop.impl.portal.Settings=still;gtk\n' \
        > "$XDG_CONFIG_HOME/xdg-desktop-portal/portals.conf"
    (echo "$BASHPID" > /sys/fs/cgroup/services/cgroup.procs && exec python3 "$BENCH_LIB/still_portal.py") &
    pkill xdg-desktop-por
}

# 设置、缓存都在容器里的 tmpfs 主目录下（bench/run.sh 挂的），每次测量都是全新的。
export XDG_CONFIG_HOME=$HOME/.config XDG_DATA_HOME=$HOME/.local/share XDG_CACHE_HOME=$HOME/.cache XDG_STATE_HOME=$HOME/.local/state
mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME" "$XDG_STATE_HOME"

# 算进被测程序内存、线程的后台进程：D-Bus 拉起的（每轮重新拉起）和常驻服务（一直开着）。
extra_pattern() { echo "${helpers}${services:+|$services}"; }

# 空跑一次热身：建好各自的设置和着色器缓存，正式测的不是装好后第一次启动；顺手记下程序用到的文件，
# 冷启动前把它们从页缓存里清掉。热身完按场景要的视图改设置、关掉 D-Bus 后台、清空缩略图缓存。
prepare_app() {
    # 替程序起的常驻服务和 D-Bus 拉起的后台一样算在 services 组（见 lib/proctree.py）。
    if declare -F app_start_services >/dev/null; then
        (echo "$BASHPID" > /sys/fs/cgroup/services/cgroup.procs && app_start_services)
    fi
    app_command /corpus/tiny
    python3 "$BENCH_LIB/launch.py" "${cmd[@]}" > "$out/warmup.log" 2>&1 &
    local warm=$!
    sleep 6
    python3 - "$(extra_pattern)" > /tmp/app-files.txt <<'PY'
import sys
sys.path.insert(0, "/bench/src/lib")
import proctree
rows = proctree.table()
own, helpers = proctree.owned(sys.argv[1], rows)
files = set()
for pid in own | helpers:
    try:
        for line in open(f"/proc/{pid}/maps"):
            fields = line.split(maxsplit=5)
            if len(fields) == 6 and fields[5].startswith("/") and not fields[5].startswith(("/dev/", "/memfd:")):
                files.add(fields[5].rstrip("\n").removesuffix(" (deleted)"))
    except OSError:
        pass
print("\n".join(sorted(files)))
PY
    stop_app "$warm"
    if declare -F app_configure >/dev/null; then app_configure; fi
    pkill "$helpers"
    rm -rf "$XDG_CACHE_HOME/thumbnails"
    sleep 1
}

# 程序和它的后台到现在一共用的 CPU 毫秒（两组 cgroup，见 lib/proctree.py）。
cpu_ms() {
    awk '$1 == "usage_usec" { usec += $2 } END { printf "%d\n", usec / 1000 }' \
        /sys/fs/cgroup/program/cpu.stat /sys/fs/cgroup/services/cpu.stat
}

# 各家都一样的键盘操作；不一样的在 apps/<程序>.sh 里重新定义（它在这个文件之后读入）。
# 会触发要计时的那一下的函数打印按键发出的时间。
# 两步之间等程序空下来（像人那样看到反应再按下一下）：程序还忙着时键排在队里，后打的字可能先于
# 刚要打开的输入框处理，落进列表的按名字跳转里。场景脚本起程序后把它的 pid 放进 APP_PID。
wait_idle() { python3 "$BENCH_LIB/settle.py" 0.5 60 > /dev/null; }
app_focus_files() { :; }  # 文件列表一开始没有键盘焦点的程序在这里点一下
app_enter() { input key Return; }
app_back() { input key alt+Left; }
app_copy_all() { key ctrl+a; wait_idle; key ctrl+c; }
# 有的地址栏打开时已经填着当前路径、光标在末尾，先全选再输入。
app_go_to() { key ctrl+l; wait_idle; key ctrl+a; input type "$1" >/dev/null; wait_idle; key Return; }
app_paste() { input key ctrl+v; }
# 打印关键词最后一个字打出去的时间：搜索从这里算起。打完马上回车，中间不等——边打边搜的程序等一下就搜完了。
app_search() {
    local typed
    key ctrl+f
    wait_idle
    typed=$(input type "$1")
    key Return
    echo "$typed"
}
