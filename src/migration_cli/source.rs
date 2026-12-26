//! Look for Rust constructs that need review without expanding macros or building.
use proc_macro2::Span;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};
use syn::visit::{self, Visit};

struct Source {
    path: PathBuf,
    modules: PathBuf,
}

impl Source {
    fn entry(path: PathBuf) -> Option<Self> {
        Some(Self {
            modules: path.parent()?.to_path_buf(),
            path,
        })
    }
}

pub(super) fn inspect<'a>(root: &Path, targets: impl IntoIterator<Item = &'a Path>) -> Vec<Value> {
    let mut pending = targets
        .into_iter()
        .filter_map(|path| Source::entry(path.to_path_buf()))
        .collect::<Vec<_>>();
    let mut seen = HashSet::new();
    let mut findings = BTreeMap::new();
    while let Some(Source { path, modules }) = pending.pop() {
        let display = path.strip_prefix(root).unwrap_or(&path);
        let Ok(canonical) = fs::canonicalize(&path) else {
            findings.insert((display.to_path_buf(), "Source file unavailable"), 0);
            continue;
        };
        if !canonical.starts_with(root) || !canonical.is_file() {
            findings.insert(
                (
                    display.to_path_buf(),
                    "Source file outside the workspace or not a regular file",
                ),
                0,
            );
            continue;
        }
        if !seen.insert(canonical.clone()) {
            continue;
        }
        let display = canonical.strip_prefix(root).expect("workspace source");
        let Ok(input) = fs::read_to_string(&canonical) else {
            findings.insert((display.to_path_buf(), "Source file could not be read"), 0);
            continue;
        };
        let syntax = match syn::parse_file(&input) {
            Ok(syntax) => syntax,
            Err(error) => {
                findings.insert(
                    (display.to_path_buf(), "Rust syntax could not be parsed"),
                    error.span().start().line,
                );
                continue;
            }
        };
        let mut scanner = Scanner {
            modules,
            source_directory: path.parent().unwrap_or(root),
            inline: false,
            pending: &mut pending,
            findings: BTreeMap::new(),
        };
        scanner.visit_file(&syntax);
        for (kind, line) in scanner.findings {
            findings.insert((display.to_path_buf(), kind), line);
        }
    }
    findings
        .into_iter()
        .map(|((path, kind), line)| {
            json!({"path": path.to_string_lossy(), "line": (line > 0).then_some(line), "kind": kind})
        })
        .collect()
}

struct Scanner<'a> {
    modules: PathBuf,
    source_directory: &'a Path,
    inline: bool,
    pending: &'a mut Vec<Source>,
    findings: BTreeMap<&'static str, usize>,
}

impl Scanner<'_> {
    // Report the source path itself. A renamed import may hide the original
    // synchronization API at every call site.
    fn review_import(&mut self, root: &syn::Ident, tree: &syn::UseTree) {
        match tree {
            syn::UseTree::Path(next) => self.review_concurrency(root, &next.ident),
            syn::UseTree::Name(next) => self.review_concurrency(root, &next.ident),
            syn::UseTree::Rename(next) => self.review_concurrency(root, &next.ident),
            syn::UseTree::Group(group) => {
                for item in &group.items {
                    self.review_import(root, item);
                }
            }
            _ => {}
        }
    }

    fn review_concurrency(&mut self, root: &syn::Ident, module: &syn::Ident) {
        if ((root == "std" || root == "core") && (module == "sync" || module == "thread"))
            || (root == "tokio" && (module == "sync" || module == "task"))
        {
            self.record("Threads and synchronization", module.span());
        }
    }

    fn record(&mut self, kind: &'static str, at: Span) {
        let line = at.start().line;
        let first = self.findings.entry(kind).or_insert(line);
        *first = (*first).min(line);
    }
}

