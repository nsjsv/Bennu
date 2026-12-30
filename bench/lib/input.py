#!/usr/bin/env python3
# 测试会话里常驻的虚拟鼠标和虚拟键盘（wlr 虚拟指针、虚拟键盘协议），只进容器里的 sway。
# 为什么常驻：headless sway 本来没有任何输入设备；每次按键、滚动都新建再销毁一个设备，座席就像
# 反复插拔鼠标键盘，程序每次都要重建设备、重载键盘布局，GTK4 还会在「拔掉」时处理残留的滚动事件崩掉。
# 真桌面上鼠标键盘一直都在，这里也一样。不用 uinput：uinput 设备是主机内核里的，主机桌面也会收到。
#
# 用法：input.py serve DIR —— 在 DIR 里建 cmd、reply 两个 FIFO，往 cmd 写一行命令，从 reply 读一行结果：
#   move X Y                       指针移到输出上的 (X, Y)（输出 1920×1080）
#   click X Y                      移过去按一下左键
#   scroll 秒数 像素每秒 每秒事件数  按触摸板那样匀速发连续滚动量（负速度往上）
#   key [ctrl+][alt+][shift+]键名   按一下键（键名：a、Down、Return、F11、space……）
#   type 文字                       逐字输入（美式键盘能打出的 ASCII）
# 结果是 "ok 时间"：最后一个事件发给合成器时的墙上时间（秒），和 WAYLAND_DEBUG 日志的时间戳是同一个钟，
# 延迟测量从这里算起。
import os
import subprocess
import sys
import time

PROTOCOL_DIR = "/tmp/wlproto"
HERE = os.path.dirname(os.path.abspath(__file__))
PROTOCOLS = ("/usr/share/wayland/wayland.xml",
             "/usr/share/wlr-protocols/unstable/wlr-virtual-pointer-unstable-v1.xml",
             f"{HERE}/virtual-keyboard-unstable-v1.xml")

if not os.path.isdir(f"{PROTOCOL_DIR}/protocol"):
    # 命令行的 pywayland-scanner 要靠 pkg-config 找 wayland.xml，直接用它的接口。生成的模块之间按协议名
    # 相对导入，wl_seat 所在的 wayland.xml 要生成在同一个目录里。
    from pywayland.scanner import Protocol
    protocols = [Protocol.parse_file(path) for path in PROTOCOLS]
    imports = {interface.name: protocol.name for protocol in protocols for interface in protocol.interface}
    os.makedirs(f"{PROTOCOL_DIR}/protocol")
    open(f"{PROTOCOL_DIR}/protocol/__init__.py", "w").close()
    for protocol in protocols:
        protocol.output(f"{PROTOCOL_DIR}/protocol", imports)
sys.path.insert(0, PROTOCOL_DIR)

from pywayland.client import Display  # noqa: E402
from protocol.virtual_keyboard_unstable_v1 import ZwpVirtualKeyboardManagerV1  # noqa: E402
from protocol.wayland import WlKeyboard, WlPointer, WlSeat  # noqa: E402
from protocol.wlr_virtual_pointer_unstable_v1 import ZwlrVirtualPointerManagerV1  # noqa: E402

OUTPUT_WIDTH, OUTPUT_HEIGHT = 1920, 1080
BUTTON_LEFT = 0x110  # linux/input-event-codes.h 的 BTN_LEFT

# evdev 键码（linux/input-event-codes.h），配美式布局。
KEYCODES = {
    "Escape": 1, "minus": 12, "equal": 13, "BackSpace": 14, "Tab": 15, "bracketleft": 26, "bracketright": 27,
    "Return": 28, "semicolon": 39, "apostrophe": 40, "grave": 41, "backslash": 43, "comma": 51, "period": 52,
    "slash": 53, "space": 57, "Home": 102, "Up": 103, "Page_Up": 104, "Left": 105, "Right": 106, "End": 107,
    "Down": 108, "Page_Down": 109, "Insert": 110, "Delete": 111,
}
KEYCODES.update({str(digit): 2 + (digit - 1) % 10 for digit in range(10)})
KEYCODES.update({letter: code for row, start in (("qwertyuiop", 16), ("asdfghjkl", 30), ("zxcvbnm", 44))
                 for code, letter in enumerate(row, start)})
KEYCODES.update({f"F{n}": 58 + n for n in range(1, 11)})
KEYCODES.update({"F11": 87, "F12": 88})
# 修饰键：(按下的键码, 美式 keymap 里的修饰位)
MODIFIERS = {"shift": (42, 1 << 0), "ctrl": (29, 1 << 2), "alt": (56, 1 << 3), "super": (125, 1 << 6)}
SHIFTED = dict(zip('~!@#$%^&*()_+{}|:"<>?', "`1234567890-=[]\\;',./"))
CHARACTER_KEYS = {"-": "minus", "=": "equal", "[": "bracketleft", "]": "bracketright", ";": "semicolon",
                  "'": "apostrophe", "`": "grave", "\\": "backslash", ",": "comma", ".": "period", "/": "slash",
                  " ": "space"}


def now_ms():
    return int(time.monotonic() * 1000) & 0xFFFFFFFF


