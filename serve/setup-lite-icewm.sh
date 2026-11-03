#!/usr/bin/env bash
set -e

# ==============================================================================
# Headless Gaming Lite (Modern IceWM): Bootstrap 1-Liner Script
# ==============================================================================

if [ "$(id -u)" -ne 0 ]; then
    echo "[-] Error: This installation script must be run as root."
    exit 1
fi

SERVER_URL="${SERVER_URL:-http://192.168.1.41:8000}"
TMP_DIR=$(mktemp -d /tmp/headless-lite-icewm-XXXXXX)

echo "==> Downloading Headless Gaming Lite (Modern IceWM) package from ${SERVER_URL}..."
if command -v curl &>/dev/null; then
    curl -fsSL "${SERVER_URL}/dist-lite-icewm.tar.gz" -o "${TMP_DIR}/dist-lite-icewm.tar.gz"
elif command -v wget &>/dev/null; then
    wget -q "${SERVER_URL}/dist-lite-icewm.tar.gz" -O "${TMP_DIR}/dist-lite-icewm.tar.gz"
else
    apt-get update && apt-get install -y curl
    curl -fsSL "${SERVER_URL}/dist-lite-icewm.tar.gz" -o "${TMP_DIR}/dist-lite-icewm.tar.gz"
fi

echo "==> Extracting package..."
tar -xzf "${TMP_DIR}/dist-lite-icewm.tar.gz" -C "${TMP_DIR}"

echo "==> Running installer..."
bash "${TMP_DIR}/install.sh"

rm -rf "${TMP_DIR}"
