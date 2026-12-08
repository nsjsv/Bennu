# Bennu

[![AUR](https://img.shields.io/aur/version/bennu-bin)](https://aur.archlinux.org/packages/bennu-bin)
[![License](https://img.shields.io/github/license/nsjsv/Bennu)](LICENSE)
[![Telegram](https://img.shields.io/badge/Telegram-群聊-26A5E4?logo=telegram&logoColor=white)](https://t.me/bennu_chat)

[English](README.md) | 简体中文

**一个认真对待文件操作的 Linux 文件管理器**

用 Rust 编写，围绕多栏浏览、后台任务、索引搜索与内容预览构建。

主要在 Wayland 环境下开发和测试。

[Releases](https://github.com/nsjsv/Bennu/releases) · [AUR](https://aur.archlinux.org/packages/bennu-bin) · [Issues](https://github.com/nsjsv/Bennu/issues) · [Pull Requests](https://github.com/nsjsv/Bennu/pulls) · [License](LICENSE)

## 截图预览

<p align="center">
  <img src="docs/images/columns.png" alt="多栏浏览" width="49%">
  <img src="docs/images/list.png" alt="列表视图" width="49%">
</p>
<p align="center"><b>多栏浏览</b> · <b>列表视图</b></p>

<p align="center">
  <img src="docs/images/grid.png" alt="网格视图" width="49%">
  <img src="docs/images/preview.png" alt="内容预览" width="49%">
</p>
<p align="center"><b>网格视图</b> · <b>内容预览</b></p>

<p align="center">
  <img src="docs/images/appearance.png" alt="外观与配色" width="49%">
  <img src="docs/images/localsend.png" alt="LocalSend 互传" width="49%">
</p>
<p align="center"><b>外观与配色</b> · <b>LocalSend 互传</b></p>

## 功能亮点

- **多栏浏览，也保留熟悉的列表视图。** 沿目录层级逐栏展开，或切换到更适合扫描和排序的列表视图。标签页与分屏面板可以同时处理多个位置。右侧停靠栏放着信息、任务、快捷操作、文件夹树和内置终端。
- **搜索范围由你决定。** 可以递归搜索当前目录、Home 或所有已索引位置，也可以在设置中加入自定义索引目录，还能按标签、类型、大小筛选。索引在后台以最低优先级运行。后台服务不可用时，当前目录搜索仍会回退到本地扫描。
- **先看一眼，不必每次都打开应用。** 可预览文本、Markdown、CSV 表格、目录树、压缩包、字体、PDF、Office 文档、图片（含 AVIF、HEIC、JPEG XL、相机 RAW）、音频和视频，音视频可以调倍速。部分格式需要安装可选依赖。
- **打开陌生文件也放心。** 图片等文件在一个锁死的独立进程里解码；ffmpeg、poppler、LibreOffice、7z、git 这些外部工具只能碰到要处理的文件，也不能联网。
- **复制移动靠得住。** 多个任务同时跑，先写临时文件再改名，目标盘空间不够时开始前就停下。任务可以暂停、取消、失败后重试；关掉窗口也会在后台做完再通知你。
- **标签和 Git 状态。** 给文件和文件夹打带颜色的标签，在侧栏按标签找；Git 仓库里文件名旁边直接显示状态。文件夹还能设颜色、标记和封面图。
- **键盘就能做完。** 快捷键可改，支持 Vim 按键，F1 列出全部快捷键，输入名字（含拼音首字母）直接跳过去。Alt+Space 打开超级输入框；自定义动作和 Dolphin 服务菜单会进右键菜单，规则能在新文件出现时自动执行。
- **融入 Linux 桌面，而不是另起一套。** 支持 GTK 书签、UDisks2 存储设备（含解锁加密盘）、SMB / WebDAV / SFTP / FTP / NFS 网络位置与局域网浏览、以管理员身份打开文件夹、桌面主题、默认应用与终端调用，还能接管系统的文件选择框。
- **常用细节可以自己定。** 隐藏文件、启动位置、会话恢复、语言、界面字号、终端、GPU 偏好、文件校验和快捷键都可以在设置中调整。属性窗口支持目录统计和权限修改。

此外还支持回收站、批量重命名、压缩与解压、图片和音视频格式转换、智能文件夹、找大文件和重复文件、拖放（包括从浏览器拖进来的图片、文字和链接）、LocalSend 与手机互传，以及多目标文件属性等日常操作。

## 安装

### Arch Linux（AUR）

推荐直接安装预编译包 [bennu-bin](https://aur.archlinux.org/packages/bennu-bin)：

```bash
paru -S bennu-bin
```

想先用上测试版，就改装 [bennu-preview-bin](https://aur.archlinux.org/packages/bennu-preview-bin)：每个测试版、正式版它都会更新；和 `bennu-bin` 装哪个 pacman 都会替换掉另一个。

> 从旧包 `file-manager-bin` 迁移：直接安装 `bennu-bin`，pacman 会提示移除旧包；
> 首次启动会自动把 `~/.local/share/file-manager` 与 `~/.config/file-manager`
> 搬移到 `bennu/`，标签页、偏好与操作记录原样保留。

### Debian / Ubuntu

兼容 Ubuntu 24.04+、Debian 13+。加一次 apt 源，以后 `sudo apt upgrade` 就会更新 Bennu：

```bash
sudo wget -O /etc/apt/sources.list.d/bennu.sources https://nsjsv.github.io/Bennu/apt/stable/bennu.sources
sudo apt update && sudo apt install bennu
```

想先用上测试版，把第一条命令里的 `apt/stable/` 换成 `apt/preview/`，出了正式版它也会更新。两个源都用 `bennu.sources` 里嵌的密钥签名
（`ED75 2A8E 4E4E 0763 3792 44FB 3B26 9B18 D8BA 114E`）。不想再从它更新，删掉这个文件即可。

也可以从 [Releases](https://github.com/nsjsv/Bennu/releases) 下载 `.deb` 直接安装：

```bash
sudo apt install ./bennu_*_amd64.deb
```

### Fedora / openSUSE

从 [Releases](https://github.com/nsjsv/Bennu/releases) 下载 `.rpm` 安装：

```bash
sudo dnf install ./bennu-*.rpm
```

### NixOS

仓库本身是一个 flake。把它加进系统的 flake，再注册软件包、它的用户服务和 D-Bus 唤起：

```nix
# flake.nix
inputs.bennu.url = "github:nsjsv/Bennu/stable";   # 也要测试版：github:nsjsv/Bennu/preview

# configuration.nix（`inputs` 经 `specialArgs` 传进来）
{ pkgs, inputs, ... }:
let
  bennu = inputs.bennu.packages.${pkgs.stdenv.hostPlatform.system}.default;
in
{
  environment.systemPackages = [ bennu ];
  systemd.packages = [ bennu ];       # bennu-search.service、bennu-portal.service
  services.dbus.packages = [ bennu ];
  # 直接下载编好的 Bennu，不在本机编译：
  nix.settings.extra-substituters = [ "https://bennu.cachix.org" ];
  nix.settings.extra-trusted-public-keys = [ "bennu.cachix.org-1:E+Sn0e5rPRSzreRVPQ+kCKXRFxL/0mxu3BiD6+FXXAg=" ];
  # 可选：把 Bennu 作为文件选择窗口（再在 portals.conf 里选它）：
  # xdg.portal.extraPortals = [ bennu ];
}
```

`stable` 始终是最新正式版，`preview` 是最新的测试版或正式版。两个分支都是先在 bennu.cachix.org 放好编好的成品才挪过去，加了那两行 `nix.settings`，`nix flake update` 拿到新版本就是下载，不在本机编。不安装先试试：`nix run github:nsjsv/Bennu/stable`。

其他发行版可以先查看 [Releases](https://github.com/nsjsv/Bennu/releases)。如果预编译包无法运行，请按下文从源码构建。

以上预编译包均不自动启用后台服务，PDF/Office、音频、视频、压缩包等预览依赖的可选软件（poppler、ffmpeg、7zip、gvfs 等）以弱依赖声明，需要时自行安装。

### 启用索引搜索

发行包会安装 `bennu-search.service`。启用后，搜索服务会在后台维护 Home 和自定义位置的索引：

```bash
systemctl --user enable --now bennu-search.service
```

查看状态和日志：

```bash
systemctl --user status bennu-search.service
journalctl --user -u bennu-search.service -f
```

## 使用

安装后的命令名是 `bennu`：

```bash
bennu
```

| 命令| 行为|
| - | - |
| `bennu`| 按设置中的 Home、自定义目录或上次会话策略启动|
| `bennu .`| 打开当前目录|
| `bennu ~/Downloads ~/Documents`| 按顺序在同一窗格中打开多个标签|
| `bennu report.pdf notes.txt`| 打开文件所在目录并选中对应文件|
| `bennu --new-window .`| 不管“启动行为”设置，另开一个窗口|
| `bennu --box`| 打开超级输入框（已经开着时在现有窗口里打开）|
| `bennu --show` / `--hide` / `--toggle`| 呼出窗口（没开就启动）/ 关掉窗口 / 窗口在前台就关、否则呼出。给快捷键绑定用|

应用已经运行时，再次执行命令会复用现有实例：不带路径时聚焦主窗口，带路径时复用已有标签并补充缺失目录，不会清空其他标签或分栏。

路径可以是绝对路径，也可以相对当前终端目录。当前 CLI 只接受本地文件系统路径，不接受 URI；如果任一路径无效，整次启动都会被拒绝。

查看帮助和版本：

```bash
bennu --help
bennu --version
```

## 文档

更多使用教程在 `docs/` 目录：

- [Matugen 配色](docs/matugen.md)：从壁纸生成配色，所有窗口热更新
- [Niri 悬浮窗口](docs/niri.md)：让文件选择器悬浮打开（应用自己的窗口已自动悬浮）
- [自定义动作](docs/actions.md)：把转换、压缩、复制、移动、执行命令串成自己的右键菜单项，还能绑快捷键
- [超级输入框](docs/super-box.md)：Alt+Space 打开，键盘找功能、动作、设置，跳转路径、新建文件
- [文件选择框](docs/filechooser-portal.md)：让浏览器、Flatpak 应用等弹出的“打开 / 另存为”用 Bennu 的窗口

## 从源码构建

下面以 Arch Linux 为例。先安装 Rust 工具链、构建依赖和核心运行命令：

```bash
sudo pacman -S --needed base-devel git rust cargo pkgconf \
  acl alsa-lib dav1d fontconfig glib2 libjpeg-turbo libnotify libxkbcommon wayland wl-clipboard xdg-utils
```

克隆仓库，构建并运行：

```bash
git clone https://github.com/nsjsv/Bennu.git
cd Bennu
cargo build --release --locked -p app-ui -p file-search-daemon -p bennu-confine
cargo build --release --locked -p bennu-decoder
./target/release/app-ui
```

`bennu-decoder` 要单独一条命令构建：和 `app-ui` 放在同一条命令里，`app-ui` 会被多链上一批图片解码库。它和 `bennu-confine` 必须与 `app-ui` 在同一目录（或装在 `/usr/lib/bennu/`），否则图片预览和 ffmpeg、poppler 等外部工具都用不了。

源码构建的 App 二进制名为 `app-ui`，搜索 daemon 为 `bennu-searchd`。这些命令不会安装 systemd user unit 或品牌 D-Bus service；如果系统中没有兼容的搜索服务，索引搜索不可用，但当前目录搜索仍可回退到本地扫描。

**可选预览、压缩包与桌面集成依赖**

```bash
sudo pacman -S --needed 7zip ffmpeg ffmpegthumbnailer git libreoffice-fresh poppler \
  gvfs gvfs-afc gvfs-dnssd gvfs-gphoto2 gvfs-mtp gvfs-nfs gvfs-smb gvfs-wsdd libsecret udisks2
```

| 能力| 依赖|
| - | - |
| 音频、视频预览与元数据，HEIC / JPEG XL 等图片| `ffmpeg`；视频缩略图可使用 `ffmpegthumbnailer`|
| PDF 预览| Poppler（`pdfinfo`、`pdftoppm`）|
| Office 文档预览| LibreOffice 与 Poppler|
| `.zip` / `.7z` 创建，以及 `.zip` / `.7z` / `.rar` 预览、包内浏览和解压 | `7z`、`7zz` 或 `7za`（Arch 包名为 `7zip`）|
| `.tar` / `.tar.gz` / `.tar.xz` / `.tar.zst` / `.tar.bz2` | GNU `tar` 与 `gzip`（多数发行版自带）；对应格式另需 `xz`、`zstd`、`bzip2`|
| Git 状态| `git`|
| SFTP、FTP，以管理员身份打开文件夹| `gvfs`|
| WebDAV| `gvfs-dnssd`（Arch 的 WebDAV 后端在这个包里）|
| SMB|`gvfs-smb`|
| NFS|`gvfs-nfs`|
| 局域网浏览| `gvfs-smb`（Windows 共享）、`gvfs-wsdd`（WS-Discovery）、`gvfs-dnssd`（mDNS）|
| Android / MTP 设备|`gvfs-mtp`|
| 数码相机|`gvfs-gphoto2`|
| Apple / AFC 设备|`gvfs-afc`|
| 保存网络密码|`libsecret` 提供的 `secret-tool`|
| 存储设备发现、挂载、解锁加密盘与安全移除| `udisks2`|

缺少可选依赖时，只会影响对应能力。AVIF 由内置图片解码器支持，构建和运行时使用 `dav1d`；超大 JPEG 放大查看时用系统的 `libjpeg-turbo` 逐行解码。

## 平台说明

目前主要支持 Linux / Wayland。其他发行版如果无法使用预编译包，建议从源码构建。

Windows、macOS 和 X11 不保证可用。

**D-Bus 与其他文件管理器共存**

运行中的应用会以 `DoNotQueue` 尝试提供标准 `org.freedesktop.FileManager1` 接口。如果 Nautilus、Dolphin、Thunar 等文件管理器已经占用标准名称，本应用不会替换它，也不会排队抢占；品牌单实例端点和普通 GUI 仍可正常使用。

发行包不会安装另一个声明标准名称的 D-Bus service 文件。

## 参与项目

如果某个操作不符合你的习惯，或在特定发行版、桌面环境中无法工作，欢迎提交 [Issue](https://github.com/nsjsv/Bennu/issues)。提供复现步骤、预期结果、实际结果和相关日志，会让问题更容易定位。

代码改动可以通过 [Pull Request](https://github.com/nsjsv/Bennu/pulls) 提交。

### AI 辅助提交说明

如果 PR 中的代码主要由 AI 生成，或经过 AI 大量辅助修改，请在标题中加上 `[AI]`：

```text
[AI] 修复文件搜索刷新问题
```

只用 AI 做少量解释、资料查询或辅助排查时，不需要添加该标识。

## 许可证

本项目采用 [GPL-3.0-or-later](LICENSE) 许可证。

## 致谢

感谢 [LinuxDo](https://linux.do/) 社区的交流与反馈。

文件和文件夹图标来自 [Material Icon Theme](https://github.com/material-extensions/vscode-material-icon-theme)（MIT 许可，见[许可证](crates/bennu-theme/assets/icons/material/LICENSE.md)）。界面图标，以及设置里可以换回的单色文件图标，来自 [Lucide](https://lucide.dev/)（ISC 许可，见[许可证](crates/bennu-theme/assets/icons/lucide/LICENSE.md)）。
