# rustx-web Roadmap

## 1. Default Desktop Apps (Pure Rust)
- **`rustx-notepad`**: Lightweight pure-Rust text/code editor (tabs or single-file fast editing, open/save, search, Obsidian Glass UI).
- **`rustx-files`**: Pure-Rust file manager.
- **`rustx-archive`**: Archive manager (`7z`, `zip`, `rar`, and more) with a Rust UI/app layer and full integration into `rustx-files`. Do **not** reimplement archive formats from scratch; use existing proven libraries underneath (e.g. libarchive, 7-Zip/p7zip, unrar, or Rust crates like `zip`/`sevenz-rust`, whichever fits best). Rational work only.
- **`rustx-monitor`**: Pure-Rust system monitor for CPU, RAM, storage, and processes.
- **`rustx-video`**: Lightweight video player with a Rust UI/app layer. Do **not** rewrite decoders in Rust; use existing battle-tested libraries underneath (e.g. libmpv or FFmpeg bindings, whichever fits the project best).
- **`rustx-photo`**: Lightweight image viewer with a Rust UI/app layer. Use existing libraries for decoding (e.g. FFmpeg/libavcodec, libheif, or the `image` crate, whichever fits best) rather than reimplementing formats.
- **`rustx-audio`**: Lightweight audio player with a Rust UI/app layer. Use existing libraries for decoding/playback (e.g. libmpv, FFmpeg, or Symphonia, whichever fits best) rather than reimplementing codecs.
- **Shared Media Library *(optional)***: A shared `rustx-media` crate (or extending `rustx-common`) for common decoding, playback, and UI helpers if needed.
- **App Store Additions**: Add **OpenCode** to `rustx-store` (`catalog.json` + icon).
- **Later**: Additional core DE utilities as needed.

## 2. Stream Defaults & Simplified Web Client
- Enable **Crisp mode**, **Smart filter** (WebGL1 deband/deblock), and **Auto-Fit** by default and immediately on connect.
- Remove the browser HUD overlay/menu toggles for Crisp mode, Smart filter, and Auto-Fit.

## 3. `rustx-settings` Sliders
- Replace the discrete scaling presets in `rustx-settings` with a continuous **Display Scale slider** (low → high).
- Replace the discrete resolution/quality presets with **Resolution / Quality sliders**.

## 4. Bug Fixes & Polish
- Fix any bugs encountered across the shell, WM, daemon, or apps during implementation, then do a final visual and performance polish pass.
