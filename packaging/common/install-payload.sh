#!/usr/bin/env bash
# Single source of truth for the release payload layout.
# Shared by the Arch tar.xz job, the deb job and the rpm job so the
# file list can never drift between package formats.
#
# Usage: install-payload.sh <payload-dir> <app-binary> <daemon-binary> <decoder-binary> <confine-binary>
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

if [[ $# -ne 5 ]]; then
    echo "usage: $0 <payload-dir> <app-binary> <daemon-binary> <decoder-binary> <confine-binary>" >&2
    exit 1
fi

PAYLOAD_DIR="$1"
APP_BINARY="$2"
DAEMON_BINARY="$3"
DECODER_BINARY="$4"
CONFINE_BINARY="$5"

APP_NAME=bennu
DAEMON_BINARY_NAME=bennu-searchd
# 受限解码进程：主程序和文件选择窗口解不可信的文件都交给它，按 <prefix>/lib/bennu/ 找。
DECODER_BINARY_NAME=bennu-decoder
# 外部工具（ffmpeg、poppler、LibreOffice、7z、git）的受限启动器，同样按 <prefix>/lib/bennu/ 找。
CONFINE_BINARY_NAME=bennu-confine
METAINFO_FILE=io.github.nsjsv.Bennu.metainfo.xml
ACTIVATION_SERVICE_FILE=io.github.nsjsv.Bennu.service
# 桌面自己的搜索框来问时总线起的服务，和两家桌面各自认它的登记文件。
SEARCH_BUS_SERVICE_FILE=io.github.nsjsv.Bennu.Search.service
# 文件选择窗口：主程序带 --file-chooser-service 起的另一个进程，没有自己的程序文件。
PORTAL_BUS_SERVICE_FILE=org.freedesktop.impl.portal.desktop.bennu.service
PORTAL_SYSTEMD_UNIT_FILE=bennu-portal.service
PORTAL_DECLARATION_FILE=bennu.portal

install -Dm755 "${APP_BINARY}" "${PAYLOAD_DIR}/usr/bin/${APP_NAME}"
install -Dm755 "${DAEMON_BINARY}" "${PAYLOAD_DIR}/usr/lib/${APP_NAME}/${DAEMON_BINARY_NAME}"
install -Dm755 "${DECODER_BINARY}" "${PAYLOAD_DIR}/usr/lib/${APP_NAME}/${DECODER_BINARY_NAME}"
install -Dm755 "${CONFINE_BINARY}" "${PAYLOAD_DIR}/usr/lib/${APP_NAME}/${CONFINE_BINARY_NAME}"
install -Dm644 "${REPO_ROOT}/packaging/linux/bennu-search.service" \
    "${PAYLOAD_DIR}/usr/lib/systemd/user/bennu-search.service"
install -Dm644 "${REPO_ROOT}/LICENSE" \
    "${PAYLOAD_DIR}/usr/share/licenses/${APP_NAME}/LICENSE"
# 内置图标的许可证：文件、文件夹图标（Material Icon Theme，MIT），界面图标和单色文件图标（Lucide，ISC），
# LocalSend 验证用的图标（Material Icons，Apache 2.0）。
install -Dm644 "${REPO_ROOT}/crates/bennu-theme/assets/icons/material/LICENSE.md" \
    "${PAYLOAD_DIR}/usr/share/licenses/${APP_NAME}/LICENSE-material-icon-theme.md"
install -Dm644 "${REPO_ROOT}/crates/bennu-theme/assets/icons/lucide/LICENSE.md" \
    "${PAYLOAD_DIR}/usr/share/licenses/${APP_NAME}/LICENSE-lucide.md"
install -Dm644 "${REPO_ROOT}/crates/bennu-theme/assets/icons/verification/LICENSE.md" \
    "${PAYLOAD_DIR}/usr/share/licenses/${APP_NAME}/LICENSE-material-icons.md"
install -Dm644 "${REPO_ROOT}/packaging/linux/bennu.desktop" \
    "${PAYLOAD_DIR}/usr/share/applications/${APP_NAME}.desktop"
# 不进程序列表，只给别的程序的「打开方式」用。
install -Dm644 "${REPO_ROOT}/packaging/linux/bennu-markdown.desktop" \
    "${PAYLOAD_DIR}/usr/share/applications/${APP_NAME}-markdown.desktop"
# 软件商店里的介绍和截图。
install -Dm644 "${REPO_ROOT}/packaging/linux/${METAINFO_FILE}" \
    "${PAYLOAD_DIR}/usr/share/metainfo/${METAINFO_FILE}"
install -Dm644 "${REPO_ROOT}/packaging/linux/icons/hicolor/512x512/apps/bennu.png" \
    "${PAYLOAD_DIR}/usr/share/icons/hicolor/512x512/apps/${APP_NAME}.png"
install -Dm644 "${REPO_ROOT}/packaging/matugen/bennu-colors.toml" \
    "${PAYLOAD_DIR}/usr/share/${APP_NAME}/matugen/bennu-colors.toml"
install -Dm644 "${REPO_ROOT}/packaging/matugen/README.md" \
    "${PAYLOAD_DIR}/usr/share/doc/${APP_NAME}/matugen.md"
install -Dm644 "${REPO_ROOT}/packaging/linux/${ACTIVATION_SERVICE_FILE}" \
    "${PAYLOAD_DIR}/usr/share/dbus-1/services/${ACTIVATION_SERVICE_FILE}"
install -Dm644 "${REPO_ROOT}/packaging/linux/${SEARCH_BUS_SERVICE_FILE}" \
    "${PAYLOAD_DIR}/usr/share/dbus-1/services/${SEARCH_BUS_SERVICE_FILE}"
install -Dm644 "${REPO_ROOT}/packaging/linux/bennu-krunner.desktop" \
    "${PAYLOAD_DIR}/usr/share/krunner/dbusplugins/${APP_NAME}.desktop"
install -Dm644 "${REPO_ROOT}/packaging/linux/bennu-search-provider.ini" \
    "${PAYLOAD_DIR}/usr/share/gnome-shell/search-providers/${APP_NAME}-search-provider.ini"
# 常驻 unit：Type=dbus，经 D-Bus activation（SystemdService 关联）拉起后随会话常驻。
install -Dm644 "${REPO_ROOT}/packaging/linux/${PORTAL_SYSTEMD_UNIT_FILE}" \
    "${PAYLOAD_DIR}/usr/lib/systemd/user/${PORTAL_SYSTEMD_UNIT_FILE}"
install -Dm644 "${REPO_ROOT}/packaging/linux/${PORTAL_BUS_SERVICE_FILE}" \
    "${PAYLOAD_DIR}/usr/share/dbus-1/services/${PORTAL_BUS_SERVICE_FILE}"
# 不写 UseIn：仅当用户在 portals.conf 显式选择 bennu 时才接管 FileChooser。
install -Dm644 "${REPO_ROOT}/packaging/linux/${PORTAL_DECLARATION_FILE}" \
    "${PAYLOAD_DIR}/usr/share/xdg-desktop-portal/portals/${PORTAL_DECLARATION_FILE}"

test -x "${PAYLOAD_DIR}/usr/bin/${APP_NAME}"
test -x "${PAYLOAD_DIR}/usr/lib/${APP_NAME}/${DAEMON_BINARY_NAME}"
test -x "${PAYLOAD_DIR}/usr/lib/${APP_NAME}/${DECODER_BINARY_NAME}"
test -x "${PAYLOAD_DIR}/usr/lib/${APP_NAME}/${CONFINE_BINARY_NAME}"
test -f "${PAYLOAD_DIR}/usr/lib/systemd/user/bennu-search.service"
test -f "${PAYLOAD_DIR}/usr/share/licenses/${APP_NAME}/LICENSE"
test -f "${PAYLOAD_DIR}/usr/share/licenses/${APP_NAME}/LICENSE-material-icon-theme.md"
test -f "${PAYLOAD_DIR}/usr/share/licenses/${APP_NAME}/LICENSE-lucide.md"
test -f "${PAYLOAD_DIR}/usr/share/licenses/${APP_NAME}/LICENSE-material-icons.md"
test -f "${PAYLOAD_DIR}/usr/share/applications/${APP_NAME}.desktop"
test -f "${PAYLOAD_DIR}/usr/share/metainfo/${METAINFO_FILE}"
test -f "${PAYLOAD_DIR}/usr/share/icons/hicolor/512x512/apps/${APP_NAME}.png"
test -f "${PAYLOAD_DIR}/usr/share/${APP_NAME}/matugen/bennu-colors.toml"
test -f "${PAYLOAD_DIR}/usr/share/doc/${APP_NAME}/matugen.md"
test -f "${PAYLOAD_DIR}/usr/share/dbus-1/services/${ACTIVATION_SERVICE_FILE}"
test -f "${PAYLOAD_DIR}/usr/share/dbus-1/services/${SEARCH_BUS_SERVICE_FILE}"
test -f "${PAYLOAD_DIR}/usr/share/krunner/dbusplugins/${APP_NAME}.desktop"
test -f "${PAYLOAD_DIR}/usr/share/gnome-shell/search-providers/${APP_NAME}-search-provider.ini"
test -f "${PAYLOAD_DIR}/usr/lib/systemd/user/${PORTAL_SYSTEMD_UNIT_FILE}"
test -f "${PAYLOAD_DIR}/usr/share/dbus-1/services/${PORTAL_BUS_SERVICE_FILE}"
test -f "${PAYLOAD_DIR}/usr/share/xdg-desktop-portal/portals/${PORTAL_DECLARATION_FILE}"
