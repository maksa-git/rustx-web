# Security Policy

## Supported Versions

Security fixes land on `master`. Source, checked-in x86_64 binaries and tagged ARM64 releases can differ. Build from reviewed source to get changes that have not yet shipped in the binary bundles. Rebuild container images to update them.

## Existing installations

Earlier installers assigned predictable Linux passwords, added broad group memberships and granted unrestricted sudo. **An update does not revoke those privileges.** Before making a deployment reachable:

1. Keep a separate administrative session open. Check `sudo -l -U desk`, `id desk` and `passwd -S desk` (substitute your service account).
2. For a dedicated service user, lock its password with `sudo passwd -l desk`. Review `/etc/sudoers.d/desk` and `/etc/sudoers.d/rustx-web` with `visudo`, remove unnecessary grants and groups, and restart the service. Default new installs write only scoped rules for `rustx-store --privileged`, `rustx-update --apply` and container reboot; replace legacy `NOPASSWD:ALL` entries with those rules to keep browser Store, update and reboot actions working. Rotate any shared Proxmox guest root password separately. Locking a password leaves SSH keys and active sessions intact.
3. Review earlier host changes to `/etc/X11/Xwrapper.config`, `/etc/systemd/journald.conf.d/99-rustx-lowmem.conf`, Postfix and any `rustx-zram.service`. Restore your own host policy as needed.
4. Set a unique browser password and restrict access to every published port. A browser session with `--allow-sudo` has full root privileges inside its machine or container.

## Security Design Notes

- **Access model:** RustX is a single-user desktop. Anyone with access to the Control Panel can launch commands as the service user. Keep passwordless deployments, including initial setup, on a trusted network. Use a dedicated hostname: browser cookies are shared across ports.
- **Privilege model:** The Linux service account has a locked login password and, by default, only scoped passwordless sudo rules: `rustx-store --privileged`, `rustx-update --apply`, and container reboot. The Store helper reads bounded JSON from stdin, validates app IDs against the embedded catalog and package names, and performs package operations without exposing a general root shell. `--allow-sudo` intentionally grants the service account full root access.
- **Passwords:** The source-built Control Panel and Docker bootstrap write salted PBKDF2-HMAC-SHA-256 records (600,000 iterations). Existing plaintext and `sha256:` configurations remain readable. The Linux installer and CLI retain `sha256:` support for earlier binaries. Set a new password in **Login settings** after upgrading the daemon. Keep files private and prefer `--password-file` or a mounted Docker secret over arguments and environment variables.
- **Distribution:** HTTPS and SHA-256 checks detect incomplete or mismatched payloads. The checksums come from the same repository or release as the files; they provide no independent publisher authentication. Treat the installer, updater, repository overrides and local binary directory as privileged code. Review and pin the checkout before installation.
- **Sessions:** Login issues a random 256-bit token in an HttpOnly, SameSite=Lax cookie. HTTPS adds Secure. The daemon accepts the cookie or an `Authorization: Bearer` header. URL tokens are unsupported. Login sessions expire after 24 hours or on daemon restart. The oldest session is invalidated when a 129th is issued. Logout closes that session's streams; a password change disconnects all previous streams.
- **Login limits:** The daemon tracks up to 1,024 peer IPs, with ten attempts per minute per peer and a reset on success. Reverse-proxied users share the proxy's address. The daemon ignores forwarded IP headers.
- **Built-in TLS (`rustls`):** Set both `TLS_CERT` and `TLS_KEY` in `/etc/rustx-web/config.conf` to serve HTTPS and WSS. The `rustx --tls` launcher generates a self-signed certificate. Use HTTPS outside an isolated environment.
- **File API:** `/api/files*` uses `FILES_ROOT` (default: the service user's home directory). Use a dedicated transfer directory to limit visible files. The file browser hides dotfiles, but hiding entries is not access control. All apps and desktops run under the same OS account.
- **Chromium/Electron sandboxing:** Store catalog entries with `desktop_fix` can add `--no-sandbox` to launch commands and system desktop entries. This workaround for restricted containers also applies on other hosts. Review the affected launchers before browsing untrusted content, especially when the desktop account has unrestricted sudo (`--allow-sudo`).

## Reporting a Vulnerability

Please avoid opening public issues with unpatched exploits. Open a private GitHub Security Advisory on `maksa-git/rustx-web` with reproduction steps and affected component details.
