#!/usr/bin/env bash
# ==============================================================================
# Headless Gaming Lite - Master Installer
# Ultra-Low Latency Headless Linux Desktop for Unprivileged LXC & Containers
# Pure Browser Access (Port 8080) • Zero GPU Passthrough • Zero /dev/uinput
# ==============================================================================
set -e

RED='\033[0;31m'
GREEN='\033[0;32m'
BLUE='\033[0;34m'
YELLOW='\033[1;33m'
CYAN='\033[0;36m'
BOLD='\033[1m'
NC='\033[0m'

if [ "$(id -u)" -ne 0 ]; then
    echo -e "${RED}[ERROR] This installer must be run as root.${NC}"
    exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

echo -e "${BLUE}====================================================================${NC}"
echo -e "${BOLD}${CYAN}   🚀 Headless Gaming Lite Series - Multi-Desktop Installer         ${NC}"
echo -e "${CYAN}   Pure Browser Streaming (60 FPS TurboJPEG) • Unprivileged LXC Ready ${NC}"
echo -e "${BLUE}====================================================================${NC}"
echo -e "   Zero GPU passthrough required • Zero /dev/uinput • Zero Sunshine/Moonlight"
echo -e "   Access your full Linux desktop in any web browser at: ${GREEN}http://<IP>:8080${NC}"
echo -e "${BLUE}--------------------------------------------------------------------${NC}"

FLAVOR="${1:-}"

if [ -z "$FLAVOR" ]; then
    if [ -t 0 ]; then
        echo -e "${BOLD}Select your preferred desktop environment:${NC}"
        echo -e "  ${GREEN}1)${NC} ${BOLD}XFCE4${NC}       - Full classic desktop with panel & apps (~120MB RAM) [Default]"
        echo -e "  ${GREEN}2)${NC} ${BOLD}IceWM${NC}       - Ultra-lightweight Nordic-Dark theme + Rofi search (~35MB RAM)"
        echo -e "  ${GREEN}3)${NC} ${BOLD}LXQt${NC}        - Clean modern Qt desktop + Openbox & Papirus icons (~85MB RAM)"
        echo -e "  ${GREEN}4)${NC} ${BOLD}KDE Plasma${NC}  - Minimal KDE Plasma 6 + KWin window manager (~250MB RAM)"
        echo ""
        read -r -p "Enter choice [1-4] (default 1): " CHOICE
        case "$CHOICE" in
            2|icewm) FLAVOR="icewm" ;;
            3|lxqt)  FLAVOR="lxqt" ;;
            4|kde)   FLAVOR="kde" ;;
            *)       FLAVOR="xfce" ;;
        esac
    else
        FLAVOR="xfce"
    fi
fi

case "$FLAVOR" in
    xfce|xfce4)
        echo -e "${GREEN}[*] Launching XFCE4 Edition Installer...${NC}"
        bash "${SCRIPT_DIR}/lite-xfce/install.sh"
        ;;
    icewm)
        echo -e "${GREEN}[*] Launching IceWM Edition Installer...${NC}"
        bash "${SCRIPT_DIR}/lite-icewm/install.sh"
        ;;
    lxqt)
        echo -e "${GREEN}[*] Launching LXQt Edition Installer...${NC}"
        bash "${SCRIPT_DIR}/lite-lxqt/install.sh"
        ;;
    kde|plasma)
        echo -e "${GREEN}[*] Launching KDE Plasma Edition Installer...${NC}"
        bash "${SCRIPT_DIR}/lite-kde/install.sh"
        ;;
    *)
        echo -e "${RED}[ERROR] Unknown flavor '${FLAVOR}'. Available flavors: xfce, icewm, lxqt, kde${NC}"
        exit 1
        ;;
esac
