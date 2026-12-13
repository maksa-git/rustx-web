use std::{env, fs, path::PathBuf};

fn main() {
    let path = "../web-client/m3e-tokens.css";
    println!("cargo:rerun-if-changed={path}");
    let css = fs::read_to_string(path).expect("read Material 3 Expressive tokens");
    let dark = css.split_once('}').expect("read default token block").0;
    let mut tokens = String::new();
    for line in dark.lines().map(str::trim) {
        let Some((name, value)) = line.split_once(':') else { continue };
        let name = name.replace('-', "_").to_ascii_uppercase();
        let value = value.trim().trim_end_matches(';');
        if let (Some(role), Some(hex)) = (name.strip_prefix("__M3E_SYS_COLOR_"), value.strip_prefix('#')) {
            assert!(hex.len() == 6 && u32::from_str_radix(hex, 16).is_ok(), "invalid color for {role}");
            tokens.push_str(&format!("pub const {role}: u32 = 0x{hex};\n"));
        } else if let (Some(shape), Some(px)) = (name.strip_prefix("__M3E_SHAPE_"), value.strip_suffix("px")) {
            assert!(px.parse::<i32>().is_ok(), "invalid radius for {shape}");
            tokens.push_str(&format!("pub const SHAPE_{shape}: i32 = {px};\n"));
        }
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    fs::write(out.join("m3e_tokens.rs"), tokens).expect("write native theme tokens");
}
