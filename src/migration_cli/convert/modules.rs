//! Resolve a closed set of private Rust modules before emitting any Oxid.
use super::{emit_function, name, read_file, Unsupported};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};
use syn::{visit::Visit, Item, ItemFn, UseTree, Visibility};

const MAX_MODULES: usize = 32;
const MAX_DEPTH: usize = 8;
const MAX_OUTPUT: usize = 1 << 20;
type Key = Vec<String>;

enum Kind {
    Module,
    Function(String),
    Import(Key),
}

struct Symbol {
    public: bool,
    kind: Kind,
}

#[derive(Default)]
struct Graph {
    symbols: BTreeMap<Key, Symbol>,
    functions: Vec<(Key, ItemFn)>,
    reserved: BTreeSet<String>,
    modules: usize,
}

// Include locals, even those defined in later files. Flattening a private
// helper must never cause a call to bind to a parameter or local instead.
struct Names<'a>(&'a mut BTreeSet<String>);

impl Visit<'_> for Names<'_> {
    fn visit_ident(&mut self, ident: &syn::Ident) {
        self.0.insert(ident.to_string());
    }
}

fn public(vis: &Visibility) -> Unsupported<bool> {
    match vis {
        Visibility::Public(_) => Ok(true),
        Visibility::Inherited => Ok(false),
        _ => Err("restricted visibility requires manual review"),
    }
}

fn child(parent: &[String], id: &syn::Ident) -> Unsupported<Key> {
    let mut key = parent.to_vec();
    key.push(name(id)?);
    Ok(key)
}

fn exists(path: &Path, dir: bool) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("{}: {e}", path.display())),
        Ok(metadata) if metadata.is_symlink() => Err(format!(
            "{}: module paths cannot contain symbolic links",
            path.display()
        )),
        Ok(metadata) if dir && metadata.is_dir() => Ok(true),
        Ok(metadata) if !dir && metadata.is_file() => Ok(true),
        Ok(_) => Err(format!("{}: unexpected module file type", path.display())),
    }
}

fn import(item: syn::ItemUse) -> Unsupported<(String, Key)> {
    if public(&item.vis)? || item.leading_colon.is_some() {
        return Err("use a private import of a local function");
    }
    let mut path = Vec::new();
    let mut tree = item.tree;
    while let UseTree::Path(part) = tree {
        path.push(name(&part.ident)?);
        tree = *part.tree;
    }
    let (target, alias) = match tree {
        UseTree::Name(id) => (name(&id.ident)?, name(&id.ident)?),
        UseTree::Rename(pair) => (name(&pair.ident)?, name(&pair.rename)?),
        _ => return Err("import a single function by name"),
    };
    if alias == "_" || path.is_empty() {
        return Err("use a named import with an explicit module path");
    }
    path.push(target);
    Ok((alias, path))
}

impl Graph {
    fn define(&mut self, key: &Key, public: bool, kind: Kind) -> Result<(), String> {
        if self
            .symbols
            .insert(key.clone(), Symbol { public, kind })
            .is_some()
        {
            return Err(format!("duplicate name {}", key.join("::")));
        }
        Ok(())
    }

    fn load(&mut self, path: &Path, dir: &Path, parent: &[String]) -> Result<(), String> {
        let file = read_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Names(&mut self.reserved).visit_file(&file);
        self.collect(file.items, dir, parent)
    }

    fn collect(&mut self, items: Vec<Item>, dir: &Path, parent: &[String]) -> Result<(), String> {
        for item in items {
            match item {
                Item::Fn(f) => {
                    let key = child(parent, &f.sig.ident)?;
                    self.define(&key, public(&f.vis)?, Kind::Function(String::new()))?;
                    self.functions.push((key, f));
                }
                Item::Mod(m) => {
                    let key = child(parent, &m.ident)?;
                    let public = public(&m.vis)?;
                    if m.unsafety.is_some() || (public && parent.is_empty()) {
                        return Err(
                            "unsafe modules and public root modules require manual review".into(),
                        );
                    }
                    self.modules += 1;
                    if self.modules > MAX_MODULES || key.len() > MAX_DEPTH {
                        return Err("use at most 32 modules and 8 levels of nesting".into());
                    }
                    self.define(&key, public, Kind::Module)?;
                    let subdir = dir.join(name(&m.ident)?);
                    if let Some((_, items)) = m.content {
                        // Inline modules can have external children of their own.
                        exists(&subdir, true)?;
                        self.collect(items, &subdir, &key)?;
                    } else {
                        let flat = subdir.with_extension("rs");
                        let nested = subdir.join("mod.rs");
                        let path = match (
                            exists(&flat, false)?,
                            exists(&subdir, true)? && exists(&nested, false)?,
                        ) {
                            (true, false) => flat,
                            (false, true) => nested,
                            (true, true) => {
                                return Err(format!("ambiguous module {}", key.join("::")))
                            }
                            (false, false) => {
                                return Err(format!("missing module {}", key.join("::")))
                            }
                        };
                        self.load(&path, &subdir, &key)?;
                    }
                }
                Item::Use(item) => {
                    let (alias, target) = import(item)?;
                    let mut key = parent.to_vec();
                    key.push(alias);
                    self.define(&key, false, Kind::Import(target))?;
                }
                _ => {
                    return Err(
                        "only functions, local modules and named function imports can be converted"
                            .into(),
                    )
                }
            }
        }
        Ok(())
    }