class Seat:
    def __init__(self):
        self.display = Display()
        self.display.connect()
        found = {}

        def on_global(registry, name, interface, version):
            if interface == "wl_seat" and "seat" not in found:
                found["seat"] = registry.bind(name, WlSeat, 1)
            elif interface == "zwlr_virtual_pointer_manager_v1":
                found["pointers"] = registry.bind(name, ZwlrVirtualPointerManagerV1, 1)
            elif interface == "zwp_virtual_keyboard_manager_v1":
                found["keyboards"] = registry.bind(name, ZwpVirtualKeyboardManagerV1, 1)

        registry = self.display.get_registry()
        registry.dispatcher["global"] = on_global
        self.display.roundtrip()
        self.pointer = found["pointers"].create_virtual_pointer(found["seat"])
        self.keyboard = found["keyboards"].create_virtual_keyboard(found["seat"])
        keymap = subprocess.run(["xkbcli", "compile-keymap", "--layout", "us"], check=True,
                                capture_output=True).stdout + b"\0"
        fd = os.memfd_create("keymap")
        os.write(fd, keymap)
        self.keyboard.keymap(WlKeyboard.keymap_format.xkb_v1.value, fd, len(keymap))
        os.close(fd)
        self.display.roundtrip()

    def sent(self):
        self.display.flush()
        return time.time()

    def move(self, x, y):
        self.pointer.motion_absolute(now_ms(), int(x), int(y), OUTPUT_WIDTH, OUTPUT_HEIGHT)
        self.pointer.frame()
        return self.sent()

    def click(self, x, y):
        self.move(x, y)
        self.pointer.button(now_ms(), BUTTON_LEFT, 1)
        self.pointer.frame()
        sent = self.sent()
        time.sleep(0.02)
        self.pointer.button(now_ms(), BUTTON_LEFT, 0)
        self.pointer.frame()
        self.sent()
        return sent

    def scroll(self, seconds, speed, rate):
        axis = WlPointer.axis.vertical_scroll.value
        finger = WlPointer.axis_source.finger.value
        step = speed / rate
        start = time.monotonic()
        count = 0
        while time.monotonic() - start < seconds:
            self.pointer.axis_source(finger)
            self.pointer.axis(now_ms(), axis, step)
            self.pointer.frame()
            self.display.flush()
            count += 1
            # 按绝对时间排下一个事件，不累积 sleep 的误差。
            delay = start + count / rate - time.monotonic()
            if delay > 0:
                time.sleep(delay)
        self.pointer.axis_source(finger)
        self.pointer.axis_stop(now_ms(), axis)
        self.pointer.frame()
        return self.sent()

    def press(self, modifiers, name):
        mask = 0
        for modifier in modifiers:
            code, bit = MODIFIERS[modifier]
            mask |= bit
            self.keyboard.key(now_ms(), code, 1)
        if mask:
            self.keyboard.modifiers(mask, 0, 0, 0)
        self.keyboard.key(now_ms(), KEYCODES[name], 1)
        sent = self.sent()
        time.sleep(0.005)
        self.keyboard.key(now_ms(), KEYCODES[name], 0)
        for modifier in modifiers:
            self.keyboard.key(now_ms(), MODIFIERS[modifier][0], 0)
        if mask:
            self.keyboard.modifiers(0, 0, 0, 0)
        self.sent()
        return sent

    def key(self, chord):
        *modifiers, name = chord.split("+")
        return self.press(modifiers, name)

    def type(self, text):
        sent = time.time()
        for character in text:
            if character.isupper():
                modifiers, base = ["shift"], character.lower()
            elif character in SHIFTED:
                modifiers, base = ["shift"], SHIFTED[character]
            else:
                modifiers, base = [], character
            sent = self.press(modifiers, CHARACTER_KEYS.get(base, base))
            time.sleep(0.01)
        return sent


def serve(directory):
    seat = Seat()
    commands, replies = f"{directory}/cmd", f"{directory}/reply"
    for fifo in (commands, replies):
        if not os.path.exists(fifo):
            os.mkfifo(fifo)
    # 两个管道都一直开着（读写打开，不等对面）。每条命令开一次关一次的话，脚本紧接着发的下一条会撞上正在关的
    # 那一刻：命令写进去就丢了，或者读到的是「关了」而不是自己的回复。
    source, sink = open(os.open(commands, os.O_RDWR)), open(os.open(replies, os.O_RDWR), "w")
    actions = {
        "move": lambda x, y: seat.move(x, y),
        "click": lambda x, y: seat.click(x, y),
        "scroll": lambda seconds, speed, rate: seat.scroll(float(seconds), float(speed), float(rate)),
        "key": lambda chord: seat.key(chord),
    }
    for line in source:
        verb, _, rest = line.rstrip("\n").partition(" ")
        try:
            sent = seat.type(rest) if verb == "type" else actions[verb](*rest.split())
            reply = f"ok {sent:.6f}"
        except Exception as error:  # 命令写错时回报给调用的脚本，常驻程序不退出
            reply = f"error {error!r}"
        seat.display.roundtrip()
        sink.write(reply + "\n")
        sink.flush()


if __name__ == "__main__" and sys.argv[1:2] == ["serve"]:
    serve(sys.argv[2])
