#!/usr/bin/env bash
set -euo pipefail

# Find server address dynamically or default to origin host
SERVER_HOST="${SERVER_HOST:-192.168.1.41}"
SERVER_PORT="${SERVER_PORT:-8000}"
SERVER_URL="http://${SERVER_HOST}:${SERVER_PORT}"

echo "=========================================================="
echo "  🚀 Bootstrapping headless-gaming from ${SERVER_URL}"
echo "=========================================================="

# Ensure curl and tar are installed
if ! command -v curl &>/dev/null || ! command -v tar &>/dev/null; then
    echo "Installing initial curl & tar..."
    apt-get update -y && apt-get install -y curl tar
fi

mkdir -p /opt/headless-gaming
# Stop old daemon if running so tar can overwrite cleanly
systemctl stop headless-gaming headless-xfce headless-xorg headless-desktop sunshine 2>/dev/null || true
echo "Downloading pre-compiled release package..."
curl -fsSL "${SERVER_URL}/dist.tar.gz" | tar -xz --overwrite -C /opt/headless-gaming

cd /opt/headless-gaming
chmod +x install.sh scripts/* bin/headless-gaming-daemon 2>/dev/null || true
./install.sh
