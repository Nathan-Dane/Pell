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
        | "file-metadata" | "xtask" => "",
        "platform" => "windows-caption clipboard",
        "navigation" => "document",
        "storage" => "document file-metadata",
        "actions" => "document storage",
        "layout" => "settings",
        "ui" => "design platform views",
        "views" => "navigation actions format-core format-tabular",
        "mcp" => "actions",
        "desktop" => "actions ui views format-core format-csv format-tsv",
        "gallery" => "actions ui views",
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
        if target == "pell-actions"
            && dep["kind"] != "dev"
            && dep["features"]
                .as_array()
                .is_some_and(|features| features.iter().any(|name| name == "test-support"))
        {
            return Err("Actions test-support requires a dev-dependency".into());
        }
        if target == "pell-storage" && !dep["rename"].is_null() {
            return Err("keep the storage dependency explicit".into());
        }
        if matches!(target, "gpui" | "gpui_platform")
            && (dep["req"] != version
                || dep["source"] != "registry+https://github.com/rust-lang/crates.io-index")
        {
            return Err(format!("use the stock {target} {version} release").into());
        }
    }
    Ok(())
}

fn check_lints(name: &str, manifest: &toml::Table, bridge_lints: &toml::Table) -> Result<()> {
    let lints = manifest.get("lints").and_then(toml::Value::as_table);
    if !matches!(
        name,
        "pell-clipboard" | "pell-windows-caption" | "pell-file-metadata"
    ) {
        if !lints.is_some_and(|lints| {
            lints.len() == 1 && lints.get("workspace").and_then(toml::Value::as_bool) == Some(true)
        }) {
            return Err(format!("{name} must set lints.workspace = true").into());
        }
        return Ok(());
    }

    for (group, rules) in bridge_lints {
        let actual = lints.and_then(|lints| lints.get(group));
        for (lint, expected) in rules
            .as_table()
            .ok_or_else(|| format!("workspace.lints.{group} must be a table"))?
        {
            if actual.and_then(|rules| rules.get(lint)) != Some(expected) {
                return Err(format!("{name} must set lints.{group}.{lint} to {expected:?}").into());
            }
        }
    }
    if lints != Some(bridge_lints) {
        return Err(format!(
            "{name} must use only the workspace lint rules and its unsafe_code exception"
        )
        .into());
    }
    Ok(())
}

fn bridge_lints(root: &toml::Table) -> Result<toml::Table> {
    let mut lints = root
        .get("workspace")
        .and_then(|workspace| workspace.get("lints"))
        .and_then(toml::Value::as_table)
        .ok_or("missing workspace.lints")?
        .clone();
    let unsafe_code = lints
        .get_mut("rust")
        .and_then(|rust| rust.get_mut("unsafe_code"))
        .filter(|level| level.as_str() == Some("forbid"))
        .ok_or("workspace.lints.rust.unsafe_code must be forbid")?;
    // The bridges need a local exception for their native declarations.
    *unsafe_code = toml::Value::String("deny".into());
    Ok(lints)
}

mod boundary;

fn architecture() -> Result<()> {
    let output = cargo()
        .args(["metadata", "--locked", "--no-deps", "--format-version", "1"])
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    let metadata: Value = serde_json::from_slice(&output.stdout)?;
    boundary::portable(&fs::read_to_string("Cargo.lock")?)?;
    boundary::exports(Path::new("crates/actions/src"))?;
    let root = fs::read_to_string("Cargo.toml")?.parse::<toml::Table>()?;
    let bridge_lints = bridge_lints(&root)?;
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
        let path = package["manifest_path"]
            .as_str()
            .ok_or_else(|| format!("missing manifest path for {name}"))?;
        let source = fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
        let manifest = source
            .parse::<toml::Table>()
            .map_err(|error| format!("{path}: {error}"))?;
        check_lints(name, &manifest, &bridge_lints)?;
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
    println!("workspace ownership, lint and adapter checks passed");
    Ok(())
}

#[test]
fn boundaries() {
    assert!(check_edge("document", "gpui").is_err());
    assert!(check_edge("gallery", "pell-actions").is_ok());
    assert!(check_edge("gallery", "pell-document").is_err());
    assert!(check_edge("ui", "pell-actions").is_err());
    assert!(check_edge("format-tabular", "pell-format-csv").is_err());
    assert!(check_edge("format-tsv", "pell-format-tabular").is_ok());
}

