#!/usr/bin/env bash
# Package only the expected executables from a native musl build directory.
set -euo pipefail
if (( $# != 2 )); then
    echo "Usage: bash scripts/package.sh BUILD_DIR OUTPUT_DIR" >&2
    exit 1
fi
root="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p "$2"
stage="$(mktemp -d "$2/.bundle.XXXXXX")"
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/bin"
while read -r binary; do
    install -m 755 "$1/$binary" "$stage/bin/"
    headers="$(readelf -lW "$stage/bin/$binary")"
    if grep -w INTERP <<< "$headers"; then
        echo "Unexpected dynamic loader: $binary" >&2
        exit 1
    fi
done < <("$root/rustx-update" --list)
RUSTX_BIN_DIR="$stage/bin" "$root/rustx-update" --verify "$root"
[[ "$("$stage/bin/rustx-calc" --eval '2+2')" == 4 ]]
name="rustx-web-linux-$(uname -m)-musl.tar.gz"
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 \
    -czf "$stage/$name" -C "$stage/bin" .
mv -fT "$stage/$name" "$2/$name"
echo "$2/$name"
