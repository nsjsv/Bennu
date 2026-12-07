#!/usr/bin/env bash
# Turn the release asset directory into a flat apt repository. The GitHub
# release itself is the repository: users point apt at
# releases/latest/download/ (bennu.sources), so Packages and InRelease sit
# next to the .deb, and "latest" never reaches a pre-release.
#
# Usage: build-apt-repo.sh <release-asset-dir>
# The armored signing key comes in APT_SIGNING_KEY.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SOURCES_FILE="${REPO_ROOT}/packaging/deb/bennu.sources"

if [[ $# -ne 1 ]]; then
    echo "usage: $0 <release-asset-dir>" >&2
    exit 1
fi
if [[ -z "${APT_SIGNING_KEY:-}" ]]; then
    echo "::error::APT_SIGNING_KEY secret is required to sign the apt repository" >&2
    exit 1
fi

GNUPGHOME="$(mktemp -d)"
export GNUPGHOME
trap 'rm -rf "${GNUPGHOME}"' EXIT
gpg --batch --quiet --import <<<"${APT_SIGNING_KEY}"

cd "$1"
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
sed -n '/BEGIN PGP PUBLIC KEY BLOCK/,/END PGP PUBLIC KEY BLOCK/{s/^ //;s/^\.$//;p}' "${SOURCES_FILE}" \
    | gpg --dearmor > "${GNUPGHOME}/trusted.gpg"
gpgv --keyring "${GNUPGHOME}/trusted.gpg" InRelease

cp "${SOURCES_FILE}" .
