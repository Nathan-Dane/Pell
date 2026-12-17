fn main() {
    println!("cargo:rustc-check-cfg=cfg(app_window)");
    println!("cargo:rerun-if-changed=caption.cpp");
    #[cfg(windows)]
    if std::env::var("TARGET").as_deref() == Ok("x86_64-pc-windows-msvc") {
        build();
    }
}

#[cfg(windows)]
fn build() {
    use std::{env, path::PathBuf, process::Command};
    println!("cargo:rerun-if-env-changed=LOCALAPPDATA");
    let Some(local) = env::var_os("LOCALAPPDATA") else {
        return;
    };
    let sdk = PathBuf::from(local).join("Pell/SDK/1.8.260708001");
    println!("cargo:rerun-if-changed={}", sdk.join("ready").display());
    if !sdk.join("ready").exists() {
        println!(
            "cargo:warning=Using stock Windows frame. Run crates/platform/windows/prepare.ps1 for native overlays."
        );
        return;
    }
    let metadata = sdk.join("metadata/10.0.18362.0");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output"));
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++20")
        .flag("/EHsc")
        .define("UNICODE", None);
    let compiler = build.get_compiler();
    let includes = compiler
        .env()
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("INCLUDE"))
        .map(|(_, v)| v.clone())
        .or_else(|| env::var_os("INCLUDE"))
        .expect("MSVC include paths");
    let kit = env::split_paths(&includes)
        .find(|p| p.join("windows.h").is_file())
        .expect("Windows SDK um");
    let version = kit.parent().expect("SDK version");
    let tool = version
        .parent()
        .and_then(|p| p.parent())
        .expect("Windows SDK")
        .join("bin")
        .join(version.file_name().expect("version"))
        .join("x64/cppwinrt.exe");
    let status = Command::new(tool)
        .arg("-in")
        .args(
            [
                "Microsoft.UI.winmd",
                "Microsoft.Foundation.winmd",
                "Microsoft.Graphics.winmd",
            ]
            .map(|file| metadata.join(file)),
        )
        .args(["-ref", "sdk", "-out"])
        .arg(&out)
        .status()
        .expect("C++/WinRT projection");
    assert!(
        status.success(),
        "Could not generate Windows App SDK headers"
    );
    build
        .include(out)
        .include(sdk.join("include"))
        .file("caption.cpp")
        .compile("pell_caption");
    println!("cargo:rustc-link-lib=windowsapp");
    println!("cargo:rustc-link-lib=user32");
    println!("cargo:rustc-cfg=app_window");
}
