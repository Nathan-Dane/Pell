fn main() {
    println!("cargo:rerun-if-changed=text.h");
    let (source, library) = match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("windows") => ("windows.cpp", "user32"),
        Ok("macos") => ("mac.m", "framework=AppKit"),
        _ => return,
    };
    println!("cargo:rerun-if-changed={source}");
    let mut build = cc::Build::new();
    if source.ends_with(".cpp") {
        build.cpp(true).std("c++17");
    } else {
        build.flag("-fobjc-arc");
    }
    build.file(source).compile("pell_text");
    println!("cargo:rustc-link-lib={library}");
}