impl<'ast> Visit<'ast> for Scanner<'_> {
    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        let ident = module.ident.to_string();
        let name = ident.strip_prefix("r#").unwrap_or(&ident);
        let explicit = module.attrs.iter().find_map(|attribute| {
            if !attribute.path().is_ident("path") {
                return None;
            }
            let syn::Meta::NameValue(named) = &attribute.meta else {
                return None;
            };
            let syn::Expr::Lit(literal) = &named.value else {
                return None;
            };
            let syn::Lit::Str(path) = &literal.lit else {
                return None;
            };
            Some(path.value())
        });
        if module.content.is_some() {
            let child = self.modules.join(explicit.as_deref().unwrap_or(name));
            let original = std::mem::replace(&mut self.modules, child);
            let inline = std::mem::replace(&mut self.inline, true);
            visit::visit_item_mod(self, module);
            self.inline = inline;
            self.modules = original;
            return;
        }
        if let Some(explicit) = explicit {
            let directory = if self.inline {
                &self.modules
            } else {
                self.source_directory
            };
            if let Some(source) = Source::entry(directory.join(explicit)) {
                self.pending.push(source);
            }
            return;
        }
        let modules = self.modules.join(name);
        let file = self.modules.join(format!("{name}.rs"));
        let index = modules.join("mod.rs");
        let path = match (file.is_file(), index.is_file()) {
            (true, false) => file,
            (false, true) => index,
            _ => {
                self.record("Module source missing or ambiguous", module.ident.span());
                return;
            }
        };
        self.pending.push(Source { path, modules });
    }

    fn visit_signature(&mut self, function: &'ast syn::Signature) {
        if let syn::Safety::Unsafe(keyword) = &function.safety {
            self.record("Unsafe code", keyword.span);
        }
        if let Some(keyword) = &function.asyncness {
            self.record("Async code", keyword.span);
        }
        visit::visit_signature(self, function);
    }

    fn visit_trait_bound(&mut self, bound: &'ast syn::TraitBound) {
        if let Some(first) = bound.path.segments.first() {
            self.record("Trait bounds", first.ident.span());
        }
        visit::visit_trait_bound(self, bound);
    }

    fn visit_type_fn_ptr(&mut self, pointer: &'ast syn::TypeFnPtr) {
        if let Some(keyword) = &pointer.unsafety {
            self.record("Unsafe code", keyword.span);
        }
        visit::visit_type_fn_ptr(self, pointer);
    }

    fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
        if let syn::StaticMutability::Mut(keyword) = &item.mutability {
            self.record("Mutable global state", keyword.span);
        }
        visit::visit_item_static(self, item);
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        let mut parts = path.segments.iter();
        if let (Some(root), Some(module)) = (parts.next(), parts.next()) {
            self.review_concurrency(&root.ident, &module.ident);
        }
        visit::visit_path(self, path);
    }

    fn visit_use_path(&mut self, path: &'ast syn::UsePath) {
        self.review_import(&path.ident, &path.tree);
        visit::visit_use_path(self, path);
    }

    fn visit_item_trait(&mut self, declaration: &'ast syn::ItemTrait) {
        self.record("Traits and trait implementations", declaration.ident.span());
        if let Some(keyword) = &declaration.unsafety {
            self.record("Unsafe code", keyword.span);
        }
        visit::visit_item_trait(self, declaration);
    }

    fn visit_item_impl(&mut self, implementation: &'ast syn::ItemImpl) {
        if implementation.trait_.is_some() {
            self.record(
                "Traits and trait implementations",
                implementation.impl_token.span,
            );
        }
        if let Some(keyword) = &implementation.unsafety {
            self.record("Unsafe code", keyword.span);
        }
        visit::visit_item_impl(self, implementation);
    }

    fn visit_expr_unsafe(&mut self, expression: &'ast syn::ExprUnsafe) {
        self.record("Unsafe code", expression.unsafe_token.span);
        visit::visit_expr_unsafe(self, expression);
    }

    fn visit_expr_async(&mut self, expression: &'ast syn::ExprAsync) {
        self.record("Async code", expression.async_token.span);
        visit::visit_expr_async(self, expression);
    }

    fn visit_type_ptr(&mut self, pointer: &'ast syn::TypePtr) {
        self.record("Raw pointers", pointer.star_token.span);
        visit::visit_type_ptr(self, pointer);
    }

    fn visit_item_foreign_mod(&mut self, module: &'ast syn::ItemForeignMod) {
        if let Some(keyword) = &module.unsafety {
            self.record("Unsafe code", keyword.span);
        }
        visit::visit_item_foreign_mod(self, module);
    }

    fn visit_abi(&mut self, abi: &'ast syn::Abi) {
        self.record("Foreign-function ABI", abi.extern_token.span);
        visit::visit_abi(self, abi);
    }

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        if let Some(first) = invocation.path.segments.first() {
            self.record("Macro definitions or invocations", first.ident.span());
        }
        visit::visit_macro(self, invocation);
    }

    fn visit_lifetime(&mut self, lifetime: &'ast syn::Lifetime) {
        self.record("Explicit lifetimes", lifetime.ident.span());
        visit::visit_lifetime(self, lifetime);
    }

    fn visit_const_param(&mut self, parameter: &'ast syn::ConstParam) {
        self.record("Const generics", parameter.ident.span());
        visit::visit_const_param(self, parameter);
    }
}
