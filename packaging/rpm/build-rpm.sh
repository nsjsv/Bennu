#!/usr/bin/env bash
# Build the Fedora .rpm inside a Fedora container.
# Library dependencies are generated automatically by rpmbuild from the
# binary sonames; the spec only pins runtime commands and weak suggests.
#
# Usage: build-rpm.sh <semver>   (x.y.z, or x.y.z-rc.N for a test build;
#                                 run from anywhere; repo root is derived)
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

if [[ $# -ne 1 ]] || ! [[ "$1" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?$ ]]; then
    echo "usage: $0 <x.y.z | x.y.z-rc.N>" >&2
    exit 1
fi
SEMVER="$1"
# rpm sorts "~" before anything (and does not allow "-" in Version), so
# 0.7.0~rc.1 comes before 0.7.0.
RPM_VERSION="${SEMVER/-/\~}"

APP_NAME=bennu

cd "${REPO_ROOT}"

require_matching_cargo_version() {
    local package_name="$1"
    local package_version
    package_version="$(cargo pkgid -p "${package_name}")"
    package_version="${package_version##*#}"
    if [[ "${package_version}" == "${package_version#*@}" ]]; then
        package_version="${package_version##*@}"
    fi
    if [[ "${package_version}" != "${SEMVER}" ]]; then
        echo "::error::${package_name} version ${package_version} does not match release ${SEMVER}" >&2
        exit 1
    fi
}

install_build_dependencies() {
    dnf install -y --setopt=install_weak_deps=False \
        gcc \
        curl \
        ca-certificates \
        file \
        pkgconf-pkg-config \
        rpm-build \
        libacl-devel \
        alsa-lib-devel \
        libdav1d-devel \
        fontconfig-devel \
        glib2-devel \
        libjpeg-turbo-devel \
        libnotify-devel \
        libxkbcommon-devel \
        wayland-devel
}

install_rust_toolchain() {
    if ! command -v cargo >/dev/null 2>&1; then
        curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
            | sh -s -- -y --profile minimal --default-toolchain stable
        export PATH="${HOME}/.cargo/bin:${PATH}"
    fi
}

install_build_dependencies
install_rust_toolchain
require_matching_cargo_version app-ui
require_matching_cargo_version file-search-daemon

target_dir="${CARGO_TARGET_DIR:-${REPO_ROOT}/target}"
CARGO_TARGET_DIR="${target_dir}" cargo build --release --locked -p app-ui -p file-search-daemon -p portal-backend -p bennu-confine
# 解码进程单独构建：和主程序同一条命令会合并 image 的特性，主程序又链上 dav1d 等解码器。
CARGO_TARGET_DIR="${target_dir}" cargo build --release --locked -p bennu-decoder

dist_dir="${REPO_ROOT}/dist"
mkdir -p "${dist_dir}"

spec_path="${dist_dir}/bennu.spec"
sed \
    -e "s|@RPM_VERSION@|${RPM_VERSION}|g" \
    -e "s|@PAYLOAD_SCRIPT@|${REPO_ROOT}/packaging/common/install-payload.sh|g" \
    -e "s|@APP_BINARY@|${target_dir}/release/app-ui|g" \
    -e "s|@DAEMON_BINARY@|${target_dir}/release/bennu-searchd|g" \
    -e "s|@PORTAL_BINARY@|${target_dir}/release/bennu-portal|g" \
    -e "s|@DECODER_BINARY@|${target_dir}/release/bennu-decoder|g" \
    -e "s|@CONFINE_BINARY@|${target_dir}/release/bennu-confine|g" \
    "${REPO_ROOT}/packaging/rpm/bennu.spec.in" > "${spec_path}"

rpmbuild --quiet -bb \
    --define "_topdir $(mktemp -d)" \
    --define "_rpmdir ${dist_dir}" \
    --define "_buildrootdir ${dist_dir}/rpm-buildroot" \
    "${spec_path}"

rm -rf "${dist_dir}/rpm-buildroot"
built_rpm="$(compgen -G "${dist_dir}/x86_64/${APP_NAME}-${RPM_VERSION}-1.*.rpm")"
# GitHub turns "~" in release asset names into ".", so the file is renamed
# that way here and keeps the name SHA256SUMS lists.
rpm_file="${built_rpm//\~/.}"
if [[ "${rpm_file}" != "${built_rpm}" ]]; then
    mv "${built_rpm}" "${rpm_file}"
fi

echo "built: ${dist_dir}/x86_64/"
