#!/usr/bin/env bash
set -e

# ==============================================================================
# Headless Gaming Lite: Universal 1-Line Bootstrap Installer
# Usage:
#   curl -fsSL http://192.168.1.41:8000/setup.sh | bash
#   curl -fsSL http://192.168.1.41:8000/setup.sh | bash -s -- xfce
#   curl -fsSL http://192.168.1.41:8000/setup.sh | bash -s -- icewm
#   curl -fsSL http://192.168.1.41:8000/setup.sh | bash -s -- lxqt
#   curl -fsSL http://192.168.1.41:8000/setup.sh | bash -s -- kde
# ==============================================================================

if [ "$(id -u)" -ne 0 ]; then
    echo "[-] Error: This installation script must be run as root."
    exit 1
fi

FLAVOR="${1:-xfce}"
case "$FLAVOR" in
    icewm)
        PKG="dist-lite-icewm.tar.gz"
        ;;
    lxqt)
        PKG="dist-lite-lxqt.tar.gz"
        ;;
    kde|plasma)
        PKG="dist-lite-kde.tar.gz"
        ;;
    xfce|*)
        PKG="dist-lite-xfce.tar.gz"
        ;;
esac

SERVER_URL="${SERVER_URL:-http://192.168.1.41:8000}"
TMP_DIR=$(mktemp -d /tmp/hlpkg-XXXXXX)

echo "==> [1/3] Ensuring network tools are available..."
if ! command -v curl &>/dev/null && ! command -v wget &>/dev/null; then
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -y && apt-get install -y curl
fi

echo "==> [2/3] Downloading Headless Gaming Lite (${FLAVOR}) from ${SERVER_URL}..."
if command -v curl &>/dev/null; then
    curl -fsSL "${SERVER_URL}/${PKG}" -o "${TMP_DIR}/pkg.tar.gz"
else
    wget -q "${SERVER_URL}/${PKG}" -O "${TMP_DIR}/pkg.tar.gz"
fi

echo "==> [3/3] Extracting and running installer..."
tar -xzf "${TMP_DIR}/pkg.tar.gz" -C "${TMP_DIR}"
bash "${TMP_DIR}/install.sh"

rm -rf "${TMP_DIR}"
