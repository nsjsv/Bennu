#!/usr/bin/env python3
# 把文件从页缓存里清掉（posix_fadvise DONTNEED），模拟冷启动、冷目录。不用 drop_caches：要 root，还会清掉
# 主机整个页缓存。别的进程正映射着的页清不掉（比如合成器用的库），真桌面上它们也一直在内存里。
# 用法：evict.py 路径…（目录递归；也接受 @清单文件，一行一个路径）
import os
import sys


def paths(arguments):
    for argument in arguments:
        if argument.startswith("@"):
            yield from (line.strip() for line in open(argument[1:]) if line.strip())
        elif os.path.isdir(argument):
            for directory, _, names in os.walk(argument):
                for name in names:
                    yield os.path.join(directory, name)
        else:
            yield argument


for path in paths(sys.argv[1:]):
    try:
        fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW)
    except OSError:
        continue
    os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
    os.close(fd)
