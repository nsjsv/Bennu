# 安装 Bennu

[English](install.md)

Bennu 只有 x86_64 的预编译包。下面按发行版说明怎么装、怎么更新、怎么换成测试版，最后是装好以后的设置和卸载。

## 正式版和测试版

- **正式版**：推荐大多数人用。
- **测试版**：版本号像 `0.6.2-rc.1`，新功能和修复先在这里发出来。最后一个测试版放出一周没有新问题，就原样发成正式版。遇到问题请提交到 [Issues](https://github.com/nsjsv/Bennu/issues)。

跟测试版的渠道出了正式版也会跟上，不会落在正式版后面。

| 发行版 | 正式版 | 测试版 | 自动更新 |
|---|---|---|---|
| Arch Linux | AUR `bennu-bin` | AUR `bennu-preview-bin` | 是 |
| Debian / Ubuntu | apt 源 `stable` | apt 源 `preview` | 是 |
| NixOS | flake 分支 `stable` | flake 分支 `preview` | 是 |
| Fedora | Releases 页面的 rpm | Releases 页面标着 Pre-release 的 rpm | 否，每次手动下载 |
| 其他发行版 | 压缩包，或从源码构建 | 同左 | 否 |

## Arch Linux

正式版：

```bash
paru -S bennu-bin
```

测试版：

```bash
paru -S bennu-preview-bin
```

用 yay 的把 `paru` 换成 `yay`。以后 `paru -Syu` 就会更新。两个包装哪一个，pacman 都会替换掉另一个，换渠道就是装另一个包。

> 从旧包 `file-manager-bin` 迁移：直接安装 `bennu-bin`，pacman 会提示移除旧包。首次启动时，
> `~/.local/share/file-manager` 和 `~/.config/file-manager` 会自动搬到 `bennu/`，标签页、偏好和操作记录原样保留。

## Debian / Ubuntu

要求 Ubuntu 24.04 及以上，或 Debian 13 及以上。

正式版：

```bash
sudo wget -O /etc/apt/sources.list.d/bennu.sources https://nsjsv.github.io/Bennu/apt/stable/bennu.sources
sudo apt update && sudo apt install bennu
```

测试版：把第一条命令里的 `apt/stable/` 换成 `apt/preview/`：

```bash
sudo wget -O /etc/apt/sources.list.d/bennu.sources https://nsjsv.github.io/Bennu/apt/preview/bennu.sources
sudo apt update && sudo apt install bennu
```

- **更新**：`sudo apt update && sudo apt upgrade`，或者用系统自带的「软件更新」。
- **换渠道**：用另一个地址重新运行第一条命令（覆盖同一个文件），再 `sudo apt update && sudo apt upgrade`。从测试版换回正式版时，apt 不会降级：已经装着的测试版留着，下一个正式版出来后自动升上去。
- **签名**：两个源都用 `bennu.sources` 里嵌的密钥签名，指纹 `ED75 2A8E 4E4E 0763 3792 44FB 3B26 9B18 D8BA 114E`。
- **2026-12-07 之前加过源的**：源的地址变了，重新运行一次上面的第一条命令就行。
- **不加源**：从 [Releases](https://github.com/nsjsv/Bennu/releases) 下载 `.deb`，`sudo apt install ./bennu_*_amd64.deb`。这样装的不会自动更新；「设置 → 关于」里可以开更新提醒。

## NixOS

仓库本身是一个 flake。把它加进系统的 flake，再注册软件包、它的用户服务和 D-Bus 唤起：

```nix
# flake.nix
inputs.bennu.url = "github:nsjsv/Bennu/stable";   # 测试版：github:nsjsv/Bennu/preview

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

- `stable` 始终是最新正式版，`preview` 是最新的测试版或正式版。新版本先在 bennu.cachix.org 放好编好的成品，分支才挪过去，所以加了那两行 `nix.settings`，更新就是下载，不在本机编译。
- **更新**：`nix flake update bennu`，再 `sudo nixos-rebuild switch`。
- **换渠道**：改 `inputs.bennu.url` 里的分支名，再更新。
- **不安装先试试**：`nix run github:nsjsv/Bennu/stable`（测试版用 `preview`）。

## Fedora

还没有 rpm 源，每个版本都要到 [Releases](https://github.com/nsjsv/Bennu/releases) 下载 `.rpm`：正式版在标着 Latest 的版本里，测试版在标着 Pre-release 的版本里。

```bash
sudo dnf install ./bennu-*.rpm
```

更新时下载新的 rpm，再运行同一条命令。「设置 → 关于」里可以开更新提醒。

openSUSE 可以试试同一个 rpm（`sudo zypper install ./bennu-*.rpm`）。它的依赖按 Fedora 的包名写，openSUSE 上可能装不上，遇到请提交到 Issues。

## 其他发行版

[Releases](https://github.com/nsjsv/Bennu/releases) 里的压缩包 `bennu-<版本>-x86_64.tar.xz` 是装进 `/usr` 的整套文件（AUR 的包就是用它做的）。解压后可以直接运行里面的 `usr/bin/bennu` 试用；跑不起来，或者想要索引搜索、文件选择窗口这些后台服务，请按 [README](../README.zh-CN.md#从源码构建) 从源码构建。

## 装好以后

### 可选软件

预编译包不会自动装这些。需要哪项功能，就装对应的软件：

| 功能 | Arch | Debian / Ubuntu | Fedora |
|---|---|---|---|
| PDF 预览 | `poppler` | `poppler-utils` | `poppler-utils` |
| Office 文档预览 | `libreoffice` 和 `poppler` | `libreoffice` 和 `poppler-utils` | `libreoffice` 和 `poppler-utils` |
| 音频、视频预览 | `ffmpeg` | `ffmpeg` | `ffmpeg` |
| 视频缩略图 | `ffmpegthumbnailer` | `ffmpegthumbnailer` | `ffmpegthumbnailer` |
| zip、7z、rar 预览和解压 | `7zip` | `7zip` | `7zip` |
| 网络位置、手机、相机、以管理员身份打开 | `gvfs`，以及 `gvfs-smb`、`gvfs-mtp` 等 | `gvfs-backends`、`gvfs-fuse` | `gvfs`、`gvfs-fuse`，以及 `gvfs-smb`、`gvfs-mtp` 等 |
| 记住网络位置的密码 | `libsecret` | `libsecret-tools` | `libsecret` |
| U 盘、硬盘等存储设备 | `udisks2` | `udisks2` | `udisks2` |
| 文件的 git 状态 | `git` | `git` | `git` |

### 启用索引搜索

安装包带着搜索服务 `bennu-search.service`，但不会自动启用。启用后，它在后台维护 Home 和自定义位置的索引：

```bash
systemctl --user enable --now bennu-search.service
```

### 设为默认文件管理器

```bash
xdg-mime default bennu.desktop inode/directory
```

之后用 `xdg-open` 打开文件夹（大多数程序打开文件夹都走它）会用 Bennu。浏览器的「在文件夹中显示」、全局快捷键、KDE 和 GNOME 的搜索，见[在各家桌面上用](desktops.zh-CN.md)。

### 文件选择窗口

浏览器、Flatpak 应用等弹出的「打开 / 另存为」也可以用 Bennu 的窗口，安装后不会自动生效，设置方法见 [文件选择框](filechooser-portal.md)。

## 卸载

| 发行版 | 命令 |
|---|---|
| Arch Linux | `paru -R bennu-bin`（测试版是 `bennu-preview-bin`） |
| Debian / Ubuntu | `sudo apt remove bennu`，再 `sudo rm /etc/apt/sources.list.d/bennu.sources` 删掉源 |
| NixOS | 从配置里删掉，再 `sudo nixos-rebuild switch` |
| Fedora | `sudo dnf remove bennu` |

卸载不会删除你的设置和数据。不再需要的话，手动删掉 `~/.config/bennu`、`~/.local/share/bennu` 和 `~/.cache/bennu`。

## 遇到问题

请提交到 [Issues](https://github.com/nsjsv/Bennu/issues)，也可以来 [Telegram 群](https://t.me/bennu_chat) 交流。
