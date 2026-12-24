# 算一个程序的占用。
# CPU 读 cgroup（session.sh 建的两组）：program = 被测程序起的全部进程（launch.py 把它放进去，子孙都继承），
# services = 两条 D-Bus 总线和它们拉起的全部服务、场景替程序起的常驻服务。不按进程把 /proc 里的时间加起来：
# 中途退出的进程的时间只记到回收它的父进程头上，父进程忽略 SIGCHLD 时（自动回收）哪里都不记，前后一减
# 会少算，甚至减出负数；cgroup 退出的、自动回收的都在。
# 内存、线程、唤醒按进程算：被测程序 = program 组里的进程；后台 = 名字匹配 EXTRA 正则的进程（gvfsd、
# kioworker、tumblerd，Bennu 的 bennu-searchd）和它们各自的子进程。门户、总线这些真桌面上本来就开着、
# 各程序共用的不算进内存。
import ctypes
import os
import re
import time

CGROUP = "/sys/fs/cgroup"
_LIBC = ctypes.CDLL(None, use_errno=True)
_SYS_KCMP, _KCMP_VM = 312, 1  # x86_64
# 「忙完」：一段时间里两组一共用的 CPU 不超过这么多（1.5 秒里约 2%）。
QUIET_MS = 30


def table():
    """pid -> (名字, 父 pid)"""
    rows = {}
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        try:
            stat = open(f"/proc/{entry}/stat").read()
        except OSError:
            continue
        name = stat[stat.index("(") + 1:stat.rindex(")")]
        fields = stat[stat.rindex(")") + 2:].split()
        rows[int(entry)] = (name, int(fields[1]))
    return rows


def descendants(roots, rows):
    members, frontier = set(roots), list(roots)
    while frontier:
        parent = frontier.pop()
        for pid, (_, ppid) in rows.items():
            if ppid == parent and pid not in members:
                members.add(pid)
                frontier.append(pid)
    return members


def program_pids():
    return {int(line) for line in open(f"{CGROUP}/program/cgroup.procs")}


def owned(extra, rows):
    """(被测程序的进程, 算给它的后台进程及其子进程)"""
    own = program_pids() & rows.keys()
    pattern = re.compile(extra)
    helpers = [pid for pid, (name, _) in rows.items() if pid not in own and pattern.search(name)]
    return own, descendants(helpers, rows) - own


def cpu_ms(group):
    """这一组到现在一共用掉的 CPU 毫秒。"""
    for line in open(f"{CGROUP}/{group}/cpu.stat"):
        if line.startswith("usage_usec "):
            return int(line.split()[1]) / 1000
    raise RuntimeError(f"no usage_usec in {group}/cpu.stat")


def total_cpu_ms():
    return cpu_ms("program") + cpu_ms("services")


def kill_program_leftovers():
    """程序退出后 program 组里剩下的进程（它没等的沙盒、过继走的孤儿）全部结束，等组空了再返回：
    下一次启动从空组开始，剩下的不算进它的进程和内存。"""
    with open(f"{CGROUP}/program/cgroup.kill", "w") as kill:
        kill.write("1")
    while "populated 1" in open(f"{CGROUP}/program/cgroup.events").read():
        time.sleep(0.01)


def distinct_address_spaces(pids):
    """pids 里每个地址空间只留一个进程（pid 最小的）。vfork、posix_spawn 起的子进程在换成新程序之前和父进程共用
    地址空间，读它的 smaps_rollup 读到的是父进程的内存，按进程相加就把父进程整个算了两遍：2026-12-09 COSMIC Files
    的一个样本把 8 GB 算成 16 GB，各家起缩略图、解码进程时也都有一两个样本翻倍。比不了的（进程已经退出、
    没有权限）当作不同的地址空间。"""
    kept = []
    for pid in sorted(pids):
        if not any(_LIBC.syscall(_SYS_KCMP, pid, other, _KCMP_VM, 0, 0) == 0 for other in kept):
            kept.append(pid)
    return kept


def memory_kb(pid):
    values = {"Rss": 0, "Pss": 0, "Anonymous": 0}
    try:
        for line in open(f"/proc/{pid}/smaps_rollup"):
            key = line.split(":")[0]
            if key in values:
                values[key] = int(line.split()[1])
    except OSError:
        pass
    return values


def wakeups(pids):
    """(pid, 线程) -> 主动让出 CPU 的次数：每次睡下再被叫醒算一次。按线程记，算增量时中途退出的线程不会变成负数。"""
    counts = {}
    for pid in pids:
        try:
            for thread in os.listdir(f"/proc/{pid}/task"):
                for line in open(f"/proc/{pid}/task/{thread}/status"):
                    if line.startswith("voluntary_ctxt_switches:"):
                        counts[(pid, thread)] = int(line.split()[1])
        except OSError:
            pass
    return counts


def wakeups_between(before, after):
    return sum(count - before.get(key, 0) for key, count in after.items())


def threads(pids):
    count = 0
    for pid in pids:
        try:
            count += len(os.listdir(f"/proc/{pid}/task"))
        except OSError:
            pass
    return count
