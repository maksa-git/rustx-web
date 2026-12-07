use std::env;
use std::fs;
use std::path::Path;

fn main() {
    let icons_dir = fs::canonicalize("../icons").expect("../icons directory missing");
    println!("cargo:rerun-if-changed={}", icons_dir.display());

    let mut entries = Vec::new();
    for entry in fs::read_dir(&icons_dir).expect("read ../icons failed").flatten() {
        let p = entry.path();
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
        if ext != "svg" && ext != "png" {
            continue;
        }
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let is_svg = ext == "svg";
        entries.push((stem, is_svg, p));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    let out_dir = env::var("OUT_DIR").unwrap();
    let dest = Path::new(&out_dir).join("embedded_icons.rs");

    let mut code = String::from(
        "pub fn get_embedded_icon(name: &str) -> Option<(bool, &'static [u8])> {\n    let stem = name.strip_suffix(\".svg\").or_else(|| name.strip_suffix(\".png\")).unwrap_or(name);\n    match stem {\n",
    );
    for (stem, is_svg, abs_path) in &entries {
        let path_str = abs_path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
        code.push_str(&format!(
            "        {:?} => Some(({}, include_bytes!(\"{}\"))),\n",
            stem, is_svg, path_str
        ));
    }
    code.push_str("        _ => None,\n    }\n}\n");

    fs::write(dest, code).expect("write embedded_icons.rs failed");
}
