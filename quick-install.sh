#!/usr/bin/env bash
set -e

# ==============================================================================
# Headless Gaming Lite: Universal 1-Line Remote Installer from GitHub
# Usage:
#   curl -sSL -H "Authorization: token <PAT>" \
#     https://raw.githubusercontent.com/maksa-git/headless-gaming-lite/main/quick-install.sh | bash -s -- [xfce|icewm|lxqt|kde]
# ==============================================================================

if [ "$(id -u)" -ne 0 ]; then
    echo "[-] Error: This installation script must be run as root."
    exit 1
fi

FLAVOR="${1:-xfce}"
GITHUB_TOKEN="${GITHUB_TOKEN:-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}"
REPO="maksa-git/headless-gaming-lite"
BRANCH="main"

echo "==> [1/3] Ensuring curl, tar, and ca-certificates..."
if ! command -v curl &>/dev/null || ! command -v tar &>/dev/null; then
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -y && apt-get install -y curl tar ca-certificates
fi

TMP_DIR=$(mktemp -d /tmp/hlpkg-XXXXXX)
echo "==> [2/3] Fetching Headless Gaming Lite (${FLAVOR}) from GitHub..."

AUTH_HEADER=()
if [ -n "$GITHUB_TOKEN" ]; then
    AUTH_HEADER=(-H "Authorization: token ${GITHUB_TOKEN}")
fi

# Download repo tarball from GitHub
curl -fsSL "${AUTH_HEADER[@]}" "https://api.github.com/repos/${REPO}/tarball/${BRANCH}" -o "${TMP_DIR}/repo.tar.gz"

echo "==> [3/3] Extracting and running installer..."
tar -xzf "${TMP_DIR}/repo.tar.gz" --strip-components=1 -C "${TMP_DIR}"
bash "${TMP_DIR}/install.sh" "${FLAVOR}"

rm -rf "${TMP_DIR}"
