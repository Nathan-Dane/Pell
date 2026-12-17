use serde_json::Value;
use std::{env, error::Error, fs, path::Path, process::Command};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn main() -> Result<()> {
    env::set_current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))?;
    match env::args().nth(1).as_deref() {
        Some("architecture") => architecture(),
        Some("doctor") => run(&["--version"]).and_then(|_| architecture()),
        Some("check") => {
            architecture()?;
            run(&["fmt", "--all", "--", "--check"])?;
            run(&[
                "clippy",
                "--locked",
                "--workspace",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ])
        }
        _ => Err("usage: cargo xtask <doctor|architecture|check>".into()),
    }
}

fn cargo() -> Command {
    Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
}

fn run(args: &[&str]) -> Result<()> {
    if !cargo().args(args).status()?.success() {
        return Err(format!("cargo {args:?} failed").into());
    }
    Ok(())
}

// Every new workspace edge needs a deliberate ownership decision.
fn allowed(name: &str) -> Option<&'static str> {
    Some(match name {
        "document" | "settings" | "design" | "format-core" | "windows-caption" | "clipboard"
        | "xtask" => "",
        "platform" => "windows-caption clipboard",
        "storage" | "navigation" => "document",
        "actions" => "document format-core",
        "layout" => "actions settings",
        "ui" => "design platform views",
        "views" => "layout navigation actions",
        "mcp" => "actions",
        "desktop" => "actions ui views storage mcp format-core format-csv format-tsv",
        "gallery" => "ui views",
        "format-tabular" => "format-core",
        "format-csv" | "format-tsv" => "format-core format-tabular",
        _ => return None,
    })
}

fn check_edge(owner: &str, dependency: &str) -> Result<()> {
    let rules = allowed(owner).ok_or_else(|| format!("unclassified package {owner}"))?;
    if let Some(target) = dependency.strip_prefix("pell-") {
        if !rules.split_whitespace().any(|name| name == target) {
            return Err(format!("forbidden dependency: {owner} -> {dependency}").into());
        }
    } else if dependency == "xtask"
        || (dependency.starts_with("gpui")
            && !(owner == "platform" || (owner == "ui" && dependency == "gpui")))
    {
        return Err(format!("forbidden dependency: {owner} -> {dependency}").into());
    }
    Ok(())
}

// Cargo reports the package name even for renamed and target-specific dependencies.
fn check_dependencies(owner: &str, package: &Value, version: &str) -> Result<()> {
    for dep in package["dependencies"]
        .as_array()
        .ok_or("missing dependencies")?
    {
        let target = dep["name"].as_str().ok_or("missing dependency name")?;
        check_edge(owner, target)?;
        if matches!(target, "gpui" | "gpui_platform")
            && (dep["req"] != version
                || dep["source"] != "registry+https://github.com/rust-lang/crates.io-index")
        {
            return Err(format!("use the stock {target} {version} release").into());
        }
    }
    Ok(())
}

fn architecture() -> Result<()> {
    let output = cargo()
        .args(["metadata", "--locked", "--no-deps", "--format-version", "1"])
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    let metadata: Value = serde_json::from_slice(&output.stdout)?;
    let root = fs::read_to_string("Cargo.toml")?.parse::<toml::Table>()?;
    let pins = &root["workspace"]["dependencies"];
    let version = pins["gpui"].as_str().ok_or("missing GPUI pin")?;
    if !version.starts_with('=') || pins["gpui_platform"]["version"].as_str() != Some(version) {
        return Err("GPUI and gpui_platform must have matching exact versions".into());
    }
    let packages = metadata["packages"].as_array().ok_or("missing packages")?;
    for package in packages {
        let name = package["name"].as_str().ok_or("missing name")?;
        let owner = match name {
            "xtask" => name,
            _ => name
                .strip_prefix("pell-")
                .ok_or("expected pell- package prefix")?,
        };
        allowed(owner).ok_or_else(|| format!("unclassified package {owner}"))?;
        check_dependencies(owner, package, version)?;
    }
    for entry in fs::read_dir("formats/adapters")? {
        let dir = entry?.path();
        if !dir.is_dir() {
            continue;
        }
        let id = dir
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("invalid adapter name")?;
        for file in ["README.md", "src/lib.rs", "tests/contract.rs", "Cargo.toml"] {
            if !dir.join(file).is_file() {
                return Err(format!("missing {id}/{file}").into());
            }
        }
        let manifest = fs::read_to_string(dir.join("format.toml"))?.parse::<toml::Table>()?;
        let package_name = format!("pell-format-{id}");
        if !packages.iter().any(|p| p["name"] == package_name)
            || manifest.get("id").and_then(toml::Value::as_str) != Some(id)
            || manifest.get("family").and_then(toml::Value::as_str) != Some("tabular")
            || manifest
                .get("capabilities")
                .and_then(toml::Value::as_array)
                .is_none_or(|caps| {
                    caps.is_empty() || caps.iter().any(|v| v.as_str() != Some("hint"))
                })
            || !dir.join(format!("fixtures/sample.{id}")).is_file()
        {
            return Err(format!("invalid adapter {id}").into());
        }
    }
    println!("workspace ownership and adapter checks passed");
    Ok(())
}

#[test]
fn boundaries() {
    assert!(check_edge("document", "gpui").is_err());
    assert!(check_edge("ui", "pell-actions").is_err());
    assert!(check_edge("format-tabular", "pell-format-csv").is_err());
    assert!(check_edge("format-tsv", "pell-format-tabular").is_ok());
}

#[test]
fn desktop_composes_format_hints() {
    for target in ["pell-format-core", "pell-format-csv", "pell-format-tsv"] {
        assert!(check_edge("desktop", target).is_ok());
        for owner in ["views", "ui", "gallery", "storage"] {
            assert!(check_edge(owner, target).is_err());
        }
    }
    assert!(check_edge("desktop", "pell-format-tabular").is_err());
}

#[test]
fn native_dependencies_stay_behind_the_kit() {
    for owner in ["desktop", "gallery", "views"] {
        for target in ["gpui", "gpui_platform", "pell-platform", "pell-design"] {
            assert!(check_edge(owner, target).is_err());
            let package = serde_json::json!({"dependencies": [{
                "name": target, "rename": "native", "target": "cfg(windows)",
                "req": "=0.3.0", "source": "registry+https://github.com/rust-lang/crates.io-index"
            }]});
            assert!(check_dependencies(owner, &package, "=0.3.0").is_err());
        }
    }
    assert!(check_edge("views", "pell-ui").is_err());
    assert!(check_edge("ui", "gpui_platform").is_err());
    assert!(check_edge("ui", "gpui").is_ok());
    assert!(check_edge("platform", "gpui_platform").is_ok());
    for app in ["desktop", "gallery"] {
        assert!(check_edge(app, "pell-ui").is_ok());
        assert!(check_edge(app, "pell-views").is_ok());
    }
}
