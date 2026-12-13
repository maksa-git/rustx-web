# Contributing to rustx-web

Thank you for contributing to `rustx-web`!

See [RustX application architecture](ARCHITECTURE.md) for the desktop-to-browser flow and the bundled app entry points.

## Core Design Principles

1. **Mouse-First Desktop (`Zero Key Combos`, Zero Touch Mode):** Every action across `rustx-wm`, `rustx-shell`, `rustx-store`, `rustx-terminal`, and `web-client/` must remain directly accessible via mouse clicks, edge/corner drags, and context menus. Do not add global key grabs, browser `keyboard.lock`, or touch-mode handlers.
2. **Minimal Footprint & Zero Bloat:** Avoid GTK, Qt, Electron, or heavy runtime dependencies inside the desktop stack. Shared XRandR, icon scaling, notification socket, and software canvas code belongs in `common/` (`rustx-common`).
3. **Warning-Free Workspace:** All changes must compile cleanly under `RUSTFLAGS="-D warnings" cargo check --workspace --bins` and pass `cargo test --workspace`.

## Building & Testing Locally

Install system headers on Debian/Ubuntu (`libturbojpeg0-dev`) and run:

```bash
RUSTFLAGS="-D warnings" cargo check --workspace --bins
cargo test --workspace
bash -n install.sh pve-install.sh rustx-update
python3 -m json.tool catalog.json >/dev/null
cmp -s catalog.json docs/catalog.json
```

For static `musl` PIE release binaries (`x86_64` or `aarch64`), follow [.github/workflows/release.yml](.github/workflows/release.yml).

## Adding Store Apps

1. Update [`catalog.json`](catalog.json) with multi-distro package mappings where applicable.
2. Sync to `docs/catalog.json` (`cp catalog.json docs/catalog.json`).
3. If the app ships an icon, place the compact SVG/PNG in `icons/` and verify zero missing icons cleanly via [`store/src/icons.rs`](store/src/icons.rs).
