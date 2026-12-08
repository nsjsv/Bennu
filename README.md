# Bennu

[![AUR](https://img.shields.io/aur/version/bennu-bin)](https://aur.archlinux.org/packages/bennu-bin)
[![License](https://img.shields.io/github/license/nsjsv/Bennu)](LICENSE)
[![Telegram](https://img.shields.io/badge/Telegram-Group-26A5E4?logo=telegram&logoColor=white)](https://t.me/bennu_chat)

English | [简体中文](README.zh-CN.md)

**A Linux file manager that takes file operations seriously**

Written in Rust and built around multi-column browsing, background tasks, indexed search, and content previews.

Developed and tested mainly on Wayland.

[Releases](https://github.com/nsjsv/Bennu/releases) · [AUR](https://aur.archlinux.org/packages/bennu-bin) · [Issues](https://github.com/nsjsv/Bennu/issues) · [Pull Requests](https://github.com/nsjsv/Bennu/pulls) · [License](LICENSE)

## Screenshots

<p align="center">
  <img src="docs/images/columns.png" alt="Columns" width="49%">
  <img src="docs/images/list.png" alt="List view" width="49%">
</p>
<p align="center"><b>Columns</b> · <b>List view</b></p>

<p align="center">
  <img src="docs/images/grid.png" alt="Grid view" width="49%">
  <img src="docs/images/preview.png" alt="Quick preview" width="49%">
</p>
<p align="center"><b>Grid view</b> · <b>Quick preview</b></p>

<p align="center">
  <img src="docs/images/appearance.png" alt="Themes & color schemes" width="49%">
  <img src="docs/images/localsend.png" alt="LocalSend" width="49%">
</p>
<p align="center"><b>Themes &amp; color schemes</b> · <b>LocalSend</b></p>

## Features

- **Multi-column browsing, with a familiar list view too.** Expand directories column by column along the hierarchy, or switch to a list view better suited for scanning and sorting. Tabs and split panes let you work with multiple locations at once. A dock on the right holds info, tasks, quick actions, a folder tree, and a built-in terminal.
- **You decide the search scope.** Search the current directory recursively, your Home, or all indexed locations, add custom indexed directories in Settings, and filter by tag, type, or size. Indexing runs at the lowest priority in the background. When the background service is unavailable, current-directory search still falls back to a local scan.
- **Take a peek instead of opening another app.** Preview text, Markdown, CSV tables, directory trees, archives, fonts, PDF, Office documents, images (including AVIF, HEIC, JPEG XL, and camera raw), audio, and video, with adjustable playback speed. Some formats need optional dependencies.
- **Safe with files you don't trust.** Images and similar files are decoded in a separate, locked-down process; external tools such as ffmpeg, poppler, LibreOffice, 7z, and git only reach the files they work on and can't go online.
- **Copying and moving you can rely on.** Tasks run side by side, write to a temporary file and rename it at the end, and stop before starting when the target disk is too full. Pause, cancel, or retry failed ones; closing the window lets them finish in the background and notifies you.
- **Tags and Git status.** Give files and folders colored tags and find them by tag in the sidebar; inside a Git repository, status shows right next to file names. Folders can also get a color, an emblem, and a cover picture.
- **Everything from the keyboard.** Shortcuts are configurable, Vim keys are supported, F1 lists every shortcut, and typing a name (pinyin initials too) jumps to it. Alt+Space opens the super box; custom actions and Dolphin service menus go into the context menu, and rules can run them on new files automatically.
- **Blends into the Linux desktop instead of reinventing it.** Supports GTK bookmarks, UDisks2 storage devices (including unlocking encrypted drives), SMB / WebDAV / SFTP / FTP / NFS network locations and local network browsing, opening folders as administrator, desktop themes, default apps, and terminal invocation, and can take over the system file chooser.
- **Everyday details are yours to tune.** Hidden files, startup location, session restore, language, interface text size, terminal, GPU preference, file checksums, and keyboard shortcuts are all adjustable in Settings. The properties window supports directory statistics and permission changes.

Also included: trash, batch rename, compression and extraction, image, audio and video conversion, smart folders, finding large and duplicate files, drag and drop (including images, text, and links dragged in from a browser), LocalSend transfers with your phone, multi-target file properties, and other everyday operations.

## Installation

### Arch Linux (AUR)

The recommended way is the prebuilt package [bennu-bin](https://aur.archlinux.org/packages/bennu-bin):

```bash
paru -S bennu-bin
```

To try release candidates before they become a release, install [bennu-preview-bin](https://aur.archlinux.org/packages/bennu-preview-bin) instead; it moves on to each release as well, and pacman swaps it for `bennu-bin` (or back) when you install the other one.

> Migrating from the old package `file-manager-bin`: just install `bennu-bin`; pacman will offer to remove the old package.
> On first launch the app automatically moves `~/.local/share/file-manager` and `~/.config/file-manager`
> into `bennu/` — tabs, preferences, and history are preserved as-is.

### Debian / Ubuntu

Ubuntu 24.04+, Debian 13+. Add the apt repository once; after that `sudo apt upgrade` keeps Bennu up to date:

```bash
sudo wget -O /etc/apt/sources.list.d/bennu.sources https://nsjsv.github.io/Bennu/apt/stable/bennu.sources
sudo apt update && sudo apt install bennu
```

To get release candidates as well, use `apt/preview/` instead of `apt/stable/` in the first command; it moves on to each release too. Both repositories are signed with the key embedded in `bennu.sources`
(`ED75 2A8E 4E4E 0763 3792 44FB 3B26 9B18 D8BA 114E`). To stop updates from them, delete that file.

Or download the `.deb` from [Releases](https://github.com/nsjsv/Bennu/releases) and install it directly:

```bash
sudo apt install ./bennu_*_amd64.deb
```

### Fedora / openSUSE

Download the `.rpm` from [Releases](https://github.com/nsjsv/Bennu/releases):

```bash
sudo dnf install ./bennu-*.rpm
```

### NixOS

The repository is a flake. Add it to your system flake and register the package, its user services and its D-Bus activation:

```nix
# flake.nix
inputs.bennu.url = "github:nsjsv/Bennu/stable";   # release candidates too: github:nsjsv/Bennu/preview

# configuration.nix (with `inputs` passed through `specialArgs`)
{ pkgs, inputs, ... }:
let
  bennu = inputs.bennu.packages.${pkgs.stdenv.hostPlatform.system}.default;
in
{
  environment.systemPackages = [ bennu ];
  systemd.packages = [ bennu ];       # bennu-search.service, bennu-portal.service
  services.dbus.packages = [ bennu ];
  # Download Bennu prebuilt instead of compiling it:
  nix.settings.extra-substituters = [ "https://bennu.cachix.org" ];
  nix.settings.extra-trusted-public-keys = [ "bennu.cachix.org-1:E+Sn0e5rPRSzreRVPQ+kCKXRFxL/0mxu3BiD6+FXXAg=" ];
  # Optional, to offer Bennu as the file chooser (then select it in portals.conf):
  # xdg.portal.extraPortals = [ bennu ];
}
```

`stable` always points at the latest release and `preview` at the latest release candidate or release. Each of them is built and cached on bennu.cachix.org before the branch moves, so with the two `nix.settings` lines `nix flake update` brings the new version as a download instead of a long local build. To try Bennu without installing it: `nix run github:nsjsv/Bennu/stable`.

For other distributions, check [Releases](https://github.com/nsjsv/Bennu/releases) first. If the prebuilt packages don't work for you, build from source below.

The prebuilt packages above never enable the background service automatically, and the optional software needed for PDF/Office, audio, video, and archive previews (poppler, ffmpeg, 7zip, gvfs, etc.) is declared as weak dependencies — install it as needed.

### Enabling indexed search

Packages install `bennu-search.service`. Once enabled, the search service maintains an index of Home and custom locations in the background:

```bash
systemctl --user enable --now bennu-search.service
```

Check status and logs:

```bash
systemctl --user status bennu-search.service
journalctl --user -u bennu-search.service -f
```

## Usage

The command after installation is `bennu`:

```bash
bennu
```

| Command| Behavior|
| - | - |
| `bennu`| Starts following the Home, custom directories, or last-session policy in Settings |
| `bennu .`| Opens the current directory|
| `bennu ~/Downloads ~/Documents`| Opens multiple locations as tabs in one pane, in order|
| `bennu report.pdf notes.txt`| Opens each file's folder and selects it|
| `bennu --new-window .`| Opens a separate window, whatever the launch behavior setting says|
| `bennu --box`| Opens the super box (in the running window if Bennu is already open)|
| `bennu --show` / `--hide` / `--toggle`| Bring the window to the front (starting Bennu if needed) / close it / close it when it is in front, otherwise bring it to the front. Meant for a key binding|

If the app is already running, invoking the command again reuses the existing instance: without paths it focuses the main window; with paths it reuses existing tabs and only adds missing directories — other tabs and columns are never cleared.

Paths can be absolute or relative to the current terminal directory. The CLI currently accepts local filesystem paths only, not URIs; if any path is invalid, the entire launch is rejected.

For help and version:

```bash
bennu --help
bennu --version
```

## Documentation

More tutorials live in `docs/`:

- [Matugen color scheme](docs/matugen.md): generate a palette from your wallpaper, hot-reloaded across all windows
- [Niri floating windows](docs/niri.md): open the file chooser as a floating window (the app's own windows already float)
- [Custom actions](docs/actions.md) (in Chinese): chain conversion, compression, copying, moving and commands into your own context menu entries with shortcuts
- [Super box](docs/super-box.md) (in Chinese): Alt+Space finds features, actions and settings, goes to paths and makes new files from the keyboard
- [File chooser](docs/filechooser-portal.md) (in Chinese): make the open / save dialogs of browsers, Flatpak apps and others use Bennu's window

## Building from source

Arch Linux is used as the example below. First install the Rust toolchain, build dependencies, and core runtime commands:

```bash
sudo pacman -S --needed base-devel git rust cargo pkgconf \
  acl alsa-lib dav1d fontconfig glib2 libjpeg-turbo libnotify libxkbcommon wayland wl-clipboard xdg-utils
```

Clone the repository, build, and run:

```bash
git clone https://github.com/nsjsv/Bennu.git
cd Bennu
cargo build --release --locked -p app-ui -p file-search-daemon -p bennu-confine
cargo build --release --locked -p bennu-decoder
./target/release/app-ui
```

`bennu-decoder` needs its own command: built together with `app-ui`, it would make `app-ui` link a set of extra image decoders. It and `bennu-confine` must sit in the same directory as `app-ui` (or in `/usr/lib/bennu/`), otherwise image previews and external tools such as ffmpeg and poppler don't work.

When built from source, the app binary is named `app-ui` and the search daemon is `bennu-searchd`. These commands do not install the systemd user unit or the branded D-Bus service; without a compatible search service on the system, indexed search is unavailable, but current-directory search still falls back to a local scan.

**Optional preview, archive, and desktop-integration dependencies**

```bash
sudo pacman -S --needed 7zip ffmpeg ffmpegthumbnailer git libreoffice-fresh poppler \
  gvfs gvfs-afc gvfs-dnssd gvfs-gphoto2 gvfs-mtp gvfs-nfs gvfs-smb gvfs-wsdd libsecret udisks2
```

| Capability| Dependency|
| - | - |
| Audio and video preview, media metadata, HEIC / JPEG XL and similar images|`ffmpeg`; `ffmpegthumbnailer` for video thumbnails|
| PDF preview| Poppler (`pdfinfo`, `pdftoppm`)|
| Office document preview| LibreOffice and Poppler|
| `.zip` / `.7z` creation, plus `.zip` / `.7z` / `.rar` preview, browsing, and extraction | `7z`, `7zz`, or `7za` (Arch package: `7zip`)|
| `.tar` / `.tar.gz` / `.tar.xz` / `.tar.zst` / `.tar.bz2` | GNU `tar` and `gzip` (preinstalled on most distributions); `xz`, `zstd`, `bzip2` for those formats |
| Git status|`git`|
| SFTP, FTP, opening folders as administrator|`gvfs`|
| WebDAV|`gvfs-dnssd` (Arch ships the WebDAV backend in it)|
| SMB|`gvfs-smb`|
| NFS|`gvfs-nfs`|
| Local network browsing|`gvfs-smb` (Windows shares), `gvfs-wsdd` (WS-Discovery), `gvfs-dnssd` (mDNS)|
| Android / MTP devices|`gvfs-mtp`|
| Digital cameras|`gvfs-gphoto2`|
| Apple / AFC devices|`gvfs-afc`|
| Saving network passwords|`secret-tool` provided by `libsecret`|
| Storage device discovery, mounting, unlocking encrypted drives, safe removal|`udisks2`|

A missing optional dependency only affects the matching capability. AVIF is supported by the built-in image decoder, which uses `dav1d` at build and run time; very large JPEGs are decoded row by row with the system `libjpeg-turbo` when zoomed in.

## Platform notes

The main target today is Linux / Wayland. On other distributions where prebuilt packages don't work, build from source.

Windows, macOS, and X11 are not guaranteed to work.

**D-Bus and coexisting with other file managers**

A running instance tries to provide the standard `org.freedesktop.FileManager1` interface using `DoNotQueue`. If Nautilus, Dolphin, Thunar, or another file manager already owns the standard name, this app neither replaces it nor queues to take over; the branded single-instance endpoint and the normal GUI keep working.

Release packages do not install another D-Bus service file claiming the standard name.

## Contributing

If an operation doesn't match your expectations, or doesn't work on a specific distribution or desktop environment, please open an [Issue](https://github.com/nsjsv/Bennu/issues). Reproduction steps, expected vs. actual results, and relevant logs make problems much easier to track down.

Code changes are welcome via [Pull Request](https://github.com/nsjsv/Bennu/pulls).

### A note on AI-assisted contributions

If the code in your PR is primarily AI-generated, or heavily modified with AI assistance, add `[AI]` to the title:

```text
[AI] Fix file search refresh issue
```

When AI was used only for minor wording, research, or troubleshooting help, no tag is needed.

## License

This project is licensed under [GPL-3.0-or-later](LICENSE).

## Acknowledgements

Thanks to the [LinuxDo](https://linux.do/) community for discussion and feedback.

File and folder icons come from [Material Icon Theme](https://github.com/material-extensions/vscode-material-icon-theme) (MIT, see [its license](crates/bennu-theme/assets/icons/material/LICENSE.md)). Interface icons, and the monochrome file icons you can switch to in Settings, come from [Lucide](https://lucide.dev/) (ISC, see [its license](crates/bennu-theme/assets/icons/lucide/LICENSE.md)).
