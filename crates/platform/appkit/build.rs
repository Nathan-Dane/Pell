fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    println!("cargo:rerun-if-changed=focus.h");
    println!("cargo:rerun-if-changed=focus.m");
    println!("cargo:rerun-if-changed=tests.m");
    // The test fixture is a separate archive member referenced only by unit tests.
    cc::Build::new()
        .flag("-fobjc-arc")
        .files(["focus.m", "tests.m"])
        .compile("pell_appkit");
    println!("cargo:rustc-link-lib=framework=AppKit");
}
