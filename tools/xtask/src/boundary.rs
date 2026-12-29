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
    let mut files = Vec::new();
    collect(dir, &mut files)?;
    check_sources(&files)
}

fn collect(dir: &Path, files: &mut Vec<syn::File>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(&path, files)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(syn::parse_file(&fs::read_to_string(&path)?)?);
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
            UseTree::Name(n) if storage && n.ident == "self" => self.leaked = true,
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
    fn visit_item_type(&mut self, item: &syn::ItemType) {
        let mut surface = Surface {
            storage: &self.names,
            leaked: false,
        };
        surface.visit_type(&item.ty);
        if surface.leaked {
            self.names.insert(item.ident.to_string());
        }
    }
    fn visit_item_extern_crate(&mut self, item: &syn::ItemExternCrate) {
        if item.ident == "pell_storage" {
            self.leaked = true;
        }
    }
}

// Reserve storage import names across the crate so a child cannot export
// an alias via super. Inspect signatures and public data, never method bodies.
struct Surface<'a> {
    storage: &'a HashSet<String>,
    leaked: bool,
}

fn public(vis: &Visibility) -> bool {
    matches!(vis, Visibility::Public(_))
}

impl Surface<'_> {
    fn public_fields<'a>(&mut self, fields: impl IntoIterator<Item = &'a syn::Field>) {
        for field in fields {
            if public(&field.vis) {
                self.visit_type(&field.ty);
            }
        }
    }
}

impl<'ast> Visit<'ast> for Surface<'_> {
    fn visit_path(&mut self, path: &syn::Path) {
        self.leaked |= path
            .segments
            .iter()
            .any(|s| self.storage.contains(&s.ident.to_string()));
        syn::visit::visit_path(self, path);
    }
    fn visit_block(&mut self, _: &syn::Block) {}
    fn visit_item(&mut self, item: &syn::Item) {
        use syn::Item;
        match item {
            Item::Mod(m) => self.visit_item_mod(m),
            Item::Fn(f) if public(&f.vis) => self.visit_signature(&f.sig),
            Item::Type(t) if public(&t.vis) => self.visit_item_type(t),
            Item::Trait(t) if public(&t.vis) => self.visit_item_trait(t),
            Item::Const(c) if public(&c.vis) => self.visit_type(&c.ty),
            Item::Static(s) if public(&s.vis) => self.visit_type(&s.ty),
            Item::Enum(e) if public(&e.vis) => self.visit_item_enum(e),
            Item::Struct(s) if public(&s.vis) => {
                self.visit_generics(&s.generics);
                self.public_fields(&s.fields);
            }
            Item::Union(u) if public(&u.vis) => {
                self.visit_generics(&u.generics);
                self.public_fields(&u.fields.named);
            }
            Item::Impl(i) => {
                if i.trait_.is_some() {
                    self.visit_item_impl(i);
                } else {
                    self.visit_generics(&i.generics);
                    for member in &i.items {
                        match member {
                            syn::ImplItem::Fn(f) if public(&f.vis) => self.visit_signature(&f.sig),
                            syn::ImplItem::Const(c) if public(&c.vis) => self.visit_type(&c.ty),
                            _ => (),
                        }
                    }
                }
            }
            _ => (),
        }
    }
}

fn check_sources(files: &[syn::File]) -> Result<()> {
    let mut imports = Imports::default();
    imports.names.insert("pell_storage".into());
    loop {
        let count = imports.names.len();
        for file in files {
            imports.visit_file(file);
        }
        if imports.leaked {
            return Err("keep storage private to Actions".into());
        }
        if imports.names.len() == count {
            let mut surface = Surface {
                storage: &imports.names,
                leaked: false,
            };
            for file in files {
                surface.visit_file(file);
            }
            return if surface.leaked {
                Err("storage type in public Actions API".into())
            } else {
                Ok(())
            };
        }
    }
}

#[test]
fn public_storage_types_are_rejected() {
    let import = "use pell_storage::save;";
    for source in [
        "pub type Version=save::Version;",
        "type V=save::Version; pub fn probe()->V{todo!()}",
        "pub fn file()->Option<save::Version>{todo!()}",
        "impl Disk {pub fn file(&self, v:&save::Version){}}",
        "pub struct Disk {pub v:save::Version}",
        "pub union Disk {pub v:std::mem::ManuallyDrop<save::Version>}",
        "impl<T:From<save::Version>> Disk<T> {pub fn file(&self){}}",
        "pub enum Disk {Native(save::Version)}",
        "impl From<save::Version> for Disk {}",
        "pub use super::save::Version;",
        "pub trait Disk {fn file()->save::Version;}",
    ] {
        assert!(
            check_sources(&[
                syn::parse_file(import).expect("fixture"),
                syn::parse_file(source).expect("fixture")
            ])
            .is_err(),
            "{source}"
        );
    }
}

#[test]
fn test_support_is_dev_only() {
    for (owner, target) in [("views", "pell-actions"), ("ui", "pell-views")] {
        for kind in ["normal", "build", "dev"] {
            let package = serde_json::json!({"dependencies":[{
                "name": target, "kind": kind, "features": ["test-support"]
            }]});
            assert_eq!(
                super::check_dependencies(owner, &package, "=0.3.0", &super::sample_adapters())
                    .is_ok(),
                kind == "dev",
                "{owner} -> {target} ({kind})"
            );
        }
    }
}

#[test]
fn feature_chains_cannot_enable_fixtures() {
    let check = |owner, package: &serde_json::Value| {
        super::check_dependencies(owner, package, "=0.3.0", &super::sample_adapters())
    };
    for owner in ["actions", "views"] {
        let provider = serde_json::json!({"dependencies": [], "features": {
            "default": ["examples"], "examples": ["test-support"], "test-support": []
        }});
        assert!(check(owner, &provider).is_err());
    }
    for (alias, edge) in [
        (None, "pell-views/test-support"),
        (Some("v"), "v/test-support"),
        (Some("v"), "v?/test-support"),
    ] {
        let mut package = serde_json::json!({"dependencies": [
            {"name": "pell-views", "rename": alias, "kind": null, "features": []},
            {"name": "pell-views", "rename": alias, "kind": "dev", "features": ["test-support"]}
        ]});
        assert!(check("ui", &package).is_ok());
        package["features"] = serde_json::json!({"default": ["examples"], "examples": [edge]});
        assert!(check("ui", &package).is_err());
    }
}

#[test]
fn storage_is_private() {
    let adapters = super::sample_adapters();
    assert!(super::check_edge("storage", "pell-platform", &adapters).is_err());
    let check_source = |text: &str| check_sources(&[syn::parse_file(text).expect("fixture")]);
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
            assert!(super::check_dependencies(owner, &package, "=0.3.0", &adapters).is_err());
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
