fn main() {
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
