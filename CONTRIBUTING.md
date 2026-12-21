# Contributing to rustx-web

Thank you for contributing to `rustx-web`.

See [ARCHITECTURE.md](ARCHITECTURE.md) for the Control Panel, session streaming, and bundled app architecture.

## Core Design Principles

1. **Mouse-First Desktop:** Every action across `rustx-shell`, bundled apps, and `web-client/` must remain accessible via clicks, drags, and menus. Do not add global key grabs, browser keyboard lock calls, or touch-mode handlers (enforced by CI).
2. **Minimal Footprint:** Avoid GTK, Qt, Electron, or heavy runtime dependencies inside the desktop stack. Shared XRandR, canvas, theme, icon, and widget code belongs in `common/` (`rustx-common`). Keep X11 rendering instant without compositor animations.
3. **Warning-Free Workspace:** All changes must compile cleanly under `RUSTFLAGS="-D warnings" cargo check --workspace --bins` and pass `cargo test --workspace`.

## Building & Testing Locally

On Debian/Ubuntu install `libturbojpeg0-dev`, `python3`, `xvfb`, `xauth`, `ffmpeg` and `shellcheck`. The shared library tests use FFmpeg for real image and video decoding and a private display for clipboard ownership. See [CI](.github/workflows/ci.yml) for the individual feature checks.

```bash
RUSTFLAGS="-D warnings" cargo check --locked --workspace --bins
cargo test --locked --workspace
xvfb-run -a cargo test --locked -p rustx-common --features gfx private_display_clipboard_roundtrip -- --ignored
bash tests/packaging.sh
docker compose config -q
python3 -m json.tool catalog.json >/dev/null
cmp -s catalog.json docs/catalog.json
```

## Packaging and releases

- `./rustx-update --list` defines the installed executables. `bash tests/packaging.sh` checks Cargo metadata, the checked-in bundle, icon copies, malformed input and first-run settings without starting services.
- `docker build --target bundle --output type=local,dest=dist .` builds the native static suite. Run `bash scripts/package.sh dist target/packages` to verify and archive it with GNU tar and `readelf`. The script checks the native ELF headers and runs a calculator smoke test. The explicit binary directory bypasses the checked-in binary checksums; use only trusted builds.
- To publish a refreshed **x86_64** checkout bundle, copy the verified x86_64 outputs into `bin/` and run `sha256sum bin/rustx-* icons.tar.gz > SHA256SUMS`. Repeat the checks after changing any binary or the icon archive.
- [Release CI](.github/workflows/release.yml) builds and smoke-tests on both native architectures. Pushing a `v*` tag publishes both archives, the icon archive, catalog and their release `SHA256SUMS` in one job. Keep the checkout manifest separate: it lists individual executables.

## Adding Store Apps

1. Add the app entry to [`catalog.json`](catalog.json) with multi-distro package mappings where applicable.
2. Sync to `docs/catalog.json` (`cp catalog.json docs/catalog.json`).
3. Add a compact SVG/PNG icon to `icons/` and `docs/icons/`, repack `icons.tar.gz` (`tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -czf icons.tar.gz -C icons .`), and refresh `SHA256SUMS`. Rebuild `bin/rustx-store` when publishing binaries.
