#!/usr/bin/env python3
# 把自己放进 program 组再 exec 成被测程序，不多留一个进程。之后它起的进程（经 bwrap 两次 fork 的沙盒、
# 父进程退出后过继走的孤儿）都在这个组里，CPU 和进程归属都按组算（见 proctree.py）。
# 用法：launch.py 命令…
import os
import sys

from proctree import CGROUP


def join_program_group():
    with open(f"{CGROUP}/program/cgroup.procs", "w") as procs:
        procs.write(str(os.getpid()))


if __name__ == "__main__":
    join_program_group()
    os.execvp(sys.argv[1], sys.argv[1:])
