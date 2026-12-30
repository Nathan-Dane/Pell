fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    println!("cargo:rerun-if-changed=focus.h");
    println!("cargo:rerun-if-changed=focus.m");
    println!("cargo:rerun-if-changed=quit.h");
    println!("cargo:rerun-if-changed=quit.m");
    println!("cargo:rerun-if-changed=tests.m");
    println!("cargo:rerun-if-changed=preferences.m");
    // The test fixture is a separate archive member referenced only by checks.
    let mut build = cc::Build::new();
    if cfg!(feature = "native-checks") {
        build.define("PELL_NATIVE_CHECKS", None);
    }
    build
        .flag("-fobjc-arc")
        .files(["focus.m", "quit.m", "preferences.m", "tests.m"])
        .compile("pell_appkit");
    println!("cargo:rustc-link-lib=framework=AppKit");
    println!("cargo:rustc-link-lib=framework=Accessibility");
}
