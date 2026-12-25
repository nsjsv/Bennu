#!/usr/bin/env python3
"""造一个全是超长乱码名字的文件夹，拿来滚、展开、切视图看流畅不流畅。

用法：garbled-names.py 目录 [--files 15000] [--folders 3000] [--inside 12] [--seed 1]

目录必须还不存在。名字是各种文字、组合附加符、表情、从右往左写的、看不见的字符、控制字符、不成 UTF-8 的字节混着来，
大多顶到文件系统的上限（255 字节）；同一个种子每次造的一样。文件都是空的，放在 /tmp（内存里）就不写盘。
"""

import argparse
import os
import random
import sys

NAME_MAX = 255

# 每种一串或一段码位，抽到哪种就连着用几个字：真的乱码也是一段一段的。
RANGES = {
    "汉字": (0x4E00, 0x9FFF),
    "生僻汉字": (0x20000, 0x2A6DF),
    "假名": (0x3041, 0x30FF),
    "谚文": (0xAC00, 0xD7A3),
    "谚文字母": (0x1100, 0x11FF),
    "拉丁扩展": (0x00C0, 0x024F),
    "希腊": (0x0391, 0x03C9),
    "西里尔": (0x0400, 0x04FF),
    "亚美尼亚": (0x0531, 0x0556),
    "希伯来": (0x05D0, 0x05EA),
    "阿拉伯": (0x0620, 0x064A),
    "天城文": (0x0905, 0x0939),
    "孟加拉": (0x0985, 0x09B9),
    "泰米尔": (0x0B85, 0x0BB9),
    "泰文": (0x0E01, 0x0E3A),
    "藏文": (0x0F40, 0x0FBC),
    "缅甸": (0x1000, 0x104F),
    "埃塞俄比亚": (0x1200, 0x135A),
    "蒙古": (0x1820, 0x1877),
    "箭头": (0x2190, 0x21FF),
    "数学": (0x2200, 0x22FF),
    "制表": (0x2500, 0x257F),
    "盲文": (0x2800, 0x28FF),
    "数学花体": (0x1D400, 0x1D7FF),
    "私用区": (0xE000, 0xF8FF),
    "半角片假名": (0xFF61, 0xFF9F),
    "表情": (0x1F300, 0x1F64F),
    "楔形文字": (0x12000, 0x12399),
    "没有定义的": (0xE0080, 0xE00FF),
}
PIECES = {
    "字母数字": list("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"),
    "标点": list(" !\"#$%&'()*+,-.:;<=>?@[\\]^_`{|}~、。《》「」【】…—"),
    "拼起来的表情": ["👨‍👩‍👧‍👦", "🏳️‍🌈", "👩🏽‍💻", "🇨🇳", "🧑‍🚀", "❤️‍🔥", "1️⃣"],
    "看不见的": ["\u200b", "\u200d", "\u2060", "\ufeff", "\u00ad", "\u200e", "\u200f", "\u202e", "\u202c", "\u3000"],
    "控制字符": ["\n", "\t", "\r", "\x01", "\x07", "\x1b[31m", "\x7f"],
    "假乱码": ["锟斤拷", "烫烫烫", "屯屯屯", "Ã©", "â€™", "ï»¿", "ä¸­æ–‡", "\ufffd\ufffd"],
}
MARKS = (0x0300, 0x036F)
ENDINGS = ["", "", ".txt", ".log", ".dat", ".bin", ".c", ".json", ".md", ".tar.gz", ".文档", ".超长扩展名"]


def piece(rng):
    """一小段，同一种字。"""
    kind = rng.randrange(len(RANGES) + len(PIECES) + 3)
    length = rng.randint(1, 9)
    if kind < len(RANGES):
        first, last = list(RANGES.values())[kind]
        return "".join(chr(rng.randint(first, last)) for _ in range(length)).encode()
    kind -= len(RANGES)
    if kind < len(PIECES):
        return "".join(rng.choices(list(PIECES.values())[kind], k=length)).encode()
    if kind == len(PIECES):
        # 一个字上叠一摞附加符号。
        marks = "".join(chr(rng.randint(*MARKS)) for _ in range(rng.randint(3, 12)))
        return (rng.choice("aeouxzAEO") + marks).encode()
    if kind == len(PIECES) + 1:
        # 别的编码写的名字：不成 UTF-8。
        return "".join(chr(rng.randint(0x4E00, 0x9000)) for _ in range(length)).encode("gb18030")
    return bytes(rng.choice([*range(0x80, 0x100)]) for _ in range(length))


def name(rng, serial, ending):
    """一个名字：编号保证不重，中间塞到放不下为止；一成短一些。"""
    tail = f"{serial:x}{ending}".encode()
    room = (NAME_MAX if rng.random() < 0.9 else rng.randint(20, 120)) - len(tail)
    body = b""
    while len(body) < room:
        body += piece(rng)
    # 切在字中间也好：切断的字正是乱码里最常见的。
    return body[: max(room, 0)].replace(b"/", b"_").replace(b"\0", b"_") + tail


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    parser.add_argument("target")
    parser.add_argument("--files", type=int, default=15000, help="最外层几个文件")
    parser.add_argument("--folders", type=int, default=3000, help="最外层几个文件夹")
    parser.add_argument("--inside", type=int, default=12, help="每个文件夹里几个文件，另外还有两个小文件夹")
    parser.add_argument("--seed", type=int, default=1)
    options = parser.parse_args()
    rng = random.Random(options.seed)
    target = os.fsencode(options.target)
    os.mkdir(target)

    made = 0

    def fill(parent, files, folders):
        """在 `parent` 里造这么多，返回造的文件夹。"""
        nonlocal made
        for _ in range(files):
            made += 1
            path = os.path.join(parent, name(rng, made, rng.choice(ENDINGS)))
            os.close(os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o644))
        inside = []
        for _ in range(folders):
            made += 1
            path = os.path.join(parent, name(rng, made, ""))
            os.mkdir(path)
            inside.append(path)
        return inside

    for folder in fill(target, options.files, options.folders):
        for deeper in fill(folder, options.inside, 2):
            fill(deeper, 3, 0)
    print(f"造好了：{made} 个，在 {options.target}", file=sys.stderr)


if __name__ == "__main__":
    main()
