#!/usr/bin/env bash
# Offline, unprivileged packaging checks. No package manager or host service calls.
set -euo pipefail
cd "$(dirname "$0")/.."
scripts=(install.sh arch-install.sh pve-install.sh rustx rustx-update docker-entrypoint.sh scripts/package.sh tests/packaging.sh)
for script in "${scripts[@]}"; do bash -n "$script"; done
shellcheck -S warning "${scripts[@]}"
for script in install.sh arch-install.sh pve-install.sh rustx rustx-update; do
    "./$script" --help >/dev/null
done

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
reject() {
    if "$@" >"$tmp/output" 2>&1; then
        echo "Unexpected success: $*" >&2
        exit 1
    fi
}

sha256sum --quiet -c SHA256SUMS

# Keep default service installs on the fixed Store and updater helpers.
grep -Fq 'NOPASSWD: /usr/local/bin/rustx-store --privileged' install.sh
grep -Fq 'NOPASSWD: /usr/local/bin/rustx-update --apply' install.sh
grep -Fq 'NOPASSWD: /usr/bin/systemctl reboot, /sbin/reboot, /usr/sbin/reboot' install.sh
python3 - <<'PY'
import json
from pathlib import Path
import subprocess
import tarfile

metadata = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--locked", "--no-deps", "--format-version=1"]))
bins = sorted(t["name"] for p in metadata["packages"] for t in p["targets"] if "bin" in t["kind"])
assert bins == sorted(subprocess.check_output(["./rustx-update", "--list"], text=True).splitlines())
assert bins == sorted(p.name for p in Path("bin").glob("rustx-*"))
icons = {p.name: p.read_bytes() for p in Path("icons").iterdir()}
with tarfile.open("icons.tar.gz") as archive:
    assert icons == {Path(m.name).name: archive.extractfile(m).read() for m in archive if m.isfile()}
icons.pop("ATTRIBUTION.md")
assert icons == {p.name: p.read_bytes() for p in Path("docs/icons").iterdir()}
PY

if [[ "$(uname -m)" == x86_64 ]]; then
    ./rustx-update --verify .
    mkdir "$tmp/bundle"
    cp -r bin SHA256SUMS rustx rustx-update icons.tar.gz "$tmp/bundle/"
    printf 'truncated' > "$tmp/bundle/bin/rustx-shell"
    reject ./rustx-update --verify "$tmp/bundle"
    grep -q 'checksum: bin/rustx-shell' "$tmp/output"
    reject env RUSTX_BIN_DIR="$tmp/bundle/bin" ./rustx-update --verify "$tmp/bundle"
    grep -q 'Invalid x86_64 ELF' "$tmp/output"
    cp bin/rustx-shell "$tmp/bundle/bin/"
    ln -s rustx-shell "$tmp/bundle/bin/link"
    tar czf "$tmp/bundle/icons.tar.gz" -C "$tmp/bundle/bin" link
    (cd "$tmp/bundle" && sha256sum bin/rustx-* icons.tar.gz > SHA256SUMS)
    reject ./rustx-update --verify "$tmp/bundle"
    grep -q 'Invalid archive' "$tmp/output"

    # Serve only one pinned revision. An unpinned or unexpected request fails.
    mkdir "$tmp/mock"
    cat > "$tmp/mock/curl" <<'MOCK'
#!/usr/bin/env bash
set -eu
[[ "$*" != *test-token* && -z "${GITHUB_TOKEN:-}" ]] || exit 1
while [[ "$1" != https:* ]]; do shift; done
case "$1" in
    https://api.github.com/repos/test/repo/commits/branch) echo "$REV" ;;
    https://raw.githubusercontent.com/test/repo/"$REV"/*)
        [[ "$2" == -o ]]
        cp "${1#*"$REV"/}" "$3"
        if [[ -n "${BAD_SCRIPT:-}" && "$1" == */rustx ]]; then echo '<html>' > "$3"; fi ;;
    *) exit 1 ;;
