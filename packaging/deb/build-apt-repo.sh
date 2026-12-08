#!/usr/bin/env bash
# Build one flat apt repository of the Bennu site on GitHub Pages:
#
#   <site-dir>/apt/<suite>/   the .deb, Packages, InRelease and bennu.sources
#
# stable carries the latest release, preview the latest release candidate or
# release. Users point apt at https://nsjsv.github.io/Bennu/apt/<suite>/
# (bennu.sources), so the release pages list only the packages and SHA256SUMS.
# The .deb is copied next to the index: apt fetches packages relative to the
# repository URI, and a repository that carries its own packages stays
# consistent when a deployment fails.
#
# Usage: build-apt-repo.sh <stable|preview> <deb> <site-dir>
# The armored signing key comes in APT_SIGNING_KEY.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SOURCES_TEMPLATE="${REPO_ROOT}/packaging/deb/bennu.sources.in"

if [[ $# -ne 3 ]]; then
    echo "usage: $0 <stable|preview> <deb> <site-dir>" >&2
    exit 1
fi
suite="$1"
deb="$(realpath "$2")"
site="$3"
case "${suite}" in
    stable | preview) ;;
    *)
        echo "::error::unknown apt suite ${suite}" >&2
        exit 1
        ;;
esac
if [[ -z "${APT_SIGNING_KEY:-}" ]]; then
    echo "::error::APT_SIGNING_KEY secret is required to sign the apt repository" >&2
    exit 1
fi

GNUPGHOME="$(mktemp -d)"
export GNUPGHOME
trap 'rm -rf "${GNUPGHOME}"' EXIT
gpg --batch --quiet --import <<<"${APT_SIGNING_KEY}"

repository="${site}/apt/${suite}"
mkdir -p "${repository}"
cp "${deb}" "${repository}/"
sed "s|@SUITE@|${suite}|g" "${SOURCES_TEMPLATE}" > "${repository}/bennu.sources"

cd "${repository}"
apt-ftparchive packages . > Packages
# Written outside the directory so the Release file does not list itself.
apt-ftparchive \
    -o APT::FTPArchive::Release::Origin=Bennu \
    -o APT::FTPArchive::Release::Label=Bennu \
    release . > "${GNUPGHOME}/Release"
gpg --batch --yes --clearsign --output InRelease "${GNUPGHOME}/Release"

# Users trust only the key embedded in bennu.sources. A signing secret that
# does not match it would make every user's apt update fail, so the release
# stops here instead.
sed -n '/BEGIN PGP PUBLIC KEY BLOCK/,/END PGP PUBLIC KEY BLOCK/{s/^ //;s/^\.$//;p}' bennu.sources \
    | gpg --dearmor > "${GNUPGHOME}/trusted.gpg"
gpgv --keyring "${GNUPGHOME}/trusted.gpg" InRelease
