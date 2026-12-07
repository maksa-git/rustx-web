# Security Policy

## Supported Versions

Only the latest release on the `master` branch receives security updates. You can update an existing container deployment in-place using `rustx-update`.

## Security Design Notes

- **Optional Portal Authentication:** Setting `AUTH_PASSWORD` enables HMAC/SHA-256 session tokens and constant-time password comparison in `rustx-web-daemon`.
- **Built-in TLS (`rustls`):** Pass `--tls <cert.pem> <key.pem>` (or set `TLS_CERT` / `TLS_KEY` in `/etc/rustx-web/config.conf`) to serve HTTPS and WSS natively.
- **Sandboxed File API:** `/api/files*` resolves paths canonically inside `/home/desk` and rejects path traversal outside the user directory.
- **LXC Chromium/Electron Sandboxing:** Chromium/Electron wrappers apply `--no-sandbox` solely for unprivileged container compatibility when namespace creation is restricted.

## Reporting a Vulnerability

Please avoid opening public issues with unpatched exploits. Open a private GitHub Security Advisory on `maksa-git/rustx-web` with reproduction steps and affected component details.
