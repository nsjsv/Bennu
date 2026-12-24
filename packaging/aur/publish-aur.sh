#!/usr/bin/env bash
# 把一个 AUR 包更新到这次发的版本，由发布流程调用（SSH 密钥、known_hosts 已经设好）。
# bennu-bin 只跟正式版；bennu-preview-bin 跟测试版，出了正式版也跟上，用测试版的人不会落后。
#
# 用法：publish-aur.sh <包名> <版本号，如 0.6.2 或 0.6.2-rc.1> <tar.xz 的 SHA-256>
set -euo pipefail

pkgname="$1"
tag="$2"
sha256="$3"

# pacman 的版本号里不能有横线：0.6.2-rc.1 写成 0.6.2rc1，它排在 0.6.2 前面。
pkgver="${tag/-rc./rc}"
case "${pkgname}" in
    bennu-bin) pkgdesc='Bennu — Linux desktop file manager written in Rust and Iced' ;;
    bennu-preview-bin) pkgdesc='Bennu — Linux desktop file manager written in Rust and Iced (preview releases)' ;;
    *)
        echo "::error::unknown AUR package ${pkgname}" >&2
        exit 2
        ;;
esac

# 模板原样公开在 AUR 上，里面不写注释，要说明的写在这里：
# - 关掉 strip 和 debug：发布的程序已经去过符号，makepkg 再处理时 gdb-add-index 每个文件都报错；
# - 两个包都提供 file-manager 又和它冲突：装一个，pacman 就换掉另一个。
template="$(dirname "${BASH_SOURCE[0]}")/PKGBUILD.in"
workdir="$(mktemp -d)"
chmod 755 "${workdir}"
repo="${workdir}/${pkgname}"
# 还没有这个包时 AUR 给一个空仓库，推上去就建好了。
git clone "ssh://aur@aur.archlinux.org/${pkgname}.git" "${repo}"

sed \
    -e "s|@PKGNAME@|${pkgname}|g" \
    -e "s|@PKGVER@|${pkgver}|g" \
    -e "s|@TAG@|${tag}|g" \
    -e "s|@PKGDESC@|${pkgdesc}|g" \
    -e "s|@SHA256_X86_64@|${sha256}|g" \
    "${template}" > "${repo}/PKGBUILD"

if grep -Eq '@[A-Z0-9_]+@' "${repo}/PKGBUILD"; then
    echo "::error::AUR PKGBUILD still contains template placeholders" >&2
    exit 1
fi

# makepkg 不肯用 root 跑。
if ! id -u aurbuild >/dev/null 2>&1; then
    useradd -m aurbuild
fi
srcinfo_dir="$(mktemp -d)"
chown aurbuild "${srcinfo_dir}"
install -Dm644 -o aurbuild "${repo}/PKGBUILD" "${srcinfo_dir}/PKGBUILD"
runuser -u aurbuild -- bash -c 'cd "$1" && makepkg --printsrcinfo' bash "${srcinfo_dir}" \
    > "${repo}/.SRCINFO"

git -C "${repo}" config user.name "${AUR_COMMIT_NAME:-github-actions[bot]}"
git -C "${repo}" config user.email "${AUR_COMMIT_EMAIL:-github-actions[bot]@users.noreply.github.com}"
git -C "${repo}" add PKGBUILD .SRCINFO
if git -C "${repo}" diff --cached --quiet; then
    echo "${pkgname} is already up to date."
else
    git -C "${repo}" commit -m "Update to ${pkgver}"
    # AUR 只收 master；新包的空仓库没有上游分支，写明推到哪。
    git -C "${repo}" push origin HEAD:master
fi
