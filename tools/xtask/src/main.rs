use serde_json::Value;
use std::{collections::HashSet, env, error::Error, fs, path::Path, process::Command};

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
// Adapters come from their validated manifests instead of this list.
fn allowed(name: &str, adapters: &HashSet<String>) -> Option<&'static str> {
    Some(match name {
        "contracts" | "document" | "settings" | "design" | "format-core" | "windows-caption"
        | "clipboard" | "appkit" | "file-metadata" | "xtask" => "",
        "platform" => "windows-caption clipboard appkit",
        "navigation" => "document",
        "storage" => "document file-metadata",
        "actions" => "contracts document storage settings",
        "layout" => "settings",
        "ui" => "design platform views interface",
        "views" => "navigation actions format-core format-tabular runtime intents",
        "intents" => "",
        "interface" => "intents design",
        "host" | "trace-renderer" => "interface",
        "runtime" => "contracts",
        "mcp" => "actions contracts",
        "desktop" => "actions ui views format-core host",
        "gallery" => "actions ui views interface host",
        "format-tabular" => "format-core",
        _ if adapters.contains(name) => "format-core format-tabular",
        _ => return None,
    })
}

fn check_edge(owner: &str, dependency: &str, adapters: &HashSet<String>) -> Result<()> {
    let rules = allowed(owner, adapters).ok_or_else(|| format!("unclassified package {owner}"))?;
    // Include platform-specific and external crates in the command boundary.
    if matches!(owner, "contracts" | "intents")
        || (matches!(owner, "runtime" | "interface" | "host" | "trace-renderer")
            && !dependency.starts_with("pell-"))
    {
        return Err(format!("forbidden dependency: {owner} -> {dependency}").into());
    }
    if let Some(target) = dependency.strip_prefix("pell-") {
        if !(rules.split_whitespace().any(|name| name == target)
            || (owner == "desktop" && adapters.contains(target)))
        {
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
fn check_dependencies(
    owner: &str,
    package: &Value,
    version: &str,
    adapters: &HashSet<String>,
) -> Result<()> {
    // Check the final edge of every feature chain, including defaults.
    let enables_fixture = |dependency: Option<&str>| {
        package["features"]
            .as_object()
            .into_iter()
            .flat_map(|features| features.values())
            .filter_map(Value::as_array)
            .flatten()
            .filter_map(Value::as_str)
            .any(|edge| match edge.split_once('/') {
                Some((name, "test-support")) => Some(name.trim_end_matches('?')) == dependency,
                _ => dependency.is_none() && edge == "test-support",
            })
    };
    if matches!(owner, "actions" | "views") && enables_fixture(None) {
        return Err(format!("{owner} cannot enable test-support through another feature").into());
    }
    for dep in package["dependencies"]
        .as_array()
        .ok_or("missing dependencies")?
    {
        let target = dep["name"].as_str().ok_or("missing dependency name")?;
        // Test the real window port and compare adapters only in dev builds.
        let fixture = matches!(
            (owner, target),
            ("mcp", "pell-views") | ("host" | "ui", "pell-trace-renderer") | ("ui", "pell-host")
        );
        if !(fixture && dep["kind"] == "dev") {
            check_edge(owner, target, adapters)?;
        }
        if matches!(target, "pell-actions" | "pell-views")
            && (enables_fixture(Some(dep["rename"].as_str().unwrap_or(target)))
                || dep["kind"] != "dev"
                    && dep["features"]
                        .as_array()
                        .is_some_and(|features| features.iter().any(|name| name == "test-support")))
        {
            return Err(format!("{target} test-support requires a dev-dependency").into());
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
        "pell-appkit" | "pell-clipboard" | "pell-windows-caption" | "pell-file-metadata"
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

// Compare each resolved package path with the unresolved adapter path, so
// redirected directories and manifests are rejected.
fn adapters(root: &Path, packages: &[Value]) -> Result<HashSet<String>> {
    let root = fs::canonicalize(root)?;
    let mut adapters = HashSet::new();
    for entry in fs::read_dir(root.join("formats").join("adapters"))? {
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
        let owner = format!("format-{id}");
        let package_name = format!("pell-{owner}");
        let located = packages.iter().any(|package| {
            package["name"] == package_name
                && package["manifest_path"]
                    .as_str()
                    .and_then(|path| fs::canonicalize(path).ok())
                    .is_some_and(|path| path == dir.join("Cargo.toml"))
        });
        if !located
            || allowed(&owner, &adapters).is_some()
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
        adapters.insert(owner);
    }
    Ok(adapters)
}

// A direct GPUI quit bypasses the window close walk on some platforms.
// Keep the two lifetime exits together in Platform, including on macOS.
fn quit_sites(dir: &Path) -> Result<()> {
    use syn::visit::{self, Visit};
    #[derive(Default)]
    struct Calls {
        closed: usize,
        failed: usize,
        total: usize,
    }
    impl<'ast> Visit<'ast> for Calls {
        fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
            if !item.attrs.iter().any(|attr| attr.path().is_ident("test")) {
                visit::visit_item_fn(self, item);
            }
        }
        fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
            let before = self.total;
            if call.method == "quit" {
                self.total += 1;
            }
            visit::visit_expr_method_call(self, call);
            if call.method == "on_window_closed" {
                self.closed += self.total - before;
            }
        }
        fn visit_expr_if(&mut self, branch: &'ast syn::ExprIf) {
            self.visit_expr(&branch.cond);
            let before = self.total;
            self.visit_block(&branch.then_branch);
            if let syn::Expr::Let(binding) = &*branch.cond
                && let syn::Pat::TupleStruct(pattern) = binding.pat.as_ref()
                && pattern.path.is_ident("Err")
                && let syn::Expr::Await(task) = &*binding.expr
                && let syn::Expr::Path(name) = &*task.base
                && name.path.is_ident("opening")
            {
                self.failed += self.total - before;
            }
            if let Some((_, other)) = &branch.else_branch {
                self.visit_expr(other);
            }
        }
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            quit_sites(&path)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let source = fs::read_to_string(&path)?;
            let lifecycle = path == Path::new("crates/platform/src/lib.rs");
            if !lifecycle && !source.contains("quit") {
                continue;
            }
            let mut calls = Calls::default();
            calls.visit_file(&syn::parse_file(&source)?);
            let expected = if lifecycle { (2, 1, 1) } else { (0, 0, 0) };
            if (calls.total, calls.closed, calls.failed) != expected {
                return Err(format!(
                    "{}: only last-window removal and failed window opening may quit",
                    path.display()
                )
                .into());
            }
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
    boundary::portable(&fs::read_to_string("Cargo.lock")?)?;
    boundary::exports(Path::new("crates/actions/src"))?;
    for root in [
        "crates/platform/src",
        "crates/ui/src",
        "apps/desktop/src",
        "apps/gallery/src",
    ] {
        quit_sites(Path::new(root))?;
    }
    let root = fs::read_to_string("Cargo.toml")?.parse::<toml::Table>()?;
    let bridge_lints = bridge_lints(&root)?;
    let pins = &root["workspace"]["dependencies"];
    let version = pins["gpui"].as_str().ok_or("missing GPUI pin")?;
    if !version.starts_with('=') || pins["gpui_platform"]["version"].as_str() != Some(version) {
        return Err("GPUI and gpui_platform must have matching exact versions".into());
    }
    let packages = metadata["packages"].as_array().ok_or("missing packages")?;
    let adapters = adapters(Path::new("."), packages)?;
    for package in packages {
        let name = package["name"].as_str().ok_or("missing name")?;
        let owner = match name {
            "xtask" => name,
            _ => name
                .strip_prefix("pell-")
                .ok_or("expected pell- package prefix")?,
        };
        allowed(owner, &adapters).ok_or_else(|| format!("unclassified package {owner}"))?;
        check_dependencies(owner, package, version, &adapters)?;
        let path = package["manifest_path"]
            .as_str()
            .ok_or_else(|| format!("missing manifest path for {name}"))?;
        let source = fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
        let manifest = source
            .parse::<toml::Table>()
            .map_err(|error| format!("{path}: {error}"))?;
        check_lints(name, &manifest, &bridge_lints)?;
    }
    println!("workspace ownership, lint and adapter checks passed");
    Ok(())
}

#[cfg(test)]
fn sample_adapters() -> HashSet<String> {
    ["format-csv", "format-tsv"].map(String::from).into()
}

// Write a complete adapter in a fresh workspace and return its Cargo metadata.
#[cfg(test)]
fn adapter_fixture(root: &Path, id: &str) -> Result<Value> {
    if root.exists() {
        fs::remove_dir_all(root)?;
    }
    let dir = root.join("formats").join("adapters").join(id);
    for (file, text) in [
        ("Cargo.toml", String::new()),
        ("README.md", String::new()),
        ("src/lib.rs", String::new()),
        ("tests/contract.rs", String::new()),
        (&format!("fixtures/sample.{id}"), String::new()),
        (
            "format.toml",
            format!("id = '{id}'\nfamily = 'tabular'\ncapabilities = ['hint']"),
        ),
    ] {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().ok_or("missing parent")?)?;
        fs::write(path, text)?;
    }
    Ok(serde_json::json!({
        "name": format!("pell-format-{id}"),
        "manifest_path": dir.join("Cargo.toml"),
    }))
}

#[test]
fn validated_adapter_needs_no_central_edit() -> Result<()> {
    let root = env::temp_dir().join(format!("pell-xtask-valid-{}", std::process::id()));
    let package = adapter_fixture(&root, "synthetic")?;
    let mut adapters = adapters(&root, &[package])?;
    fs::remove_dir_all(&root)?;
    assert_eq!(adapters, ["format-synthetic".to_owned()].into());

    adapters.extend(sample_adapters());
    let check_edge = |owner, target| check_edge(owner, target, &adapters);
    assert!(check_edge("desktop", "pell-format-synthetic").is_ok());
    for target in ["pell-format-core", "pell-format-tabular"] {
        assert!(check_edge("format-synthetic", target).is_ok());
    }
    for target in [
        "pell-format-csv",
        "pell-document",
        "pell-storage",
        "pell-actions",
        "pell-views",
        "pell-ui",
        "pell-desktop",
        "gpui",
        "gpui_platform",
        "xtask",
    ] {
        assert!(check_edge("format-synthetic", target).is_err(), "{target}");
    }
    for owner in [
        "views",
        "ui",
        "gallery",
        "storage",
        "actions",
        "mcp",
        "format-core",
        "format-tabular",
        "format-csv",
    ] {
        assert!(
            check_edge(owner, "pell-format-synthetic").is_err(),
            "{owner}"
        );
    }
    Ok(())
}

#[test]
fn unvalidated_adapter_is_unclassified() {
    let adapters = sample_adapters();
    assert!(allowed("format-foo", &adapters).is_none());
    assert!(check_edge("format-foo", "pell-format-core", &adapters).is_err());
    assert!(check_edge("desktop", "pell-format-foo", &adapters).is_err());
}

#[test]
fn false_adapter_identities_are_rejected() -> Result<()> {
    let root = env::temp_dir().join(format!("pell-xtask-false-{}", std::process::id()));
    let rejected = |packages: &[Value]| {
        adapters(&root, packages).is_err_and(|error| error.to_string().contains("invalid adapter"))
    };
    let package = adapter_fixture(&root, "foo")?;
    let packages = [package.clone()];
    let dir = root.join("formats").join("adapters").join("foo");
    assert!(adapters(&root, &packages).is_ok());

    let valid = fs::read_to_string(dir.join("format.toml"))?;
    for (from, to) in [
        ("id = 'foo'", "id = 'bar'"),
        ("id = 'foo'", ""),
        ("'tabular'", "'source'"),
        ("['hint']", "['hint', 'write']"),
    ] {
        fs::write(dir.join("format.toml"), valid.replace(from, to))?;
        assert!(rejected(&packages), "{from} -> {to}");
    }
    fs::write(dir.join("format.toml"), &valid)?;

    // The adapter name belongs to a package somewhere else.
    let elsewhere = root.join("elsewhere");
    fs::create_dir(&elsewhere)?;
    fs::write(elsewhere.join("Cargo.toml"), "")?;
    let mut moved = package.clone();
    moved["manifest_path"] = serde_json::json!(elsewhere.join("Cargo.toml"));
    assert!(rejected(&[moved.clone()]));

    // The adapter directory holds a package with another name.
    let mut other = package;
    other["name"] = "pell-other".into();
    assert!(rejected(&[other.clone()]));
    assert!(rejected(&[other, moved]));
    assert!(adapters(&root, &packages).is_ok());

    for id in ["core", "tabular"] {
        let package = adapter_fixture(&root, id)?;
        assert!(rejected(&[package]), "{id}");
    }
    fs::remove_dir_all(&root)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn redirected_adapters_are_rejected() -> Result<()> {
    let root = env::temp_dir().join(format!("pell-xtask-redirect-{}", std::process::id()));
    for path in [
        "formats/adapters",
        "formats/adapters/foo",
        "formats/adapters/foo/Cargo.toml",
    ] {
        let packages = [adapter_fixture(&root, "foo")?];
        assert!(adapters(&root, &packages).is_ok());
        fs::rename(root.join(path), root.join("target"))?;
        std::os::unix::fs::symlink(root.join("target"), root.join(path))?;
        let error = adapters(&root, &packages).expect_err(path).to_string();
        assert_eq!(error, "invalid adapter foo");
    }
    fs::remove_dir_all(&root)?;
    Ok(())
}

#[test]
fn boundaries() {
    let adapters = sample_adapters();
    let check_edge = |owner, target| check_edge(owner, target, &adapters);
    assert!(check_edge("document", "gpui").is_err());
    assert!(check_edge("gallery", "pell-actions").is_ok());
    assert!(check_edge("gallery", "pell-document").is_err());
    assert!(check_edge("ui", "pell-actions").is_err());
    assert!(check_edge("format-tabular", "pell-format-csv").is_err());
    assert!(check_edge("format-tsv", "pell-format-tabular").is_ok());
}

#[test]
fn shared_menu_policy_is_independent_of_features_and_renderers() {
    let adapters = sample_adapters();
    for (from, to) in [
        ("views", "intents"),
        ("interface", "intents"),
        ("interface", "design"),
        ("host", "interface"),
        ("trace-renderer", "interface"),
    ] {
        assert!(check_edge(from, &format!("pell-{to}"), &adapters).is_ok());
    }
    for owner in ["interface", "host", "intents", "trace-renderer"] {
        for name in [
            "pell-views",
            "pell-mcp",
            "pell-runtime",
            "pell-ui",
            "gpui",
            "helper",
        ] {
            assert!(check_edge(owner, name, &adapters).is_err());
        }
    }
    let check = |owner, kind: &str| {
        check_dependencies(
            owner,
            &serde_json::json!({
                "dependencies": [{"name": "pell-trace-renderer", "kind": kind, "rename": "cells"}]
            }),
            "=0.3.0",
            &adapters,
        )
    };
    assert!(check("host", "dev").is_ok());
    assert!(check("ui", "dev").is_ok());
    assert!(check("ui", "normal").is_err());
    assert!(check_edge("ui", "pell-host", &adapters).is_err());
    assert!(check("host", "normal").is_err());
    assert!(check("interface", "dev").is_err());
}

#[test]
fn runtime_admits_only_contracts_and_is_private_to_views() {
    let adapters = sample_adapters();
    assert!(check_edge("views", "pell-runtime", &adapters).is_ok());
    assert!(check_edge("runtime", "pell-contracts", &adapters).is_ok());
    for owner in ["contracts", "actions", "mcp", "ui", "desktop", "gallery"] {
        assert!(check_edge(owner, "pell-runtime", &adapters).is_err());
    }
    for name in ["pell-views", "pell-actions", "pell-mcp", "gpui", "helper"] {
        assert!(check_edge("runtime", name, &adapters).is_err());
    }
}

#[test]
fn command_contracts_are_a_leaf() {
    use serde_json::json;

    let adapters = sample_adapters();
    for owner in ["actions", "mcp", "runtime"] {
        assert!(check_edge(owner, "pell-contracts", &adapters).is_ok());
    }
    for owner in [
        "document",
        "storage",
        "views",
        "ui",
        "desktop",
        "format-csv",
    ] {
        assert!(check_edge(owner, "pell-contracts", &adapters).is_err());
    }
    let check = |package: Value| check_dependencies("contracts", &package, "=0.3.0", &adapters);
    assert!(check(json!({"dependencies": []})).is_ok());
    for name in ["pell-actions", "pell-mcp", "pell-views", "gpui", "helper"] {
        let package = json!({"dependencies": [{
            "name": name, "rename": "indirect", "target": "cfg(windows)", "optional": true
        }]});
        let error = check(package).expect_err("contracts cannot import a consumer or helper");
        assert_eq!(
            error.to_string(),
            format!("forbidden dependency: contracts -> {name}")
        );
    }
}

#[test]
fn session_and_composition_boundaries() {
    let adapters = sample_adapters();
    let check_edge = |owner, target| check_edge(owner, target, &adapters);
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
    assert!(check_edge("actions", "pell-settings").is_ok());
    assert!(check_edge("settings", "pell-actions").is_err());
    assert!(check_edge("storage", "pell-settings").is_err());
}

#[test]
fn desktop_composes_format_hints() {
    let adapters = sample_adapters();
    let check_edge = |owner, target| check_edge(owner, target, &adapters);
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
fn only_mcp_tests_can_depend_on_views_outside_the_allowlist() {
    use serde_json::json;

    let adapters = sample_adapters();
    let check = |owner, package: Value| check_dependencies(owner, &package, "=0.3.0", &adapters);
    let dev = json!({"name": "pell-views", "kind": "dev"});
    assert!(check("mcp", json!({"dependencies": [dev]})).is_ok());
    assert!(check("actions", json!({"dependencies": [dev]})).is_err());
    assert!(
        check(
            "mcp",
            json!({"dependencies": [{"name": "pell-ui", "kind": "dev"}]})
        )
        .is_err()
    );

    for edge in [
        json!({"name": "pell-views"}),
        json!({"name": "pell-views", "kind": null}),
        json!({"name": "pell-views", "kind": "normal"}),
        json!({"name": "pell-views", "kind": "build"}),
        json!({"name": "pell-views", "kind": null, "rename": "panes"}),
        json!({"name": "pell-views", "kind": "build", "target": "cfg(windows)"}),
    ] {
        for deps in [json!([edge]), json!([dev, edge]), json!([edge, dev])] {
            assert!(
                check("mcp", json!({"dependencies": deps})).is_err(),
                "{deps}"
            );
        }
    }

    let forwarded = json!({
        "dependencies": [{"name": "pell-views", "kind": "dev", "rename": "panes"}],
        "features": {"default": ["panes/test-support"]}
    });
    assert!(check("mcp", forwarded).is_err());
}

#[test]
fn native_dependencies_stay_behind_the_kit() {
    let adapters = sample_adapters();
    let check_edge = |owner, target| check_edge(owner, target, &adapters);
    for owner in ["desktop", "gallery", "views"] {
        for target in ["gpui", "gpui_platform", "pell-platform", "pell-design"] {
            assert!(check_edge(owner, target).is_err());
            let package = serde_json::json!({"dependencies": [{
                "name": target, "rename": "native", "target": "cfg(windows)",
                "req": "=0.3.0", "source": "registry+https://github.com/rust-lang/crates.io-index"
            }]});
            assert!(check_dependencies(owner, &package, "=0.3.0", &adapters).is_err());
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
        "pell-appkit",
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
