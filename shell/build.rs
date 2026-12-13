use std::env;
use std::fs;
use std::path::Path;

const CORE_ICONS: &[&str] = &[
    "rustx-terminal.svg",
    "rustx-store.svg",
    "rustx-notepad.svg",
    "rustx-files.svg",
    "rustx-archive.svg",
    "rustx-monitor.svg",
    "rustx-video.svg",
    "rustx-photo.svg",
    "rustx-audio.svg",
    "rustx-documents.svg",
    "rustx-shot.svg",
    "rustx-calc.svg",
    "rustx-trash.svg",
    "rustx-trash-full.svg",
    "preferences-system.svg",
    "rustx-logo.svg",
    "rustx-launcher.svg",
    "sys-appearance.svg",
    "sys-display.svg",
    "sys-about.svg",
    "application-x-executable.svg",
];

fn main() {
    let icons_dir = fs::canonicalize("../icons").expect("../icons directory missing");
    println!("cargo:rerun-if-changed={}", icons_dir.display());

    let out_dir = env::var("OUT_DIR").unwrap();
    let dest = Path::new(&out_dir).join("embedded_shell_icons.rs");

    let mut code = String::from(
        "pub fn get_embedded_shell_icon(stem: &str) -> Option<&'static [u8]> {\n    match stem {\n",
    );
    for file in CORE_ICONS {
        let p = icons_dir.join(file);
        assert!(p.is_file(), "Missing core shell icon {}", p.display());
        let stem = Path::new(file).file_stem().and_then(|s| s.to_str()).unwrap();
        let abs = p.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
        code.push_str(&format!("        {:?} => Some(include_bytes!(\"{}\")),\n", stem, abs));
    }
    code.push_str("        _ => None,\n    }\n}\n");

    fs::write(dest, code).expect("write embedded_shell_icons.rs failed");
}
