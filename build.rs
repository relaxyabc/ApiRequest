fn main() {
    slint_build::compile("ui/app.slint").expect("Slint build failed");
    embed_windows_icon();
}

fn embed_windows_icon() {
    println!("cargo:rerun-if-changed=ui/icons/app.rc");
    println!("cargo:rerun-if-changed=ui/icons/app.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let obj = out.join("app_icon.o");
    let res = std::process::Command::new("windres")
        .args(["--input", "ui/icons/app.rc", "--output", &obj.to_string_lossy(), "--output-format=coff"])
        .status();
    match res {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg={}", obj.display()),
        _ => println!("cargo:warning=windres unavailable; exe icon not embedded"),
    }
}
