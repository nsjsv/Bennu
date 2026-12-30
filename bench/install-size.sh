#!/usr/bin/env bash
# 在干净的 Arch（只有 base）上装每一家要多带多少包、下载多大、装好多大。每家两档：
# - 只装它：pacman 自己会带进来的必需依赖；
# - 装全：再加上图片、视频、PDF 缩略图，压缩包，网络共享和手机要用的那些可选包。
# 只问 pacman 要清单，不真的装。Bennu 不在官方源里：依赖照它的 AUR 包，自己那份从发布页下载来量。
# 用法：bench/install-size.sh 输出目录 Bennu版本    （BENCH_MIRRORS 同 run.sh）
set -euo pipefail
if [ "${1:-}" != --inside ]; then
    out=$(realpath "$1")
    # 每家一个容器，互不相干，一起跑。
    for program in bennu dolphin nautilus thunar nemo; do
        docker run --rm -v "$(realpath "$0")":/install-size.sh:ro -v "$out":/out -e BENCH_MIRRORS \
            archlinux:latest bash /install-size.sh --inside "$program" "$2" &
    done
    wait
    { printf 'program\tset\tpackages\tdownload_mib\tinstalled_mib\n'; sort "$out"/*.row; } > "$out/install-size.tsv"
    rm "$out"/*.row
    cat "$out/install-size.tsv"
    exit
fi

export LANG=C
program=$2 version=$3 download=0 installed=0
for mirror in ${BENCH_MIRRORS:-https://geo.mirror.pkgbuild.com}; do
    echo "Server = $mirror/\$repo/os/\$arch"
done > /etc/pacman.d/mirrorlist
pacman -Sy --noconfirm > /dev/null

# 网络共享和手机：GTK 三家和 Bennu 走 gvfs，Dolphin 走 kio-extras。
gvfs=(gvfs gvfs-smb gvfs-mtp)
case $program in
    bennu)
        alone=(acl alsa-lib dav1d fontconfig glib2 libjpeg-turbo libnotify libxcb libxkbcommon libxkbcommon-x11 ttf-font wayland xdg-utils)
        extras=(ffmpeg ffmpegthumbnailer poppler 7zip udisks2 libsecret "${gvfs[@]}")
        curl -fsSL -o /tmp/bennu.tar.xz "https://github.com/nsjsv/Bennu/releases/download/v$version/bennu-$version-x86_64.tar.xz"
        mkdir /tmp/bennu && tar -xJf /tmp/bennu.tar.xz -C /tmp/bennu
        download=$(stat -c %s /tmp/bennu.tar.xz)
        installed=$(du -sb /tmp/bennu | cut -f1)
        ;;
    dolphin)
        alone=(dolphin)
        extras=(kio-extras ffmpegthumbs kdegraphics-thumbnailers kimageformats qt6-imageformats ark)
        ;;
    nautilus)
        alone=(nautilus)
        extras=(sushi ffmpegthumbnailer "${gvfs[@]}")
        ;;
    thunar)
        alone=(thunar)
        extras=(tumbler ffmpegthumbnailer poppler-glib thunar-volman thunar-archive-plugin file-roller "${gvfs[@]}")
        ;;
    nemo)
        alone=(nemo)
        extras=(ffmpegthumbnailer nemo-fileroller "${gvfs[@]}")
        ;;
esac

row() {
    local set=$1 list=/out/$program-$1.packages
    shift
    pacman -S --needed --noconfirm --print --print-format '%n %v' "$@" | grep -E '^[^ :]+ [^ ]+$' | sort > "$list"
    # 和本来就有的（Bennu 自己那份）加在一起。
    pacman -Si $(cut -d' ' -f1 "$list") | awk -v program="$program" -v set="$set" -v download="$download" -v installed="$installed" '
        function mib(value, unit) { return unit == "KiB" ? value / 1024 : unit == "GiB" ? value * 1024 : unit == "B" ? value / 1048576 : value }
        BEGIN { packages = (installed > 0); down = download / 1048576; inst = installed / 1048576 }
        /^Name/ { packages++ }
        /^Download Size/ { down += mib($4, $5) }
        /^Installed Size/ { inst += mib($4, $5) }
        END { printf "%s\t%s\t%d\t%.0f\t%.0f\n", program, set, packages, down, inst }' > "/out/$program-$set.row"
}
row alone "${alone[@]}"
row full "${alone[@]}" "${extras[@]}"
