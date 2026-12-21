#!/usr/bin/env bash
set -euo pipefail

# Apply Compose settings once. Subsequent starts must preserve changes made
# through the setup wizard and the Control Panel in this container.
config=/var/lib/rustx-web/config.conf
export -n AUTH_PASSWORD
[[ -r "$config" ]] || { echo "Missing or unreadable $config" >&2; exit 1; }
if ! grep -qx '# Docker initialized' "$config"; then
    if ! [[ "$MODE" =~ ^(setup|desktop|portal)$ && "$RESOLUTION" =~ ^[1-9][0-9]{2,3}x[1-9][0-9]{2,3}$ &&
            "$HTTP_PORT" =~ ^[1-9][0-9]{0,4}$ && "$FPS_TARGET" =~ ^[1-9][0-9]{1,2}$ && "$JPEG_QUALITY" =~ ^[1-9][0-9]$ ]] ||
            (( HTTP_PORT > 65535 || FPS_TARGET < 15 || FPS_TARGET > 120 || JPEG_QUALITY < 40 || JPEG_QUALITY > 95 ||
               ${RESOLUTION%x*} > 3840 || ${RESOLUTION#*x} > 2160 )); then
        echo "Invalid rustx-web container configuration" >&2
        exit 1
    fi
    temp="$(mktemp "${config}.XXXXXX")"
    trap 'rm -f "$temp"' EXIT
    sed -E '/^(MODE|HTTP_PORT|RESOLUTION|FPS_TARGET|JPEG_QUALITY)=/d' "$config" > "$temp"
    if [[ -n "${AUTH_PASSWORD_FILE:-}" ]]; then
        [[ -z "${AUTH_PASSWORD:-}" ]] || { echo "Choose one password source" >&2; exit 1; }
        AUTH_PASSWORD="$(cat -- "$AUTH_PASSWORD_FILE")"
        [[ -n "$AUTH_PASSWORD" ]] || { echo "Empty password file" >&2; exit 1; }
    fi
    if [[ -n "${AUTH_PASSWORD:-}" ]]; then
        hash="$(printf '%s' "$AUTH_PASSWORD" | /usr/local/bin/rustx-web-daemon --hash-password)"
        sed -i '/^AUTH_PASSWORD=/d' "$temp"
        printf 'AUTH_PASSWORD="%s"\n' "$hash" >> "$temp"
    fi
    printf '\nMODE=%s\nHTTP_PORT=%s\nRESOLUTION=%s\nFPS_TARGET=%s\nJPEG_QUALITY=%s\n# Docker initialized\n' \
        "$MODE" "$HTTP_PORT" "$RESOLUTION" "$FPS_TARGET" "$JPEG_QUALITY" >> "$temp"
    mv -fT "$temp" "$config"
    trap - EXIT
fi
unset AUTH_PASSWORD AUTH_PASSWORD_FILE
exec /usr/local/bin/rustx-web-session
