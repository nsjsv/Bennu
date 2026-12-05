#!/usr/bin/env python3
"""从 Material Icon Theme 的 npm 包挑出文件、文件夹图标，生成本目录的 SVG 和
crates/bennu-theme/src/file_icons/generated.rs。

用法：generate.py PACKAGE_DIR

PACKAGE_DIR 是解开的 `material-icon-theme` npm 包（含 icons/ 和 dist/material-icons.json）。
只带下面两张清单里的图标：整套一千多个，大半是网页框架的配置文件，文件管理器里见不到。
清单里每个图标在主题里对应的全部文件名、扩展名、文件夹名都收进表；指向清单外图标的名字
不收，那些文件由 Bennu 自己的类别（TypeFamily）兜底。浅色主题有专门版本的（`_light`）、
文件夹的打开版（`-open`）一起带上。

匹配规则就是主题清单本来的用法：名字不分大小写；完整文件名优先，其次扩展名，扩展名从第一个点
开始试，先命中的（最长的复合扩展名，比如 `.d.ts`）算数。表按字节序排好，程序里二分查找。
重新生成后 diff 只显示真正变了的条目。
"""

from __future__ import annotations

import json
import pathlib
import re
import shutil
import sys

HERE = pathlib.Path(__file__).resolve().parent
GENERATED_RS = HERE.parents[2] / "src" / "file_icons" / "generated.rs"

# 文件图标：通用类型、常见语言、Linux 上常见的配置和打包文件。
FILE_ICONS = """
file document pdf word table powerpoint image svg video audio subtitles zip disc font exe lib dll
hex database log lock key certificate settings tune console
markdown readme license unlicense changelog authors contributing conduct credits citation todo
roadmap installation template label email url http
json yaml toml xml html css sass less
javascript typescript typescript-def react react_ts vue svelte astro
python python-misc rust c h cpp hpp go go-mod java javaclass jar kotlin swift csharp fsharp ruby
gemfile php lua perl r julia haskell ocaml elixir erlang clojure scala dart zig nim vlang odin
crystal d gleam groovy lisp racket scheme fortran cobol pascal ada assembly cuda shader vala tcl
powershell vim nix graphql proto webassembly objective-c objective-cpp coffee elm
tex latex latex-class latex-package bibliography asciidoc typst jupyter i18n diff git mermaid
drawio epub
docker makefile cmake meson gradle maven npm nodejs yarn pnpm bun deno editorconfig prettier
eslint tsconfig vite webpack babel just taskfile bazel xmake systemd nginx hosts snapcraft
vagrant terraform kubernetes helm pre-commit renovate dependabot codeowners gitlab uv poetry ruff
blender adobe-photoshop adobe-illustrator figma sketch android godot godot-assets unity arduino
verilog vscode sublime tauri 3d virtual pytorch onnx safetensors claude agent
""".split()

# 文件夹图标（不带 `folder-` 前缀；打开版自动带上）。
FOLDER_ICONS = """
home desktop download docs images audio video template public trash temp config scripts src dist
lib include test tools target git github gitlab gh-workflows docker node packages resource font
i18n log backup archive database server client api ui components theme plugin utils helper
examples benchmark coverage ci vscode intellij linux windows macos android ios mobile project
repository content core app mail messages upload import export other custom global sandbox dump
generator debug error update mock link command console batch container vm kubernetes helm
terraform nginx redis godot unity blender pytorch jupyter obsidian zed sublime claude cursor
rust python go java javascript typescript css sass json markdown pdf svg php lua kotlin swift dart
scala r shader proto graphql keys secure private shared environment admin license development
bibliography snippet syntax views layout routes assembly class functions job tasks queue
""".split()

# 主题按网页开发的习惯挑的，Linux 上更常见的是另一种意思：
FILE_EXTENSION_OVERRIDES = {
    "pl": "perl",  # 主题当 Prolog
    "sig": "key",  # 主题当 Standard ML 签名；Linux 上是 GPG 签名
    "o": None,  # 主题当 3D 模型；Linux 上是目标文件，交给类别兜底
    "mobi": "epub",
    "azw3": "epub",
    "appimage": "exe",
    "desktop": "exe",  # 启动器
    # systemd 单元
    "service": "systemd",
    "socket": "systemd",
    "timer": "systemd",
    "mount": "systemd",
    "automount": "systemd",
    "swap": "systemd",
    "target": "systemd",
    "path": "systemd",
    "slice": "systemd",
    "scope": "systemd",
    "nspawn": "systemd",
    "network": "systemd",
    "netdev": "systemd",
    "link": "systemd",
}
FILE_NAME_OVERRIDES = {
    **{
        name: "console"
        for name in (
            ".bashrc .bash_profile .bash_logout .bash_aliases .profile .zshrc .zprofile .zshenv "
            ".zlogin .zlogout .xinitrc .xprofile .xsession .inputrc pkgbuild apkbuild"
        ).split()
    },
    ".vimrc": "vim",
    ".gvimrc": "vim",
}
FOLDER_NAME_OVERRIDES = {
    ".ssh": "keys",
    ".gnupg": "keys",
    "wallpapers": "images",
}


def light_of(icons: set[str], name: str) -> str | None:
    light = f"{name}_light"
    return light if light in icons else None


def const_name(icon: str) -> str:
    name = re.sub(r"[^0-9A-Za-z]+", "_", icon).upper()
    return f"ICON_{name}" if name[0].isdigit() else name