    fn assign_names(&mut self) -> Result<BTreeMap<String, usize>, String> {
        if self.functions.is_empty() {
            return Err("expected at least one function".into());
        }
        let mut signatures = BTreeMap::new();
        for (key, function) in &self.functions {
            let mut emitted = key.join("_");
            if emitted.len() > 256 {
                return Err("shorten the module or function name".into());
            }
            if key.len() > 1 {
                let base = emitted.clone();
                let mut suffix = 0;
                while !self.reserved.insert(emitted.clone()) {
                    suffix += 1;
                    emitted = format!("{base}_{suffix}");
                }
            }
            signatures.insert(emitted.clone(), function.sig.inputs.len());
            self.symbols.get_mut(key).unwrap().kind = Kind::Function(emitted);
        }
        Ok(signatures)
    }

    fn resolve(&self, caller: &[String], path: &[String], allow_import: bool) -> Unsupported<&str> {
        let mut prefix = caller.to_vec();
        let mut parts = path;
        match parts.first().map(String::as_str) {
            Some("crate") => {
                prefix.clear();
                parts = &parts[1..];
            }
            Some("self") => parts = &parts[1..],
            Some("super") => {
                while parts.first().is_some_and(|s| s == "super") {
                    prefix.pop().ok_or("super refers above the crate root")?;
                    parts = &parts[1..];
                }
            }
            _ => (),
        }
        for (index, part) in parts.iter().enumerate() {
            prefix.push(part.clone());
            let symbol = self
                .symbols
                .get(&prefix)
                .ok_or("unknown module or function")?;
            let owner = &prefix[..prefix.len() - 1];
            if !symbol.public && !caller.starts_with(owner) {
                return Err("private module or function is inaccessible");
            }
            let last = index + 1 == parts.len();
            match &symbol.kind {
                Kind::Module if !last => (),
                Kind::Function(emitted) if last => return Ok(emitted),
                Kind::Import(target) if last && allow_import => {
                    return self.resolve(owner, target, false)
                }
                _ => return Err("expected a direct path to a local function"),
            }
        }
        Err("expected a function name")
    }
}

#[derive(Clone, Copy)]
pub(super) struct Context<'a> {
    pub(super) emitted: &'a str,
    parent: &'a [String],
    graph: &'a Graph,
}

impl Context<'_> {
    pub(super) fn private_helper(self) -> bool {
        !self.parent.is_empty()
    }

    pub(super) fn callee(self, path: &syn::ExprPath) -> Unsupported<String> {
        if path.qself.is_some() || path.path.leading_colon.is_some() {
            return Err("external or type-qualified paths require manual review");
        }
        let mut parts = Vec::new();
        for part in &path.path.segments {
            if !part.arguments.is_none() {
                return Err("generic calls require manual review");
            }
            parts.push(name(&part.ident)?);
        }
        self.graph
            .resolve(self.parent, &parts, true)
            .map(str::to_owned)
    }
}

pub(super) fn convert(path: &Path, checked: bool) -> Result<String, String> {
    let mut graph = Graph::default();
    exists(path, false)?;
    graph.load(path, path.parent().unwrap_or(Path::new(".")), &[])?;
    let signatures = graph.assign_names()?;
    // Check unused imports too. Resolve the target in the importing module.
    for (key, symbol) in &graph.symbols {
        if let Kind::Import(target) = &symbol.kind {
            graph
                .resolve(&key[..key.len() - 1], target, false)
                .map_err(|e| format!("use {}: {e}", target.join("::")))?;
        }
    }
    let mut output = String::new();
    for (key, function) in &graph.functions {
        let Kind::Function(emitted) = &graph.symbols[key].kind else {
            unreachable!()
        };
        let context = Context {
            emitted,
            parent: &key[..key.len() - 1],
            graph: &graph,
        };
        if !output.is_empty() {
            output.push('\n');
        }
        emit_function(function, checked, &signatures, Some(context), &mut output).map_err(|e| {
            format!(
                "function {} at line {}: {e}",
                key.join("::"),
                function.sig.ident.span().start().line
            )
        })?;
        if output.len() > MAX_OUTPUT {
            return Err("converted module exceeds 1 MiB".into());
        }
    }
    Ok(output)
}
