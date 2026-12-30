# Installing Bennu

[中文](install.zh-CN.md)

Prebuilt packages are available for x86_64 only. This page covers installing, updating and switching to release candidates on each distribution, then setup after installing and uninstalling.

## Releases and release candidates

- **Releases** are what most people should use.
- **Release candidates** have versions like `0.6.2-rc.1` and get new features and fixes first. When the last release candidate has been out for a week without new regressions, it becomes the release unchanged. Please report problems in [Issues](https://github.com/nsjsv/Bennu/issues).

The release candidate channels move on to each release as well, so they never fall behind.

| Distribution | Release | Release candidate | Automatic updates |
|---|---|---|---|
| Arch Linux | AUR `bennu-bin` | AUR `bennu-preview-bin` | Yes |
| Debian / Ubuntu | apt repository `stable` | apt repository `preview` | Yes |
| NixOS | flake branch `stable` | flake branch `preview` | Yes |
| Fedora | rpm from the Releases page | rpm from the release marked Pre-release | No, download each version |
| Others | tarball, or build from source | same | No |

## Arch Linux

Release:

```bash
paru -S bennu-bin
```

Release candidates:

```bash
paru -S bennu-preview-bin
```

With yay, use `yay` instead of `paru`. `paru -Syu` keeps it up to date from then on. Installing either package makes pacman replace the other, so switching channels means installing the other package.

> Migrating from the old package `file-manager-bin`: install `bennu-bin` and pacman offers to remove the old one. On first
> launch, `~/.local/share/file-manager` and `~/.config/file-manager` move to `bennu/` with tabs, preferences and history intact.

## Debian / Ubuntu

Requires Ubuntu 24.04 or newer, or Debian 13 or newer.

Release:

```bash
sudo wget -O /etc/apt/sources.list.d/bennu.sources https://nsjsv.github.io/Bennu/apt/stable/bennu.sources
sudo apt update && sudo apt install bennu
```

Release candidates: use `apt/preview/` instead of `apt/stable/` in the first command:

```bash
sudo wget -O /etc/apt/sources.list.d/bennu.sources https://nsjsv.github.io/Bennu/apt/preview/bennu.sources
sudo apt update && sudo apt install bennu
```

- **Updating**: `sudo apt update && sudo apt upgrade`, or your desktop's software updater.
- **Switching channels**: run the first command again with the other address (it overwrites the same file), then `sudo apt update && sudo apt upgrade`. apt does not downgrade, so after switching back to releases the installed release candidate stays until the next release replaces it.
- **Signing**: both repositories are signed with the key embedded in `bennu.sources`, fingerprint `ED75 2A8E 4E4E 0763 3792 44FB 3B26 9B18 D8BA 114E`.
- **Added the repository before December 7, 2026?** Its address has changed; run the first command above once more.
- **Without the repository**: download the `.deb` from [Releases](https://github.com/nsjsv/Bennu/releases) and run `sudo apt install ./bennu_*_amd64.deb`. It will not update itself; Bennu can tell you when a new version is out (Settings → About).

## NixOS

The repository is a flake. Add it to your system flake and register the package, its user services and its D-Bus activation:

```nix
# flake.nix
inputs.bennu.url = "github:nsjsv/Bennu/stable";   # release candidates: github:nsjsv/Bennu/preview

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

- `stable` always points at the latest release, `preview` at the latest release candidate or release. A branch only moves once the new version is built and cached on bennu.cachix.org, so with the two `nix.settings` lines an update is a download, not a local build.
- **Updating**: `nix flake update bennu`, then `sudo nixos-rebuild switch`.
- **Switching channels**: change the branch in `inputs.bennu.url` and update.
- **Trying it without installing**: `nix run github:nsjsv/Bennu/stable` (or `preview`).

## Fedora

There is no rpm repository yet, so each version has to be downloaded from [Releases](https://github.com/nsjsv/Bennu/releases): the release is the one marked Latest, release candidates are marked Pre-release.

```bash
sudo dnf install ./bennu-*.rpm
```

To update, download the new rpm and run the same command. Bennu can tell you when a new version is out (Settings → About).

On openSUSE you can try the same rpm (`sudo zypper install ./bennu-*.rpm`). Its dependencies use Fedora's package names, so it may not install there; if it doesn't, please open an issue.

## Other distributions

The tarball `bennu-<version>-x86_64.tar.xz` on [Releases](https://github.com/nsjsv/Bennu/releases) holds the complete `/usr` tree (the AUR packages are made from it). You can extract it and run `usr/bin/bennu` from there to try Bennu. If it does not start, or you want the background services such as indexed search and the file chooser, [build from source](../README.md#building-from-source).

## After installing

### Optional software

The prebuilt packages do not pull these in. Install what the features you want need:

| Feature | Arch | Debian / Ubuntu | Fedora |
|---|---|---|---|
| PDF preview | `poppler` | `poppler-utils` | `poppler-utils` |
| Office document preview | `libreoffice` and `poppler` | `libreoffice` and `poppler-utils` | `libreoffice` and `poppler-utils` |
| Audio and video preview | `ffmpeg` | `ffmpeg` | `ffmpeg` |
| Video thumbnails | `ffmpegthumbnailer` | `ffmpegthumbnailer` | `ffmpegthumbnailer` |
| zip, 7z and rar preview and extraction | `7zip` | `7zip` | `7zip` |
| Network locations, phones, cameras, opening as administrator | `gvfs` plus `gvfs-smb`, `gvfs-mtp` and so on | `gvfs-backends`, `gvfs-fuse` | `gvfs`, `gvfs-fuse` plus `gvfs-smb`, `gvfs-mtp` and so on |
| Remembering network passwords | `libsecret` | `libsecret-tools` | `libsecret` |
| USB drives and other storage devices | `udisks2` | `udisks2` | `udisks2` |
| Git status of files | `git` | `git` | `git` |

### Indexed search

The packages ship the search service `bennu-search.service` but do not enable it. Once enabled, it keeps an index of Home and your custom locations in the background:

```bash
systemctl --user enable --now bennu-search.service
```

### Default file manager

```bash
xdg-mime default bennu.desktop inode/directory
```

Folders opened through `xdg-open`, which most applications use, then open in Bennu. For "Show in folder" in browsers, global keys, and the search in KDE and GNOME, see [Bennu on your desktop](desktops.md).

### File chooser

The Open and Save dialogs of browsers, Flatpak apps and others can use Bennu's window too. It is not turned on by installing; see [File chooser](filechooser-portal.md) (in Chinese).

## Uninstalling

| Distribution | Command |
|---|---|
| Arch Linux | `paru -R bennu-bin` (or `bennu-preview-bin`) |
| Debian / Ubuntu | `sudo apt remove bennu`, then `sudo rm /etc/apt/sources.list.d/bennu.sources` to remove the repository |
| NixOS | remove it from your configuration, then `sudo nixos-rebuild switch` |
| Fedora | `sudo dnf remove bennu` |

Uninstalling keeps your settings and data. If you no longer need them, delete `~/.config/bennu`, `~/.local/share/bennu` and `~/.cache/bennu`.

## Getting help

Please open an issue in [Issues](https://github.com/nsjsv/Bennu/issues), or join the [Telegram group](https://t.me/bennu_chat).