def lowered(mapping: dict[str, str], keep) -> dict[str, str]:
    """名字转小写；原本就是小写的写法优先（主题里少数名字大小写各有一份）。"""
    out: dict[str, str] = {}
    for key in sorted(mapping, key=lambda k: (k != k.lower(), k)):
        icon = mapping[key]
        lower = key.lower()
        if "/" in lower or not lower.isascii() or lower in out or not keep(icon):
            continue
        out[lower] = icon
    return out


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__.splitlines()[2], file=sys.stderr)
        return 2
    package = pathlib.Path(sys.argv[1])
    manifest = json.loads((package / "dist" / "material-icons.json").read_text())
    version = json.loads((package / "package.json").read_text())["version"]
    available = set(manifest["iconDefinitions"])

    file_icons = list(FILE_ICONS)
    folder_icons = ["folder"] + [f"folder-{name}" for name in FOLDER_ICONS]
    for icon in file_icons + folder_icons + [f"{f}-open" for f in folder_icons]:
        if icon not in available:
            raise SystemExit(f"主题里没有图标 {icon}")
    if len(set(file_icons)) != len(file_icons) or len(set(folder_icons)) != len(folder_icons):
        raise SystemExit("清单里有重复")

    # 图标表：先放基础图标（常量指向它们），再放浅色版、打开版。
    entries: list[str] = []
    index: dict[str, int] = {}

    def add(icon: str) -> int:
        if icon not in index:
            index[icon] = len(entries)
            entries.append(icon)
        return index[icon]

    for icon in file_icons + folder_icons:
        add(icon)
    base_count = len(entries)
    open_of: dict[str, str] = {}
    for folder in folder_icons:
        open_of[folder] = f"{folder}-open"
        add(open_of[folder])
    for icon in list(entries):
        light = light_of(available, icon)
        if light:
            add(light)

    for svg in HERE.glob("*.svg"):
        svg.unlink()
    for icon in entries:
        # 少数图标是别的图标改色得来的，文件叫 `<名字>.clone.svg`。
        source = package / "icons" / pathlib.PurePosixPath(
            manifest["iconDefinitions"][icon]["iconPath"]
        ).name
        data = source.read_text()
        if "<svg" not in data or "viewBox" not in data:
            raise SystemExit(f"{icon}.svg 不像 SVG")
        if re.search(r"<(script|foreignObject|image)\b|href=\"(?!#)", data):
            raise SystemExit(f"{icon}.svg 引用了外部内容")
        (HERE / f"{icon}.svg").write_text(data.strip() + "\n")

    keep_file = set(file_icons).__contains__
    keep_folder = set(folder_icons).__contains__
    file_names = lowered(manifest["fileNames"], keep_file)
    extensions = lowered(manifest["fileExtensions"], keep_file)
    folder_names = lowered(manifest["folderNames"], keep_folder)
    for table, overrides, prefix in (
        (extensions, FILE_EXTENSION_OVERRIDES, ""),
        (file_names, FILE_NAME_OVERRIDES, ""),
        (folder_names, FOLDER_NAME_OVERRIDES, "folder-"),
    ):
        for key, icon in overrides.items():
            if icon is None:
                table.pop(key, None)
                continue
            icon = prefix + icon
            if icon not in index or index[icon] >= base_count:
                raise SystemExit(f"改写指向清单外的图标 {icon}")
            table[key] = icon

    lines = [
        "// @generated by crates/bennu-theme/assets/icons/material/generate.py",
        f"// Material Icon Theme {version}（MIT），不要手改，改清单后重新生成。",
        "",
        "use super::{FileIcon, IconData, NO_ICON};",
        "",
        f"pub(super) const ICON_COUNT: usize = {len(entries)};",
        "",
        "pub(super) static ICONS: [IconData; ICON_COUNT] = [",
    ]
    for icon in entries:
        light = light_of(available, icon) if index[icon] < base_count or icon.endswith("-open") else None
        lines.append(
            "    IconData {\n"
            f'        name: "{icon}",\n'
            f'        svg: include_bytes!("../../assets/icons/material/{icon}.svg"),\n'
            f"        light: {index[light] if light else 'NO_ICON'},\n"
            f"        open: {index[open_of[icon]] if icon in open_of else 'NO_ICON'},\n"
            "    },"
        )
    lines += ["];", "", "#[allow(dead_code)]", "impl FileIcon {"]
    for icon in entries[:base_count]:
        lines.append(f"    pub const {const_name(icon)}: Self = Self({index[icon]});")
    lines.append("}")
    for name, table in (
        ("FILE_NAMES", file_names),
        ("FILE_EXTENSIONS", extensions),
        ("FOLDER_NAMES", folder_names),
    ):
        keys = sorted(table, key=lambda k: k.encode())
        lines += ["", f"pub(super) static {name}: [(&str, FileIcon); {len(keys)}] = ["]
        for key in keys:
            lines.append(f"    ({json.dumps(key)}, FileIcon({index[table[key]]})),")
        lines.append("];")
    GENERATED_RS.write_text("\n".join(lines) + "\n")

    license_text = (package / "LICENSE").read_text()
    (HERE / "LICENSE.md").write_text(
        "Material Icon Theme\n===================\n\n"
        "Source: https://github.com/material-extensions/vscode-material-icon-theme\n"
        f"Version: {version}\n\n"
        "The SVG files in this directory are copied unmodified from Material Icon Theme.\n\n"
        + license_text
    )
    print(
        f"{len(entries)} 个 SVG（基础 {base_count}），文件名 {len(file_names)}，"
        f"扩展名 {len(extensions)}，文件夹名 {len(folder_names)}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
