use super::{Path, Result, fs};
use std::collections::{HashMap, HashSet};
use syn::{UseTree, Visibility, visit::Visit};

// The lock includes platform-specific and external dependencies without
// requiring every target's sources to be downloaded for a local check.
pub(super) fn portable(lock: &str) -> Result<()> {
    let lock = lock.parse::<toml::Table>()?;
    let mut edges = HashMap::new();
    for package in lock["package"].as_array().ok_or("missing packages")? {
        let name = package["name"].as_str().ok_or("missing name")?;
        let version = package["version"].as_str().ok_or("missing version")?;
        let deps: Vec<_> = package
            .get("dependencies")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str())
            .collect();
        edges.insert(format!("{name} {version}"), deps.clone());
        edges.insert(name.to_owned(), deps);
    }
    let mut seen = HashSet::new();
    for owner in edges
        .keys()
        .filter(|n| n.starts_with("pell-") && !n.contains(' '))
    {
        if matches!(
            owner.as_str(),
            "pell-ui" | "pell-platform" | "pell-desktop" | "pell-gallery"
        ) {
            continue;
        }
        let mut pending = vec![owner.as_str()];
        while let Some(node) = pending.pop() {
            if !seen.insert(node) {
                continue;
            }
            if node.starts_with("gpui") {
                return Err(format!("{owner} reaches {node}").into());
            }
            let key = node.split(" (").next().unwrap_or(node);
            pending.extend(
                edges
                    .get(key)
                    .ok_or_else(|| format!("unknown dependency {node}"))?,
            );
        }
    }
    Ok(())
}

pub(super) fn exports(dir: &Path) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            exports(&path)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            check_source(&fs::read_to_string(&path)?)
                .map_err(|error| format!("{}: {error}", path.display()))?;
        }
    }
    Ok(())
}

// Check Rust imports, including grouped paths and aliases, without matching
// examples in comments or strings. Cargo disallows renaming the crate.
#[derive(Default)]
struct Imports {
    names: HashSet<String>,
    leaked: bool,
}
impl Imports {
    fn tree(&mut self, tree: &UseTree, storage: bool, public: bool) {
        let storage = storage
            || self.names.contains(&match tree {
                UseTree::Path(p) => p.ident.to_string(),
                UseTree::Name(n) => n.ident.to_string(),
                UseTree::Rename(r) => r.ident.to_string(),
                _ => String::new(),
            });
        if public && storage {
            self.leaked = true;
        }
        match tree {
            UseTree::Path(p) => self.tree(&p.tree, storage, public),
            UseTree::Group(g) => {
                for item in &g.items {
                    self.tree(item, storage, public);
                }
            }
            UseTree::Rename(r) if storage => {
                self.names.insert(r.rename.to_string());
            }
            UseTree::Name(n) if storage => {
                self.names.insert(n.ident.to_string());
            }
            UseTree::Glob(_) if storage => self.leaked = true,
            _ => (),
        }
    }
}

impl<'ast> Visit<'ast> for Imports {
    fn visit_item_use(&mut self, item: &syn::ItemUse) {
        self.tree(&item.tree, false, matches!(item.vis, Visibility::Public(_)));
    }
    fn visit_item_extern_crate(&mut self, item: &syn::ItemExternCrate) {
        if item.ident == "pell_storage" {
            self.leaked = true;
        }
    }
}

fn check_source(source: &str) -> Result<()> {
    let file = syn::parse_file(source)?;
    let mut imports = Imports::default();
    imports.names.insert("pell_storage".into());
    loop {
        let count = imports.names.len();
        imports.visit_file(&file);
        if imports.leaked {
            return Err("keep storage private to Actions".into());
        }
        if imports.names.len() == count {
            return Ok(());
        }
    }
}

#[test]
fn storage_is_private() {
    for owner in [
        "ui",
        "desktop",
        "views",
        "gallery",
        "format-core",
        "format-tabular",
        "format-csv",
        "format-tsv",
        "mcp",
    ] {
        for rename in [None, Some("disk")] {
            let package =
                serde_json::json!({"dependencies":[{"name":"pell-storage","rename":rename}]});
            assert!(super::check_dependencies(owner, &package, "=0.3.0").is_err());
        }
    }
    for source in [
        "pub use pell_storage::save;",
        "pub use {pell_storage as disk};",
        "use pell_storage::save as disk; pub use disk::Version;",
        "pub extern crate pell_storage as disk;",
    ] {
        assert!(check_source(source).is_err());
    }
    assert!(check_source("use pell_storage::save; pub struct Version(save::Version);").is_ok());
}

#[test]
fn indirect_native_dependency() {
    let graph = r#"[[package]]
name="pell-views"
version="1"
dependencies=["third-party 1"]
[[package]]
name="third-party"
version="1"
dependencies=["gpui"]
[[package]]
name="gpui"
version="1"
"#;
    assert!(portable(graph).is_err());
    assert!(portable(&graph.replace("pell-views", "pell-ui")).is_ok());
}