esac
MOCK
    chmod +x "$tmp/mock/curl"
    (
        export PATH="$tmp/mock:$PATH" RUSTX_REPO=test/repo RUSTX_BRANCH=branch GITHUB_TOKEN=test-token
        export REV=0123456789abcdef0123456789abcdef01234567
        ./rustx-update --verify
        reject env BAD_SCRIPT=1 ./rustx-update --verify
        grep -q 'Invalid rustx' "$tmp/output"
    )
fi

export XDG_RUNTIME_DIR="$tmp"
reject ./rustx --port $'8080\nMODE=setup'
reject ./rustx --fps 999
reject ./rustx --quality 0
reject ./rustx --res 000x900
reject ./rustx --password-file /dev/null
reject ./install.sh --port
reject ./pve-install.sh --unknown

(
    export RUSTX_PVE_LIB_ONLY=1
    # shellcheck disable=SC1091
    source ./pve-install.sh
    valid_ipv4 192.168.0.1
    reject valid_ipv4 256.1.2.3
    reject valid_ipv4 1.1.1.01
    NET_MODE=static STATIC_CIDR=10.0.0.1/24 GATEWAY_IP=10.0.0.254 VLAN_TAG=17
    [[ "$(build_net0_string)" == "name=eth0,bridge=vmbr0,ip=10.0.0.1/24,gw=10.0.0.254,tag=17" ]]
)

# Exercise first boot and restart without writing to the system config.
sed -e "s|^config=.*|config=$tmp/config.conf|" \
    -e 's|^exec /usr/local/bin/rustx-web-session$|test -z "${AUTH_PASSWORD+x}${AUTH_PASSWORD_FILE+x}"|' \
    docker-entrypoint.sh > "$tmp/entry"
echo 'MODE="setup"' > "$tmp/config.conf"
export MODE=portal HTTP_PORT=8080 RESOLUTION=1920x1080 FPS_TARGET=60 JPEG_QUALITY=78
reject env HTTP_PORT=65536 bash "$tmp/entry"
reject env FPS_TARGET=0 bash "$tmp/entry"
reject env AUTH_PASSWORD_FILE=/dev/null bash "$tmp/entry"
grep -qx 'MODE="setup"' "$tmp/config.conf"
bash "$tmp/entry"
grep -qx 'MODE=portal' "$tmp/config.conf"
[[ "$(stat -c %a "$tmp/config.conf")" == 600 ]]
sed -i 's/MODE=portal/MODE=desktop/' "$tmp/config.conf"
bash "$tmp/entry"
grep -qx 'MODE=desktop' "$tmp/config.conf"

if [[ -n "${RUSTX_TEST_DAEMON:-}" ]]; then
    sed -i "s|/usr/local/bin/rustx-web-daemon|$RUSTX_TEST_DAEMON|" "$tmp/entry"
    printf '%s\n' 'test password " $variable' > "$tmp/secret"
    printf 'MODE=setup\nAUTH_PASSWORD=""\n' > "$tmp/config.conf"
    AUTH_PASSWORD_FILE="$tmp/secret" bash "$tmp/entry"
    python3 - "$tmp" <<'PY'
import hashlib
from pathlib import Path
import sys

directory = Path(sys.argv[1])
secret = (directory / "secret").read_bytes().rstrip(b"\n")
config = (directory / "config.conf").read_bytes()
assert secret not in config
record, = [line.split(b"=", 1)[1].strip(b'"') for line in config.splitlines() if line.startswith(b"AUTH_PASSWORD=")]
algorithm, rounds, salt, digest = record.split(b":")
assert algorithm == b"pbkdf2-sha256" and int(rounds) == 600000
assert hashlib.pbkdf2_hmac("sha256", secret, salt, int(rounds)).hex() == digest.decode()
PY
fi
echo "Packaging checks passed"
