#!/usr/bin/env bash
# Arch/CachyOS on-demand install. Only elevate the provisioning step.
set -euo pipefail

case "${1:-}" in
    -h|--help) echo "Usage: arch-install.sh [--start]"; exit 0 ;;
    --start|"") ;;
    *) echo "Usage: arch-install.sh [--start]" >&2; exit 1 ;;
esac
(( $# <= 1 )) || exit 1
command -v pacman >/dev/null || { echo "This installer requires pacman." >&2; exit 1; }
if [[ "${1:-}" == --start && $EUID == 0 ]]; then
    echo "Run --start as a regular user with sudo access." >&2
    exit 1
fi

sudo_cmd=()
if (( EUID != 0 )); then
    sudo_cmd=(sudo "--preserve-env=RUSTX_REPO,RUSTX_BRANCH,GITHUB_TOKEN,RUSTX_BIN_DIR")
fi
if [[ -n "${BASH_SOURCE[0]:-}" && -f "${BASH_SOURCE[0]}" ]]; then
    installer="$(dirname "${BASH_SOURCE[0]}")/install.sh"
fi
if [[ ! -f "${installer:-}" ]]; then
    tmp="$(mktemp -d)"
    trap 'rm -rf "$tmp"' EXIT
    installer="$tmp/install.sh"
    curl -q -fsSL --proto '=https' --max-time 60 \
        "https://raw.githubusercontent.com/${RUSTX_REPO:-maksa-git/rustx-web}/${RUSTX_BRANCH:-master}/install.sh" \
        -o "$installer"
fi
"${sudo_cmd[@]}" bash "$installer" --cli-only
if [[ "${1:-}" == --start ]]; then
    /usr/local/bin/rustx
fi
