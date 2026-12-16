# Contributing to rustx-web

Thank you for contributing to `rustx-web`.

See [ARCHITECTURE.md](ARCHITECTURE.md) for the Control Panel, session streaming, and bundled app architecture.

## Core Design Principles

1. **Mouse-First Desktop:** Every action across `rustx-shell`, bundled apps, and `web-client/` must remain accessible via clicks, drags, and menus. Do not add global key grabs, browser keyboard lock calls, or touch-mode handlers (enforced by CI).
2. **Minimal Footprint:** Avoid GTK, Qt, Electron, or heavy runtime dependencies inside the desktop stack. Shared XRandR, canvas, theme, icon, and widget code belongs in `common/` (`rustx-common`). Keep X11 rendering instant without compositor animations.
3. **Warning-Free Workspace:** All changes must compile cleanly under `RUSTFLAGS="-D warnings" cargo check --workspace --bins` and pass `cargo test --workspace`.

## Building & Testing Locally

Install system headers on Debian/Ubuntu (`libturbojpeg0-dev`) and run the same checks as [`.github/workflows/ci.yml`](.github/workflows/ci.yml):

```bash
RUSTFLAGS="-D warnings" cargo check --workspace --bins
cargo test --workspace
bash -n install.sh arch-install.sh pve-install.sh rustx rustx-update
python3 -m json.tool catalog.json >/dev/null
cmp -s catalog.json docs/catalog.json
```

For static `musl` PIE release binaries (`x86_64` or `aarch64`), see [`.github/workflows/release.yml`](.github/workflows/release.yml).

## Adding Store Apps

1. Add the app entry to [`catalog.json`](catalog.json) with multi-distro package mappings where applicable.
2. Sync to `docs/catalog.json` (`cp catalog.json docs/catalog.json`).
3. Add a compact SVG/PNG icon to `icons/` and `docs/icons/`, repack `icons.tar.gz` (`tar -czf icons.tar.gz -C icons .`), and rebuild `bin/rustx-store` when publishing binaries.
