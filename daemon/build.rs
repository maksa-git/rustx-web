fn main() {
    use std::hash::{DefaultHasher, Hasher};

    let mut version = DefaultHasher::new();
    for asset in [
        "../web-client/index.html",
        "../web-client/style.css",
        "../web-client/adwaita-tokens.css",
        "../web-client/springs.js",
        "../web-client/player.js",
        "../web-client/favicon.svg",
        "../web-client/portal.html",
        "../web-client/portal.css",
        "../web-client/portal.js",
        "../shell/assets/font-regular.ttf",
        "../terminal/assets/mono.ttf",
    ] {
        println!("cargo:rerun-if-changed={asset}");
        version.write(&std::fs::read(asset).expect("read embedded UI asset"));
    }
    println!("cargo:rustc-env=RUSTX_UI_VERSION={:016x}", version.finish());
    println!("cargo:rerun-if-env-changed=MUSL_TURBOJPEG_DIR");

    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("musl") {
        let dir = std::env::var("MUSL_TURBOJPEG_DIR")
            .unwrap_or_else(|_| "/tmp/musl-turbojpeg/usr/lib".to_string());
        println!("cargo:rustc-link-search=native={}", dir);
        println!("cargo:rustc-link-lib=static=turbojpeg");
    } else {
        println!("cargo:rustc-link-lib=turbojpeg");
    }
}