#[test]
fn session_and_composition_boundaries() {
    assert!(check_edge("actions", "pell-format-core").is_err());
    assert!(check_edge("views", "pell-layout").is_err());
    assert!(check_edge("desktop", "pell-mcp").is_err());

    assert!(check_edge("actions", "pell-document").is_ok());
    assert!(check_edge("views", "pell-actions").is_ok());
    assert!(check_edge("views", "pell-navigation").is_ok());
    assert!(check_edge("layout", "pell-actions").is_err());
    assert!(check_edge("layout", "pell-settings").is_ok());
    assert!(check_edge("mcp", "pell-actions").is_ok());
    assert!(check_edge("desktop", "pell-actions").is_ok());
    assert!(check_edge("actions", "pell-storage").is_ok());
}

#[test]
fn desktop_composes_format_hints() {
    for target in ["pell-format-core", "pell-format-csv", "pell-format-tsv"] {
        assert!(check_edge("desktop", target).is_ok());
        assert_eq!(
            check_edge("views", target).is_ok(),
            target == "pell-format-core"
        );
        for owner in ["ui", "gallery", "storage"] {
            assert!(check_edge(owner, target).is_err());
        }
    }
    assert!(check_edge("views", "pell-format-tabular").is_ok());
    for owner in ["desktop", "ui", "gallery", "storage", "actions"] {
        assert!(check_edge(owner, "pell-format-tabular").is_err());
    }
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

#[test]
fn workspace_lint_inheritance() -> Result<()> {
    let root = "[workspace.lints.rust]\nunsafe_code = 'forbid'".parse()?;
    let bridge_lints = bridge_lints(&root)?;
    let inherited = "[lints]\nworkspace = true".parse()?;
    for name in ["pell-document", "xtask"] {
        check_lints(name, &inherited, &bridge_lints)?;
        for source in [
            "",
            "[lints]\nworkspace = false",
            "[lints.rust]\nunsafe_code = 'deny'",
            "[lints.rust]\nunsafe_code = 'forbid'",
        ] {
            let error = check_lints(name, &source.parse()?, &bridge_lints)
                .expect_err("ordinary packages must inherit workspace lints");
            assert_eq!(
                error.to_string(),
                format!("{name} must set lints.workspace = true")
            );
        }
    }
    Ok(())
}

#[test]
fn native_bridge_lints_match_workspace() -> Result<()> {
    let root = "
        [workspace.lints.rust]
        unsafe_code = 'forbid'
        [workspace.lints.clippy]
        dbg_macro = { level = 'deny', priority = 1 }
    "
    .parse()?;
    let bridge_lints = bridge_lints(&root)?;
    let explicit = "
        [lints.rust]
        unsafe_code = 'deny'
        [lints.clippy]
        dbg_macro = { level = 'deny', priority = 1 }
    ";
    for name in [
        "pell-clipboard",
        "pell-windows-caption",
        "pell-file-metadata",
    ] {
        check_lints(name, &explicit.parse()?, &bridge_lints)?;
        for source in ["", "[lints]\nworkspace = true"] {
            let error = check_lints(name, &source.parse()?, &bridge_lints)
                .expect_err("missing explicit bridge lints should fail")
                .to_string();
            assert!(
                error.contains(name)
                    && (error.contains("lints.rust.unsafe_code")
                        || error.contains("lints.clippy.dbg_macro")),
                "{error}"
            );
        }
        for (source, expected) in [
            (
                explicit.replace("unsafe_code = 'deny'", "unsafe_code = 'allow'"),
                "lints.rust.unsafe_code",
            ),
            (
                "[lints.rust]\nunsafe_code = 'deny'".into(),
                "lints.clippy.dbg_macro",
            ),
            (
                explicit.replace("level = 'deny'", "level = 'warn'"),
                "lints.clippy.dbg_macro",
            ),
            (
                explicit.replace("priority = 1", "priority = 0"),
                "lints.clippy.dbg_macro",
            ),
            (
                format!("{explicit}\nunwrap_used = 'allow'"),
                "only the workspace lint rules",
            ),
        ] {
            let error = check_lints(name, &source.parse()?, &bridge_lints)
                .expect_err("bridge lint drift should fail")
                .to_string();
            assert!(error.contains(name) && error.contains(expected), "{error}");
        }
    }
    Ok(())
}
