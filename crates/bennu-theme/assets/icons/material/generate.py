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

文件夹图标另外拆成两层记下：文件夹那层的颜色，和去掉它剩下的小图案。文件夹设了颜色、小图标时
按层重画，颜色和小图案各改各的。
"""

from __future__ import annotations

import json
import math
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


FOLDER_LAYER = re.compile(r'<path\b(?=[^>]*\bid="folder")[^>]*/>')
COLOR = re.compile(r'(?:fill|stroke|stop-color)="(#[0-9a-fA-F]{3}(?:[0-9a-fA-F]{3})?)"')
SVG_OPEN = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">'


def star_path(cx: float = 11.5, cy: float = 9.8, outer: float = 4.2) -> str:
    inner = outer * 0.382  # 正五角星内外两圈半径之比
    points = []
    for k in range(10):
        radius = outer if k % 2 == 0 else inner
        angle = math.radians(-90 + 36 * k)
        points.append(f"{cx + radius * math.cos(angle):.3f} {cy + radius * math.sin(angle):.3f}")
    return "M" + "L".join(points) + "Z"


def extra_motives(package: pathlib.Path) -> dict[str, str]:
    """主题里没有、文件夹样式又能选的小图案：星星、书签自己画，标签借主题的标签图标缩小。画法和
    主题的小图案一样：单色实心，放在文件夹右下那块（x 8–15、y 5–14，下载、图片的小图案也在这）。
    颜色只用来说明是单色图案，画的时候按文件夹的颜色重新染。"""
    label = (package / "icons" / "label.svg").read_text()
    label_path = re.search(r'\bd="([^"]+)"', label).group(1)
    return {
        "star": f'{SVG_OPEN}<path fill="#ffecb3" d="{star_path()}"/></svg>',
        "bookmark": f'{SVG_OPEN}<path fill="#c5cae9" d="M9 5h5a1 1 0 0 1 1 1v8.5l-3.5-2-3.5 2V6a1 1 0 0 1 1-1"/></svg>',
        "tag": f'{SVG_OPEN}<path fill="#ffccbc" transform="matrix(.55 0 0 .55 7.4 5.2)" d="{label_path}"/></svg>',
    }


def hex_color(text: str) -> int:
    text = text.lstrip("#")
    if len(text) == 3:
        text = "".join(c * 2 for c in text)
    return int(text, 16)


def split_folder(icon: str, svg: str) -> tuple[int, str | None]:
    """文件夹图标拆成文件夹那层的颜色和剩下的小图案（整个 SVG 去掉文件夹那层，渐变、`<defs>` 都
    留着）。主题的文件夹图标都是 `id="folder"` 一层加 `id="motive"` 一层；只有 folder、folder-open
    是光文件夹，没有小图案。"""
    layer = FOLDER_LAYER.search(svg)
    if layer is None:
        colors = COLOR.findall(svg)
        if len(colors) != 1 or svg.count("<path") != 1:
            raise SystemExit(f"{icon}.svg 不是光文件夹，也找不到文件夹那层")
        return hex_color(colors[0]), None
    colors = COLOR.findall(layer.group(0))
    rest = svg[: layer.start()] + svg[layer.end() :]
    if len(colors) != 1 or 'id="motive"' not in rest:
        raise SystemExit(f"{icon}.svg 拆不成文件夹加小图案")
    return hex_color(colors[0]), rest.strip()


def motive_tint(motive: str) -> int | None:
    """单色的小图案返回它的颜色（画的时候整个染色）；多色的（标志、渐变）返回 None，原样画。主题
    给不许改色的部分标了 `data-mit-no-recolor`，没标的多色图案（python）按颜色数认。"""
    colors = {hex_color(c) for c in COLOR.findall(motive)}
    if "data-mit-no-recolor" in motive or "url(" in motive or len(colors) != 1:
        return None
    return colors.pop()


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
    svg_text: dict[str, str] = {}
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
        if icon.startswith("folder"):
            svg_text[icon] = data.strip()

    # 文件夹图标拆两层，同样的小图案（关着的和打开的、同图案的文件夹）只存一份。
    motives: dict[str, int] = {}
    motive_consts: dict[str, int] = {}
    folder_rust: dict[str, str] = {}
    for icon, data in svg_text.items():
        color, motive = split_folder(icon, data)
        motive_index = motives.setdefault(motive, len(motives)) if motive else None
        is_open = icon.removesuffix("_light").endswith("-open")
        folder_rust[icon] = (
            f"Some(FolderData {{ open: {str(is_open).lower()}, color: 0x{color:06x}, "
            f"motive: {f'Some(FolderMotive({motive_index}))' if motive else 'None'} }})"
        )
        if motive and icon in folder_icons:
            motive_consts[const_name(icon.removeprefix("folder-"))] = motive_index
    for name, motive in extra_motives(package).items():
        if const_name(name) in motive_consts:
            raise SystemExit(f"小图案 {name} 和主题的重名")
        motive_consts[const_name(name)] = motives.setdefault(motive, len(motives))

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
        "use super::{FileIcon, FolderData, FolderMotive, IconData, MotiveData, NO_ICON};",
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
            f"        folder: {folder_rust.get(icon, 'None')},\n"
            "    },"
        )
    lines += ["];", "", "#[allow(dead_code)]", "impl FileIcon {"]
    for icon in entries[:base_count]:
        lines.append(f"    pub const {const_name(icon)}: Self = Self({index[icon]});")
    lines.append("}")
    lines += [
        "",
        "// 文件夹图标去掉文件夹那层剩下的小图案；最后三个（星星、书签、标签）是主题里没有、",
        "// generate.py 补画的。",
        f"pub(super) const MOTIVE_COUNT: usize = {len(motives)};",
        "",
        "pub(super) static MOTIVES: [MotiveData; MOTIVE_COUNT] = [",
    ]
    for motive in motives:
        if '"##' in motive:
            raise SystemExit("小图案里有 \"##，放不进原始字符串")
        tint = motive_tint(motive)
        lines += [
            "    MotiveData {",
            f'        svg: r##"{motive}"##,',
            f"        color: {f'Some(0x{tint:06x})' if tint is not None else 'None'},",
            "    },",
        ]
    lines += ["];", "", "#[allow(dead_code)]", "impl FolderMotive {"]
    for name, motive_index in motive_consts.items():
        lines.append(f"    pub const {name}: Self = Self({motive_index});")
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
        f"{len(entries)} 个 SVG（基础 {base_count}），小图案 {len(motives)}，文件名 {len(file_names)}，"
        f"扩展名 {len(extensions)}，文件夹名 {len(folder_names)}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
