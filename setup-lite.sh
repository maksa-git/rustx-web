#!/usr/bin/env bash
set -e

# Shortcut to the master installer
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
bash "${SCRIPT_DIR}/install.sh" "$@"
