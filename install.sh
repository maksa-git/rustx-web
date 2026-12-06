#!/usr/bin/env bash
# ==============================================================================
# Headless Gaming Lite - Installer
# Browser-Only Headless Linux Desktop for Unprivileged LXC & Containers
# Editions: XFCE4 | GNOME 48 | KDE Plasma 6
# ==============================================================================
set -e

RED='\033[0;31m'
GREEN='\033[0;32m'
BLUE='\033[0;34m'
CYAN='\033[0;36m'
BOLD='\033[1m'
NC='\033[0m'

if [ "$(id -u)" -ne 0 ]; then
    echo -e "${RED}[ERROR] This installer must be run as root.${NC}"
    exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

echo -e "${BLUE}==============================================================${NC}"
echo -e "${BOLD}${CYAN}  Headless Gaming Lite — Browser-Only Linux Desktop${NC}"
echo -e "${BLUE}==============================================================${NC}"
echo -e "  Zero GPU passthrough • Unprivileged LXC ready • Port ${GREEN}8080${NC}"
echo -e "${BLUE}--------------------------------------------------------------${NC}"

FLAVOR="${1:-}"

if [ -z "$FLAVOR" ]; then
    if [ -t 0 ]; then
        echo -e "${BOLD}Choose your desktop:${NC}"
        echo -e "  ${GREEN}1)${NC} ${BOLD}XFCE4${NC}       — Classic lightweight desktop (~135 MB RAM) [Default]"
        echo -e "  ${GREEN}2)${NC} ${BOLD}GNOME 48${NC}    — Minimal GNOME Shell, software GL (~320 MB RAM)"
        echo -e "  ${GREEN}3)${NC} ${BOLD}KDE Plasma${NC}  — Minimal Plasma 6 + KWin, no compositing (~580 MB RAM)"
        echo ""
        read -r -p "Enter choice [1-3] (default 1): " CHOICE
        case "$CHOICE" in
            2|gnome)      FLAVOR="gnome" ;;
            3|kde|plasma) FLAVOR="kde" ;;
            *)            FLAVOR="xfce" ;;
        esac
    else
        FLAVOR="xfce"
    fi
fi

case "$FLAVOR" in
    xfce|xfce4)
        echo -e "${GREEN}[*] Installing XFCE4 Edition...${NC}"
        bash "${SCRIPT_DIR}/lite-xfce/install.sh"
        ;;
    gnome)
        echo -e "${GREEN}[*] Installing GNOME 48 Edition...${NC}"
        bash "${SCRIPT_DIR}/lite-gnome/install.sh"
        ;;
    kde|plasma)
        echo -e "${GREEN}[*] Installing KDE Plasma 6 Edition...${NC}"
        bash "${SCRIPT_DIR}/lite-kde/install.sh"
        ;;
    *)
        echo -e "${RED}[ERROR] Unknown flavor '${FLAVOR}'. Available: xfce, gnome, kde${NC}"
        exit 1
        ;;
esac
