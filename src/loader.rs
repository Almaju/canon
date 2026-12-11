use crate::ast::{
    extract_receiver_from_params, resolve_new_syntax, Block, Expr, ExternWasm, FormatLitPart,
    FunctionDef, HtmlLitPart, Ident, Item, JsonLitPart, MatchArm, Module, Param, TypeExpr,
};
use crate::bindgen;
use crate::error::{CanonError, Result, Span};

use crate::lexer::Scanner;
use crate::parser::Parser;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Walk `items` and rewrite function-type aliases into real
/// `Item::Function`s with `extern_wasm` populated, when the file is a
/// binding file — recognized by *shape and path*, never by a header.
/// `seed_urn` is the WIT interface URN the
/// file's vendored path spells (`deps/<ns>/<name>@<ver>/<iface>.can`),
/// and `None` means the file is ordinary source and nothing is
/// rewritten.
///
/// Rewrite rules, given a seed:
///   * A camelCase alias whose first parameter is a resource declared
///     in the same file (`X = Handle`) is that resource's method —
///     `set = (Headers * String * String) -> Headers` derives
///     `#[method]headers.set`. This is the one surviving camelCase
///     form: a resource method's receiver has no constructed-type
///     identity, so the string-anchored spelling can't express it yet.
///   * A PascalCase alias named exactly like an in-file resource is
///     its constructor — `Headers = () -> Headers` derives
///     `#[constructor]headers`.
///   * Any other camelCase alias is left alone, so the checker rejects
///     it (camelCase names are not allowed): plain interface functions
///     are written as string-anchored constructors.
///   * Any other PascalCase function-type alias stays an ordinary
///     callback type (`Handler = (Request) -> Response`) — hijacking
///     it into an extern would corrupt vendored Canon-source packages.
///     The case distinction is already load-bearing in the language
///     (types vs. functions).
///   * The first product component becomes the receiver for camelCase
///     declarations; PascalCase declarations and zero-arg functions
///     skip the receiver extraction.
///   * Async-ness is read off the return type: a function whose return
///     is `Future<T>` is async (the canonical-ABI lowering uses
///     `[async-lower]`); everything else is sync. No `async` keyword.
///     This keeps the source consistent with the principle "types tell
///     the story" — the function's effect is visible in its signature.
///
/// Public so tests can drive the rewrite with a synthetic seed,
/// exactly as the loader does for a vendored path.
pub fn apply_bindings(items: &mut [Item], seed_urn: Option<&str>) {
    let Some(base) = seed_urn else { return };

    // ── New form: string-anchored constructors ───────────────────────
    // A binding is written as an ordinary anonymous constructor whose
    // body is a single string literal naming the WIT fragment:
    //
    //     Float => Json { "from-float" }
    //     File => Read { "read" }
    //     Headers * String * String => Headers { "[method]fields.set" }
    //     Int => ExitWithCode { "exit-with-code" }
    //
    // This is valid, checkable Canon (a constructor family member with a
    // real body) — the loader lifts it into an extern by reading the WIT
    // fragment straight from the string, so there is no camelCase-to-kebab
    // derivation and no packaging vocabulary. The item is already an
    // `Item::Function` (the parser builds anonymous constructors eagerly);
    // we set `extern_wasm`, unwrap any `Future<T>` return for async, and
    // clear the body. `resolve_new_syntax` (run next) then normalises it
    // into a `Self`-constructor exactly like a hand-written one, so it
    // registers the same commutative `(Param, Type)` keys and dispatches
    // through the shared extern-call path.
    for item in items.iter_mut() {
        let Item::Function(func) = item else { continue };
        if !func.anonymous || func.extern_wasm.is_some() {
            continue;
        }
        let Some(fragment) = single_string_body(&func.body) else {
            continue;
        };
        let path = format!("{base}#{fragment}");
        let is_async = match &func.return_ty {
            TypeExpr::Named { name, generics, .. } if name == "Future" && generics.len() == 1 => {
                func.return_ty = generics[0].clone();
                true
            }
            _ => false,
        };
        func.extern_wasm = Some(ExternWasm { path, is_async });
        func.body = Block {
            exprs: Vec::new(),
            span: func.body.span,
        };
        // Normalise into a `Self`-constructor here rather than leaving it
        // to `resolve_new_syntax`: that pass only renames a constructor
        // whose target type is declared in the *same* file, but a binding
        // routinely constructs a type owned by a sibling wrapper
        // (`Float => Number` in a binding beside the type's wrapper).
        // Doing it unconditionally here is what
        // makes the extern register its commutative `(Param, Type)` key
        // (see `is_self_ctor` in codegen), so `Float -> Json` at a call
        // site resolves to the extern instead of a bare newtype wrap.
        // `Unit`-drop and product-flatten mirror `resolve_new_syntax`.
        if func.params.len() == 1 {
            if let TypeExpr::Named { name, generics, .. } = &func.params[0].ty {
                if name == "Unit" && generics.is_empty() {
                    func.params.clear();
                }
            }
        }
        if func.params.len() == 1 {
            if let TypeExpr::Product { fields, .. } = func.params[0].ty.clone() {
                func.params = fields
                    .into_iter()
                    .map(|ty| Param {
                        span: ty.span(),
                        ty,
                    })
                    .collect();
            }
        }
        func.receiver = Some(func.name.clone());
        func.name = Ident {
            name: "Self".to_string(),
            span: func.name.span,
        };
        func.anonymous = false;
    }

    // Resource types declared in this file (`X = Handle` newtypes).
    // The rules consult them to spell WIT resource fragments
    // (`[method]`, `[constructor]`) mechanically.
    let resources: HashSet<String> = items
        .iter()
        .filter_map(|item| match item {
            Item::TypeDef(td) => match &td.body {
                TypeExpr::Named { name, generics, .. }
                    if name == "Handle" && generics.is_empty() =>
                {
                    Some(td.name.name.clone())
                }
                _ => None,
            },
            _ => None,
        })
        .collect();

    for item in items.iter_mut() {
        let Item::TypeDef(td) = item else { continue };
        let TypeExpr::Function {
            generic_params,
            params,
            return_ty,
            ..
        } = &td.body
        else {
            continue;
        };

        let starts_lower = td.name.name.chars().next().is_some_and(char::is_lowercase);

        let path = if starts_lower {
            // A resource-typed first input (bare, or leading a product)
            // marks a resource method. Any other camelCase alias stays
            // a TypeDef, which the checker rejects — plain interface
            // functions are written as string-anchored constructors,
            // never camelCase aliases.
            let first_input = params.first().map(|p| match p {
                TypeExpr::Product { fields, .. } => &fields[0],
                other => other,
            });
            let Some(TypeExpr::Named { name: res, .. }) = first_input else {
                continue;
            };
            if !resources.contains(res) {
                continue;
            }
            // A bare resource parameter spells the `[method]` fragment;
            // a product-led method keeps the plain fragment (the http
            // handler intrinsics are compiled natively by method name,
            // so only the `wasi:http/types` namespace is load-bearing).
            let fragment = match params.first() {
                Some(TypeExpr::Named { .. }) => format!(
                    "[method]{}.{}",
                    bindgen::camel_to_kebab(res),
                    bindgen::camel_to_kebab(&td.name.name),
                ),
                _ => bindgen::camel_to_kebab(&td.name.name),
            };
            format!("{base}#{fragment}")
        } else if resources.contains(&td.name.name) {
            // A PascalCase alias named like an in-file resource is its
            // constructor.
            format!(
                "{}#[constructor]{}",
                base,
                bindgen::camel_to_kebab(&td.name.name),
            )
        } else {
            // Any other PascalCase alias stays a type alias (the
            // ordinary Canon callback-type syntax).
            continue;
        };

        let new_params: Vec<Param> = params
            .iter()
            .map(|t| Param {
                ty: t.clone(),
                span: t.span(),
            })
            .collect();

        let (receiver, final_params) = if !starts_lower || new_params.is_empty() {
            // PascalCase declarations (constructors) and zero-arg
            // functions don't take a receiver — the parser does the
            // same for ordinary FunctionDefs.
            (None, new_params)
        } else {
            extract_receiver_from_params(new_params)
        };

        let body_span = Span::new(td.span.end, td.span.end, td.span.line, td.span.column)
            .with_file(td.span.file);
        // Async detection: a `Future<T>` return type marks the function
        // as async at the canonical-ABI level. We *unwrap* the Future
        // here so `func.return_ty` carries the WIT-canonical return
        // type `T` — the codegen consumes that for the canonical-ABI
        // signature, and `auto_await::collect_method_returns` re-wraps
        // when `is_async` is set so its static-type analysis still sees
        // `Future<T>` at call sites.
        let (return_ty_unwrapped, is_async) = match return_ty.as_ref() {
            TypeExpr::Named { name, generics, .. } if name == "Future" && generics.len() == 1 => {
                (generics[0].clone(), true)
            }
            other => (other.clone(), false),
        };
        let new_func = FunctionDef {
            receiver,
            name: td.name.clone(),
            generic_params: generic_params.clone(),
            params: final_params,
            return_ty: return_ty_unwrapped,
            body: Block {
                exprs: Vec::new(),
                span: body_span,
            },
            extern_wasm: Some(ExternWasm { path, is_async }),
            anonymous: false,
            span: td.span,
        };
        *item = Item::Function(new_func);
    }
}

/// If `block` is exactly one expression and that expression is a plain
/// (non-interpolated) string literal, return its value — the WIT
/// fragment a string-anchored binding constructor names. Anything else
/// (real logic, an interpolation, multiple statements) is not a binding
/// anchor and is left alone.
fn single_string_body(block: &Block) -> Option<String> {
    match block.exprs.as_slice() {
        [Expr::StringLit { value, .. }] => Some(value.clone()),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Bundled packages
// ---------------------------------------------------------------------------
//
// The shipped packages are baked into the compiler binary at build time by
// `build.rs`, which walks `packages/` and emits a flat registry as
// `bundled_packages.rs` — drop a new file under `packages/<ns>/<pkg>/` and
// the next `cargo build` picks it up. Only the prelude (`canon`) is reached
// by name resolution; every other bundled package is a source for
// `canon add`, which vendors it into a project's `deps/`.

/// One package shipped with the compiler.
#[derive(Debug, Clone, Copy)]
pub struct BundledPackage {
    /// Canonical name, e.g. `"canon"` (the stdlib) or `"acme/http-kit"`, derived from the package's
    /// directory path under `packages/<namespace>/<package>/`.
    pub name: &'static str,
    /// Every `.can` file under the package root, sorted alphabetically by
    /// package-relative path.
    pub files: &'static [BundledFile],
}

/// One file inside a bundled package.
#[derive(Debug, Clone, Copy)]
pub struct BundledFile {
    /// Path relative to the package root, e.g. `"clocks/monotonic_clock.can"`.
    /// Always uses `/` separators.
    pub path: &'static str,
    /// The file's source, embedded at build time via `include_str!`.
    pub source: &'static str,
    /// Build-time absolute path. Used by the LSP for go-to-definition when
    /// the binary is run against its source tree. For an installed binary
    /// this path won't exist on the user's filesystem; the LSP must cope
    /// (same caveat as the previous `CARGO_MANIFEST_DIR` baked-in path).
    pub abs_path: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/bundled_packages.rs"));

/// The one bundled package every program sees without vendoring it: the
/// standard library. Its names are global; the other bundled packages'
/// names reach a program only through its `deps/` tree.
pub const PRELUDE: &str = "canon";

/// The prelude file whose source `path` is, when the compiler runs
/// beside its own source tree: `BundledFile::abs_path` is where
/// `build.rs` read the file, so a local candidate at that path is the
/// bundled file itself, not a second declaration of its names. The
/// prelude's tree is then checked and tested in place like any package
/// — its bindings still lifted, its versioned paths still URNs, because
/// the bundled copy is the one that loads. Only the prelude: a bundled
/// file resolves its references against the prelude alone, so an
/// ecosystem package's tree loads as the local files it is.
fn bundled_twin(path: &Path) -> Option<(&'static BundledPackage, &'static BundledFile)> {
    static TWINS: OnceLock<HashMap<PathBuf, (usize, usize)>> = OnceLock::new();
    let twins = TWINS.get_or_init(|| {
        let mut map = HashMap::new();
        for (pi, pkg) in BUNDLED_PACKAGES.iter().enumerate() {
            if pkg.name != PRELUDE {
                continue;
            }
            for (fi, file) in pkg.files.iter().enumerate() {
                if let Ok(abs) = Path::new(file.abs_path).canonicalize() {
                    map.insert(abs, (pi, fi));
                }
                // A `src/` file shadows its `bindgen/` twin in the bundle
                // (`build.rs`); on disk both exist, so the shadowed file
                // is the shadowing one too.
                let shadowed = Path::new(file.abs_path)
                    .to_string_lossy()
                    .strip_suffix(&format!("/src/{}", file.path))
                    .map(|root| format!("{root}/bindgen/{}", file.path));
                if let Some(abs) = shadowed.and_then(|p| Path::new(&p).canonicalize().ok()) {
                    map.entry(abs).or_insert((pi, fi));
                }
            }
        }
        map
    });
    let canonical = path.canonicalize().ok()?;
    let &(pi, fi) = twins.get(&canonical)?;
    Some((&BUNDLED_PACKAGES[pi], &BUNDLED_PACKAGES[pi].files[fi]))
}

/// Find a bundled package by its canonical name (`"canon"`).
pub fn bundled_package(name: &str) -> Option<&'static BundledPackage> {
    BUNDLED_PACKAGES.iter().find(|p| p.name == name)
}

/// Find a specific file inside a bundled package.
pub fn bundled_file(pkg: &BundledPackage, rel_path: &str) -> Option<&'static BundledFile> {
    pkg.files.iter().find(|f| f.path == rel_path)
}

/// Resolve a package path (`a/b/c/…/Z`, e.g. `canon/Json`) against
/// the bundled packages. Only the JSON prelude and tooling use this
/// path-shaped lookup now — ordinary references resolve by name via
/// `bundled_decl_matches`.
///
/// Returns the matching file plus the owning package, or `None` if no
/// bundled package's name is a prefix of `use_path`.
///
/// The matching rule mirrors what the local-file loader does for
/// directories: walk the trailing segments as a path within the package,
/// kebab-casing the final type-name segment to find its `.can` file.
pub fn resolve_bundled_use(
    use_path: &str,
) -> Option<(&'static BundledPackage, &'static BundledFile)> {
    // Two-segment package prefix: `<namespace>/<package>`.
    // Longest bundled-package name that is a proper prefix of the path
    // (`canon/Json` → package `canon`; `canon/wasi/clocks/…` would prefer
    // a `canon/wasi` package over `canon` if both existed).
    let (pkg, rest_str) = BUNDLED_PACKAGES
        .iter()
        .filter_map(|p| {
            use_path
                .strip_prefix(p.name)
                .and_then(|r| r.strip_prefix('/'))
                .map(|r| (p, r))
        })
        .max_by_key(|(p, _)| p.name.len())?;
    if rest_str.is_empty() {
        return None;
    }

    // Walk the remaining segments. Intermediate ones are directory names
    // (kept as-is, no case translation); the final segment is the type or
    // file name and gets kebab-cased before we append `.can`.
    let segments: Vec<&str> = rest_str.split('/').collect();
    let rest = &segments[..];
    let (last, dirs) = rest.split_last()?;
    let mut rel = String::new();
    for d in dirs {
        rel.push_str(d);
        rel.push('/');
    }
    let stem = if last.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
        kebab_case(last)
    } else {
        // Already a snake_case or kebab-case path segment — use directly.
        // This covers `use canon/wasi/clocks/monotonic_clock`.
        (*last).to_string()
    };
    rel.push_str(&stem);
    rel.push_str(".can");

    let file = bundled_file(pkg, &rel)?;
    Some((pkg, file))
}

// ---------------------------------------------------------------------------
// Module loading
// ---------------------------------------------------------------------------

pub struct LoadResult {
    pub module: Module,
    /// Index in `module.items` where items declared in the entry file
    /// begin. Items before this index were pulled in by reference
    /// discovery and are exempt from per-file ordering rules.
    pub entry_items_start: usize,
    /// Every user-authored source file that contributed to this module,
    /// in load order. Bundled package files are deliberately excluded —
    /// they ship with the compiler and aren't the user's responsibility
    /// to format. The entry file is always the first element.
    pub local_sources: Vec<LoadedSource>,
    /// Errors from the generic-instantiation pass (`monomorph::expand`),
    /// reported through `check_loaded` alongside the checker's own.
    pub expand_errors: Vec<CanonError>,
}

/// A user-authored Canon source file as the loader saw it on disk.
/// Used by the pipeline to enforce canonical formatting (see
/// `enforce_format` in `main.rs`).
#[derive(Debug, Clone)]
pub struct LoadedSource {
    pub path: PathBuf,
    pub source: String,
}

struct LoadCtx {
    seen: HashSet<PathBuf>,
    /// Deduplicates bundled imports so a single package is loaded once even
    /// when multiple files transitively reference it. Keyed by absolute
    /// bundled file path (`pkg.name + "/" + file.path`).
    seen_bundled: HashSet<String>,
    items: Vec<Item>,
    /// The package each entry of `items` came from, index for index.
    origins: Vec<Origin>,
    /// Every top-level name (type or function) defined by an item loaded
    /// so far — plus the names of the file currently being processed,
    /// which are registered *before* its references are resolved so that
    /// mutually-referencing files don't chase each other. Reference
    /// discovery consults this set before searching any root.
    defined: HashSet<String>,
    /// Subset of `defined` contributed by *bundled* files. A name
    /// defined only by loaded stdlib modules must not block discovery:
    /// several bundled files can declare the same constructor family
    /// (`Ge` in int.can / float.can / string.can), and whichever loads
    /// first — a prelude injection, an earlier reference — must not
    /// hide the siblings from later references. Only user-defined
    /// names shadow, so only they skip discovery.
    defined_bundled: HashSet<String>,
    /// Subset of `defined` limited to *type* declarations. A prelude
    /// module (`Html`, `Json`, `Int`) is skipped only when its name is a
    /// user-defined **type** — not merely when something *constructs* it
    /// (`Model => Html` registers the function name `Html`, but does not
    /// redefine the prelude type). Keeping the type view separate avoids a
    /// constructor of `Html` suppressing the `html.can` auto-load.
    defined_types: HashSet<String>,
    /// `defined_types` for each vendored package, by its name: a
    /// dependency's own type declarations, which its files resolve to
    /// before anything outside the package.
    dep_types: HashMap<String, HashSet<String>>,
    /// Lazily-built recursive file-stem indexes for local project trees,
    /// keyed by the directory the scan was rooted at. See
    /// `local_stem_index`.
    local_stems: HashMap<PathBuf, HashMap<String, Vec<PathBuf>>>,
    /// Lazily-built declaration index over `<project_root>/bindgen/`:
    /// declared name → declaring files.
    bindgen_decls: Option<HashMap<String, Vec<PathBuf>>>,
    /// Lazily-built declaration index over the project's `deps/` tree.
    deps_decls: Option<HashMap<String, Vec<PathBuf>>>,
    /// References that resolved nowhere, paired with a local `.can` that
    /// *declares* the name. Resolution is name → file, so a file no
    /// reference can name is never read and its constructors never
    /// exist. Recorded here rather than reported on the spot: a name
    /// declared alongside others in an already-loaded file resolves
    /// fine, and only the finished module can tell the two apart.
    unnamed_decls: Vec<(String, Span, PathBuf)>,
    /// Lazily-built declaration index over the local tree, rooted at the
    /// project root (or the entry's directory). Only built when a
    /// reference resolves nowhere.
    local_decls: Option<HashMap<String, Vec<PathBuf>>>,
    /// User-authored sources accumulated during load (entry + transitive
    /// local imports). Mirrors `seen` but keeps each file's full
    /// text so callers can validate canonical formatting later.
    local_sources: Vec<LoadedSource>,
    /// Root of the project that contains the entry file, identified by
    /// the nearest ancestor directory carrying a structural project
    /// marker (a `src/` tree of `.can` files, `wit/`, `bindgen/`, or
    /// `deps/`). `None`
    /// when the entry is a loose `.can` file outside any project (in that
    /// case references resolve via the local tree and bundled packages
    /// only).
    ///
    /// When set, reference discovery consults `<project_root>/bindgen/` —
    /// where `canon install` writes the bindings materialized from the
    /// project's `wit/` sources.
    project_root: Option<PathBuf>,
    /// Canonicalized path of the project's vendored-dependency tree
    /// (`<root>/deps/`, see modules & packages (docs/src/spec/modules.md)),
    /// when it exists on disk. The
    /// root is the project root when there is one, otherwise the entry
    /// file's directory — so a loose file next to a `deps/` tree still
    /// resolves it.
    ///
    /// `Some` enables two things: reference discovery resolves names
    /// against the `deps/` tree, and `load_into` recognizes files under
    /// this prefix as vendored, deriving each top-level file's binding
    /// URN from its path (identity lives in the path, not a directive).
    deps_dir: Option<PathBuf>,
    /// Canonicalized `<project_root>/bindgen/` — the directory
    /// `canon install` materializes into. Same versioned layout and
    /// path-derived binding rules as `deps_dir`; the separate root
    /// keeps installed-binding and vendored-dependency trees apart.
    bindgen_dir: Option<PathBuf>,
}

/// Walk up from `start` looking for the nearest project root — a
/// directory carrying one of the structural markers: a `src/` tree of
/// `.can` files, or a `wit/`, `bindgen/`, or `deps/` tree (see
/// `install::is_project_root`; there is no manifest file). Returns
/// that directory, or `None` if the walk reaches the filesystem root
/// without finding one. Used to anchor the `bindgen/` lookup so a
/// project's installed bindings are reachable from any source file
/// beneath the project root.
fn find_project_root(start: &Path) -> Option<PathBuf> {
    crate::install::find_project_root(start)
}

/// Loads a single-file program held in memory rather than on disk —
/// the docs playground, where the source is a text area and there is no
/// filesystem to resolve against (`src/playground.rs`).
///
/// Reference discovery still runs, but rooted at `path`'s parent, which
/// for a bare file name is the empty path: no local file resolves, so
/// every name must come from the bundled packages. That is exactly the
/// surface a one-file program has. Nothing reads `path` — it is the name
/// diagnostics are reported against.
/// A reference that resolved nowhere, is still missing from the finished
/// module, and names something a local file declares: resolution is
/// name → file, so that file was never read and its constructors never
/// existed. Confirming against the module is what makes this precise — a
/// name declared alongside others in a file some *other* reference
/// already pulled in is present here, and drops out.
///
/// Reported from the loader so it *replaces* the checker's "no method
/// `X` on type `Y`", which describes the call site rather than the file
/// that was skipped.
fn unnamed_decl_error(module: &Module, unnamed: &[(String, Span, PathBuf)]) -> Result<()> {
    if unnamed.is_empty() {
        return Ok(());
    }
    // What the finished module provides: top-level names plus the
    // variants declared inside unions, which are referable but are not
    // items of their own.
    let mut provided: HashSet<&str> = HashSet::new();
    for item in &module.items {
        match item {
            Item::Function(f) => {
                provided.insert(f.name.name.as_str());
            }
            Item::TypeDef(t) => {
                provided.insert(t.name.name.as_str());
                if let TypeExpr::Union { variants, .. } = &t.body {
                    for v in variants {
                        if let TypeExpr::Named { name, .. } = v {
                            provided.insert(name.as_str());
                        }
                    }
                }
            }
        }
    }
    let Some((name, span, path)) = unnamed.iter().find(|(name, _, _)| {
        // Builtin vocabulary (`First`, `Length`, `Sum`, …) resolves
        // without a file and never appears among the module's items, so
        // a sibling that happens to declare the same name proves
        // nothing.
        !provided.contains(name.as_str()) && crate::ast::builtin_method_alias(name).is_none()
    }) else {
        return Ok(());
    };
    let shown = std::env::current_dir()
        .ok()
        .and_then(|cwd| path.strip_prefix(cwd).ok().map(Path::to_path_buf))
        .unwrap_or_else(|| path.clone());
    Err(CanonError::CheckError {
        message: format!(
            "`{name}` is declared in `{}`, but nothing loads that file: a reference resolves \
             name → file, and no reference names a type it declares. Rename it to `{}.can`, \
             or reference one of its types.",
            shown.display(),
            kebab_case(name),
        ),
        span: *span,
    })
}

pub fn load_text(path: &Path, source: &str) -> Result<LoadResult> {
    let mut ctx = LoadCtx {
        seen: HashSet::new(),
        seen_bundled: HashSet::new(),
        items: Vec::new(),
        origins: Vec::new(),
        defined: HashSet::new(),
        defined_bundled: HashSet::new(),
        defined_types: HashSet::new(),
        dep_types: HashMap::new(),
        local_stems: HashMap::new(),
        bindgen_decls: None,
        deps_decls: None,
        unnamed_decls: Vec::new(),
        local_decls: None,
        local_sources: vec![LoadedSource {
            path: path.to_path_buf(),
            source: source.to_string(),
        }],
        project_root: None,
        deps_dir: None,
        bindgen_dir: None,
    };
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    let mut entry_items_start = load_entry_source(source, dir, &mut ctx, file_id_of(path))?;
    let mut module = Module {
        items: ctx.items,
        span: Span::default(),
        wit: None,
    };
    qualify_shadowed(&mut module.items, &ctx.origins)?;
    unnamed_decl_error(&module, &ctx.unnamed_decls)?;
    let (mut expand_errors, minted) = crate::monomorph::expand(&mut module);
    entry_items_start += minted;
    crate::checker::auto_await::transform(&mut module);
    expand_errors.extend(crate::checker::try_plan::plan(&mut module));
    Ok(LoadResult {
        module,
        entry_items_start,
        local_sources: ctx.local_sources,
        expand_errors,
    })
}

pub fn load_module(entry: &Path) -> Result<LoadResult> {
    let canonical = entry.canonicalize().map_err(|err| CanonError::CheckError {
        message: format!("could not resolve `{}`: {}", entry.display(), err),
        span: Span::default(),
    })?;
    let dir = canonical.parent().unwrap_or_else(|| Path::new("."));
    let project_root = find_project_root(dir);
    let deps_dir = project_root
        .as_deref()
        .unwrap_or(dir)
        .join("deps")
        .canonicalize()
        .ok();
    let bindgen_dir = project_root
        .as_ref()
        .map(|root| root.join("bindgen"))
        .and_then(|p| p.canonicalize().ok());
    let mut ctx = LoadCtx {
        seen: HashSet::new(),
        seen_bundled: HashSet::new(),
        items: Vec::new(),
        origins: Vec::new(),
        defined: HashSet::new(),
        defined_bundled: HashSet::new(),
        defined_types: HashSet::new(),
        dep_types: HashMap::new(),
        local_stems: HashMap::new(),
        bindgen_decls: None,
        deps_decls: None,
        unnamed_decls: Vec::new(),
        local_decls: None,
        local_sources: Vec::new(),
        project_root,
        deps_dir,
        bindgen_dir,
    };
    let source = fs::read_to_string(&canonical).map_err(|err| CanonError::CheckError {
        message: format!("could not read `{}`: {}", canonical.display(), err),
        span: Span::default(),
    })?;
    ctx.seen.insert(canonical.to_path_buf());
    ctx.local_sources.push(LoadedSource {
        path: canonical.to_path_buf(),
        source: source.clone(),
    });
    let mut entry_items_start = load_entry_source(&source, dir, &mut ctx, file_id_of(&canonical))?;
    let span = Span::default();
    let mut module = Module {
        items: ctx.items,
        span,
        wit: project_wit(ctx.project_root.as_deref())?,
    };
    qualify_shadowed(&mut module.items, &ctx.origins)?;
    // Generic instantiation, then auto-await: insert implicit
    // `Expr::Await` nodes wherever a `Future<T>` value is used in a
    // position that expects `T`. Both run before the checker so type
    // comparisons see the post-rewrite tree.
    unnamed_decl_error(&module, &ctx.unnamed_decls)?;
    let (mut expand_errors, minted) = crate::monomorph::expand(&mut module);
    entry_items_start += minted;
    crate::checker::auto_await::transform(&mut module);
    expand_errors.extend(crate::checker::try_plan::plan(&mut module));
    Ok(LoadResult {
        module,
        entry_items_start,
        local_sources: ctx.local_sources,
        expand_errors,
    })
}

/// The WIT a project's bindings import: each source directly under its
/// `wit/`, parsed as `canon install` parses it and merged over the
/// vendored WASI. `None` when the project declares none.
fn project_wit(root: Option<&Path>) -> Result<Option<std::sync::Arc<wit_parser::Resolve>>> {
    let Some(dir) = root.map(|r| r.join("wit")).filter(|d| d.is_dir()) else {
        return Ok(None);
    };
    let mut entries: Vec<PathBuf> = fs::read_dir(&dir)
        .map(|it| it.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    entries.retain(|p| {
        !p.file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'))
    });
    entries.sort();
    let mut resolve = crate::codegen::vendored_resolve().clone();
    for entry in &entries {
        let wit_error = |err: String| CanonError::CheckError {
            message: format!("`{}`: {err}", entry.display()),
            span: Span::default(),
        };
        let source = bindgen::parse_input(entry).map_err(|e| wit_error(e.to_string()))?;
        resolve
            .merge(source)
            .map_err(|e| wit_error(format!("{e:#}")))?;
    }
    Ok(Some(std::sync::Arc::new(resolve)))
}

/// Same as `load_source`, but returns the index in `ctx.items` where the
/// entry file's own items begin. Used by the checker to scope per-file
/// ordering rules to user-authored code. The entry file is never a
/// bindgen file by construction, so no URN patching applies.
fn load_entry_source(source: &str, dir: &Path, ctx: &mut LoadCtx, file: u32) -> Result<usize> {
    let mut scanner = Scanner::in_file(source, file);
    let tokens = scanner.scan_tokens()?;
    let mut parser = Parser::new(tokens);
    let mut module = parser.parse()?;
    // The entry file is never a binding file (binding files live in
    // vendored package directories), so no bindings rewrite applies.
    resolve_new_syntax(&mut module);

    let other_items = module.items;
    register_defined_names(&other_items, ctx, &Origin::Local);
    inject_json_prelude(&other_items, ctx)?;
    inject_html_prelude(&other_items, ctx)?;
    inject_int_prelude(&other_items, ctx)?;
    inject_string_prelude(&other_items, ctx)?;
    discover_references(&other_items, dir, &Origin::Local, ctx)?;
    let start = ctx.items.len();
    ctx.extend_items(other_items, Origin::Local);
    Ok(start)
}

/// Int prelude: the fallible parse constructor `Int(String) ->
/// Result<Int, MalformedInt>` lives in `canon/Int` (pure Canon),
/// but the name `Int` is undiscoverable — it appears in virtually
/// every program as the builtin type. Mirror of the JSON prelude:
/// load the stdlib module only when the program actually reaches for
/// the parse — an `Int(…)` constructor whose argument isn't already a
/// numeric literal, or a zero-arg `.Int()` conversion call. Skipped
/// when the file supplies its own `Int` constructor function.
fn inject_int_prelude(other_items: &[Item], ctx: &mut LoadCtx) -> Result<()> {
    let already_in_scope = other_items.iter().any(|item| match item {
        Item::Function(f) => {
            f.name.name == "Int" || f.receiver.as_ref().is_some_and(|r| r.name == "Int")
        }
        _ => false,
    });
    if already_in_scope || !items_use_int_parse(other_items) {
        return Ok(());
    }
    let Some((pkg, file)) = resolve_bundled_use("canon/Int") else {
        return Ok(());
    };
    let key = format!("{}/{}", pkg.name, file.path);
    if ctx.seen_bundled.insert(key) {
        load_bundled_source(pkg, file, ctx)?;
    }
    Ok(())
}

/// String prelude: the `String` constructor family — `Bool => String`,
/// `Float => String`, `Int => String`, the decimal renderers behind
/// `Print`, `-> String` conversions, and format-string holes — lives
/// in `canon/String` (pure Canon). The name `String` is
/// undiscoverable for the same reason `Int` is (it appears in
/// virtually every program as the builtin type), and a `Print` call or
/// format hole names nothing the loader can see at all, so — mirror of
/// the Int prelude — the module loads when a render site appears.
/// Skipped when the file supplies its own `String` constructor
/// function.
fn inject_string_prelude(other_items: &[Item], ctx: &mut LoadCtx) -> Result<()> {
    let already_in_scope = other_items.iter().any(|item| match item {
        Item::Function(f) => f.name.name == "String",
        _ => false,
    });
    if already_in_scope || !items_use_rendering(other_items) {
        return Ok(());
    }
    let Some((pkg, file)) = resolve_bundled_use("canon/String") else {
        return Ok(());
    };
    let key = format!("{}/{}", pkg.name, file.path);
    if ctx.seen_bundled.insert(key) {
        load_bundled_source(pkg, file, ctx)?;
    }
    Ok(())
}

fn items_use_rendering(items: &[Item]) -> bool {
    items.iter().any(|item| match item {
        Item::Function(f) => f.body.exprs.iter().any(expr_uses_rendering),
        _ => false,
    })
}

fn expr_uses_rendering(expr: &Expr) -> bool {
    match expr {
        Expr::FormatLit { .. } => true,
        Expr::Constructor { name, args, .. } => {
            (name.name == "String" && !args.is_empty()) || args.iter().any(expr_uses_rendering)
        }
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } => {
            (method.name == "print" || method.name == "Print")
                || (method.name == "String" && args.is_empty())
                || expr_uses_rendering(receiver)
                || args.iter().any(expr_uses_rendering)
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            expr_uses_rendering(scrutinee)
                || arms
                    .iter()
                    .any(|arm| arm.body.exprs.iter().any(expr_uses_rendering))
        }
        Expr::Try { inner, .. } | Expr::Await { inner, .. } => expr_uses_rendering(inner),
        Expr::Lambda { body, .. } => body.exprs.iter().any(expr_uses_rendering),
        Expr::ProductValue { fields, .. } => fields.iter().any(expr_uses_rendering),
        Expr::FieldAccess { receiver, .. } => expr_uses_rendering(receiver),
        Expr::JsonLit { .. }
        | Expr::HtmlLit { .. }
        | Expr::Ident(_)
        | Expr::StringLit { .. }
        | Expr::IntLit { .. }
        | Expr::FloatLit { .. } => false,
    }
}

fn items_use_int_parse(items: &[Item]) -> bool {
    items.iter().any(|item| match item {
        Item::Function(f) => f.body.exprs.iter().any(expr_uses_int_parse),
        _ => false,
    })
}

fn expr_uses_int_parse(expr: &Expr) -> bool {
    match expr {
        Expr::Constructor { name, args, .. } => {
            (name.name == "Int"
                && args
                    .first()
                    .is_some_and(|a| !matches!(a, Expr::IntLit { .. } | Expr::FloatLit { .. })))
                || args.iter().any(expr_uses_int_parse)
        }
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } => {
            (method.name == "Int" && args.is_empty())
                || expr_uses_int_parse(receiver)
                || args.iter().any(expr_uses_int_parse)
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            expr_uses_int_parse(scrutinee)
                || arms
                    .iter()
                    .any(|arm| arm.body.exprs.iter().any(expr_uses_int_parse))
        }
        Expr::Try { inner, .. } | Expr::Await { inner, .. } => expr_uses_int_parse(inner),
        Expr::Lambda { body, .. } => body.exprs.iter().any(expr_uses_int_parse),
        Expr::ProductValue { fields, .. } => fields.iter().any(expr_uses_int_parse),
        Expr::FieldAccess { receiver, .. } => expr_uses_int_parse(receiver),
        Expr::JsonLit { .. }
        | Expr::HtmlLit { .. }
        | Expr::FormatLit { .. }
        | Expr::Ident(_)
        | Expr::StringLit { .. }
        | Expr::IntLit { .. }
        | Expr::FloatLit { .. } => false,
    }
}

/// JSON prelude: `canon/Json` loads automatically — like Rust's
/// prelude, JSON support doesn't need an explicit import. A fully static
/// JSON literal is constant-folded and needs nothing at all (the checker
/// knows `Json = String` intrinsically), so the stdlib module is pulled
/// in only when the program actually reaches for its machinery:
/// interpolation inside a literal (`{"n":Int}` converts via the
/// `Encoded` family), the validating `Json(...)` constructor, or a
/// `.Json()` call. An explicit `-> Encoded` loads the module through
/// ordinary reference discovery. Skipped when the file defines `Json`
/// itself or the module already loaded a `Json` definition.
fn inject_json_prelude(other_items: &[Item], ctx: &mut LoadCtx) -> Result<()> {
    let already_in_scope = ctx.defined_types.contains("Json")
        || other_items.iter().any(|item| match item {
            Item::TypeDef(td) => td.name.name == "Json",
            Item::Function(f) => f.name.name == "Json" && f.extern_wasm.is_some(),
        });
    if already_in_scope || !items_use_json_machinery(other_items) {
        return Ok(());
    }
    let Some((pkg, file)) = resolve_bundled_use("canon/Json") else {
        return Ok(());
    };
    let key = format!("{}/{}", pkg.name, file.path);
    if ctx.seen_bundled.insert(key) {
        load_bundled_source(pkg, file, ctx)?;
    }
    Ok(())
}

fn items_use_json_machinery(items: &[Item]) -> bool {
    items.iter().any(|item| match item {
        Item::Function(f) => f.body.exprs.iter().any(expr_uses_json_machinery),
        _ => false,
    })
}

/// HTML prelude: `canon/web/Html` loads automatically, mirroring
/// the JSON prelude. A fully static HTML literal is constant-folded and
/// needs nothing at all (the checker knows `Html = String`
/// intrinsically), so the stdlib module is pulled in only when a
/// literal carries an interpolation hole (`<li>{Model}</li>` converts
/// via the `Escaped` family). Programs that *name* `Html` (annotations,
/// `Html(...)` constructors) or `Escaped` already load the module
/// through ordinary reference discovery — this covers the literal-only
/// case. Skipped
/// when the file defines `Html` itself or the module already loaded an
/// `Html` definition.
fn inject_html_prelude(other_items: &[Item], ctx: &mut LoadCtx) -> Result<()> {
    let already_in_scope = ctx.defined_types.contains("Html")
        || other_items.iter().any(|item| match item {
            Item::TypeDef(td) => td.name.name == "Html",
            Item::Function(f) => f.name.name == "Html" && f.extern_wasm.is_some(),
        });
    if already_in_scope || !items_use_html_machinery(other_items) {
        return Ok(());
    }
    let Some((pkg, file)) = resolve_bundled_use("canon/web/Html") else {
        return Ok(());
    };
    let key = format!("{}/{}", pkg.name, file.path);
    if ctx.seen_bundled.insert(key) {
        load_bundled_source(pkg, file, ctx)?;
    }
    Ok(())
}

fn items_use_html_machinery(items: &[Item]) -> bool {
    items.iter().any(|item| match item {
        Item::Function(f) => f.body.exprs.iter().any(expr_uses_html_machinery),
        _ => false,
    })
}

fn expr_uses_html_machinery(expr: &Expr) -> bool {
    match expr {
        Expr::HtmlLit { parts, .. } => parts.iter().any(|p| match p {
            HtmlLitPart::Static(_) => false,
            // The interpolation itself needs `Escaped`, whatever the
            // inner expression is.
            HtmlLitPart::Interp(_) => true,
        }),
        Expr::JsonLit { parts, .. } => parts.iter().any(|p| match p {
            JsonLitPart::Static(_) => false,
            JsonLitPart::Interp(e) => expr_uses_html_machinery(e),
        }),
        // A format string needs no HTML machinery itself, but a hole may.
        Expr::FormatLit { parts, .. } => parts.iter().any(|p| match p {
            FormatLitPart::Static(_) => false,
            FormatLitPart::Interp(e) => expr_uses_html_machinery(e),
        }),
        Expr::Constructor { args, .. } => args.iter().any(expr_uses_html_machinery),
        Expr::MethodCall { receiver, args, .. } => {
            expr_uses_html_machinery(receiver) || args.iter().any(expr_uses_html_machinery)
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            expr_uses_html_machinery(scrutinee)
                || arms
                    .iter()
                    .any(|arm| arm.body.exprs.iter().any(expr_uses_html_machinery))
        }
        Expr::Try { inner, .. } | Expr::Await { inner, .. } => expr_uses_html_machinery(inner),
        Expr::Lambda { body, .. } => body.exprs.iter().any(expr_uses_html_machinery),
        Expr::ProductValue { fields, .. } => fields.iter().any(expr_uses_html_machinery),
        Expr::FieldAccess { receiver, .. } => expr_uses_html_machinery(receiver),
        Expr::Ident(_) | Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {
            false
        }
    }
}

fn expr_uses_json_machinery(expr: &Expr) -> bool {
    use crate::ast::JsonLitPart;
    match expr {
        Expr::JsonLit { parts, .. } => parts.iter().any(|p| match p {
            JsonLitPart::Static(_) => false,
            JsonLitPart::Interp(e) => {
                // The interpolation itself needs `Encoded`, whatever the
                // inner expression is.
                let _ = e;
                true
            }
        }),
        Expr::HtmlLit { parts, .. } => parts.iter().any(|p| match p {
            HtmlLitPart::Static(_) => false,
            HtmlLitPart::Interp(e) => expr_uses_json_machinery(e),
        }),
        // A format string needs no JSON machinery itself, but a hole may.
        Expr::FormatLit { parts, .. } => parts.iter().any(|p| match p {
            FormatLitPart::Static(_) => false,
            FormatLitPart::Interp(e) => expr_uses_json_machinery(e),
        }),
        Expr::Constructor { name, args, .. } => {
            name.name == "Json" || args.iter().any(expr_uses_json_machinery)
        }
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } => {
            method.name == "Json"
                || expr_uses_json_machinery(receiver)
                || args.iter().any(expr_uses_json_machinery)
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            expr_uses_json_machinery(scrutinee)
                || arms
                    .iter()
                    .any(|arm| arm.body.exprs.iter().any(expr_uses_json_machinery))
        }
        Expr::Try { inner, .. } | Expr::Await { inner, .. } => expr_uses_json_machinery(inner),
        Expr::Lambda { body, .. } => body.exprs.iter().any(expr_uses_json_machinery),
        Expr::ProductValue { fields, .. } => fields.iter().any(expr_uses_json_machinery),
        Expr::FieldAccess { receiver, .. } => expr_uses_json_machinery(receiver),
        Expr::Ident(_) | Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {
            false
        }
    }
}

// ---------------------------------------------------------------------------
// Reference discovery — the `use`-less import rule
// ---------------------------------------------------------------------------
//
// There is no import statement. A reference to a name `Z` that the
// current file does not define resolves — by convention, name → file —
// against, in this order of *search* (not precedence):
//
//   1. the referencing file's own directory tree (recursive):
//      `<kebab(Z)>.can` or `<kebab(Z)>/main.can`, skipping `deps/`,
//      `bindgen/`, `target/`, and hidden directories;
//   2. the project's `bindgen/` tree, by declared name;
//   3. the project's `deps/` tree (vendored packages), by declared name;
//   4. the prelude (the bundled package `canon`), by declared name.
//
// The non-local roots are *declaration-indexed* rather than
// filename-matched because binding files declare functions whose names
// don't kebab-back to their file (`getRandomU64` lives in `random.can`).
//
// Ambiguity is a hard error, not a precedence (modules & packages,
// docs/src/spec/modules.md): a name resolving in more than one place fails the
// build naming every candidate. A name resolving nowhere is *not* a
// loader error — the checker reports undefined names with full type
// context, so discovery stays best-effort and only ever adds files.

/// Names that never trigger discovery: builtin types, builtin generic
/// containers, their builtin variants, and the intrinsically-known
/// `Json` alias (the JSON prelude decides when the stdlib machinery is
/// actually needed — see `inject_json_prelude`).
// NOTE: `Map` and `Set` are deliberately NOT here — they are ordinary
// pure-Canon stdlib modules (`canon/{map,set}.can`), so referencing
// either name loads its file like any other stdlib type. `Int` IS here
// (it appears in virtually every program as the builtin type), so the
// stdlib parse constructor `Int(String)` loads through
// `inject_int_prelude` instead — the same targeted mechanism as the
// JSON prelude.
const UNDISCOVERABLE_TYPES: &[&str] = &[
    "Bool", "Err", "False", "Float", "Future", "Handle", "Int", "Json", "List", "Never", "None",
    "Ok", "Option", "Result", "Self", "Some", "Stream", "String", "True", "Unit",
];

/// Builtin method names (mirrors the checker's `is_known_method` plus
/// the concurrency combinators). Calling one of these can never mean
/// "load a file" — they're implemented by the codegen directly.
const UNDISCOVERABLE_METHODS: &[&str] = &[
    "add",
    "append",
    "byteAt",
    "concat",
    "contains",
    "div",
    "empty",
    "eq",
    "first",
    "get",
    "insert",
    "keys",
    "length",
    "lt",
    "main",
    "map",
    "mul",
    "parallel",
    "print",
    "race",
    "rem",
    "remove",
    "sub",
    "substring",
    "values",
];

fn is_undiscoverable(name: &str) -> bool {
    UNDISCOVERABLE_TYPES.contains(&name) || UNDISCOVERABLE_METHODS.contains(&name)
}

/// Register every top-level name `items` defines into `ctx.defined`.
/// Called *before* the same items' references are resolved so that
/// self-references and mutually-referencing files terminate.
fn register_defined_names(items: &[Item], ctx: &mut LoadCtx, origin: &Origin) {
    for item in items {
        let name = match item {
            Item::TypeDef(td) => &td.name.name,
            Item::Function(f) => &f.name.name,
        };
        ctx.defined.insert(name.clone());
        match origin {
            Origin::Bundled(_) => {
                ctx.defined_bundled.insert(name.clone());
            }
            Origin::Local => {
                if let Item::TypeDef(_) = item {
                    ctx.defined_types.insert(name.clone());
                }
            }
            Origin::Dep(pkg) => {
                if let Item::TypeDef(_) = item {
                    ctx.dep_types
                        .entry(pkg.clone())
                        .or_default()
                        .insert(name.clone());
                }
            }
        }
    }
}

/// Referenced names, each with the span of its first occurrence (for
/// error reporting). BTreeMap so resolution order — and therefore item
/// order in the loaded module — is deterministic and alphabetical, the
/// same order `use` lines used to load in.
type Refs = BTreeMap<String, Span>;

fn collect_item_refs(item: &Item, out: &mut Refs) {
    match item {
        Item::TypeDef(td) => {
            let skip: HashSet<&str> = td
                .generic_params
                .iter()
                .map(|g| g.name.name.as_str())
                .collect();
            collect_ty_refs(&td.body, &skip, out);
        }
        Item::Function(f) => {
            let skip: HashSet<&str> = f
                .generic_params
                .iter()
                .map(|g| g.name.name.as_str())
                .collect();
            if let Some(r) = &f.receiver {
                add_ref(&r.name, r.span, &skip, out);
            }
            for p in &f.params {
                collect_ty_refs(&p.ty, &skip, out);
            }
            collect_ty_refs(&f.return_ty, &skip, out);
            for e in &f.body.exprs {
                collect_expr_refs(e, &skip, out);
            }
        }
    }
}

fn add_ref(name: &str, span: Span, skip: &HashSet<&str>, out: &mut Refs) {
    if skip.contains(name) {
        return;
    }
    out.entry(name.to_string()).or_insert(span);
}

fn collect_ty_refs(ty: &TypeExpr, skip: &HashSet<&str>, out: &mut Refs) {
    match ty {
        TypeExpr::Named {
            name,
            generics,
            span,
        } => {
            add_ref(name, *span, skip, out);
            for g in generics {
                collect_ty_refs(g, skip, out);
            }
        }
        TypeExpr::Union { variants, .. } => {
            for v in variants {
                collect_ty_refs(v, skip, out);
            }
        }
        TypeExpr::Product { fields, .. } => {
            for f in fields {
                collect_ty_refs(f, skip, out);
            }
        }
        TypeExpr::Repeat { ty, .. } => collect_ty_refs(ty, skip, out),
        TypeExpr::Function {
            generic_params,
            params,
            return_ty,
            ..
        } => {
            let mut inner: HashSet<&str> = skip.clone();
            inner.extend(generic_params.iter().map(|g| g.name.name.as_str()));
            for p in params {
                collect_ty_refs(p, &inner, out);
            }
            collect_ty_refs(return_ty, &inner, out);
        }
    }
}

/// Expression walk. Deliberately narrower than the checker's dead-code
/// walk: bare identifiers (parameters referenced by their type name —
/// the type already appears in the signature) and field-access names
/// (product components — declared where the product's type is) add
/// nothing a signature didn't, and chasing them would invite spurious
/// loads.
fn collect_expr_refs(expr: &Expr, skip: &HashSet<&str>, out: &mut Refs) {
    match expr {
        Expr::Constructor { name, args, .. } => {
            add_ref(&name.name, name.span, skip, out);
            for a in args {
                collect_expr_refs(a, skip, out);
            }
        }
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } => {
            add_ref(&method.name, method.span, skip, out);
            // A PascalCase receiver names a type or capability used as a
            // value (`MonotonicClock.now()`). Discover it: bare idents
            // aren't otherwise collected, but the capability's file is
            // what declares the method, and — crucially — a capability
            // (uppercase) sorts before the lowercase method name, so it
            // resolves first and registers the method into `defined`,
            // skipping the bare method ref. This is what lets two
            // interfaces both export `now` without colliding: each is
            // reached through its own unique capability, never the
            // shared leaf name.
            if let Expr::Ident(id) = receiver.as_ref() {
                if crate::ast::is_type_name(&id.name) {
                    add_ref(&id.name, id.span, skip, out);
                }
            }
            collect_expr_refs(receiver, skip, out);
            for a in args {
                collect_expr_refs(a, skip, out);
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            collect_expr_refs(scrutinee, skip, out);
            for MatchArm {
                param_ty,
                return_ty,
                body,
                ..
            } in arms
            {
                collect_ty_refs(param_ty, skip, out);
                collect_ty_refs(return_ty, skip, out);
                for e in &body.exprs {
                    collect_expr_refs(e, skip, out);
                }
            }
        }
        Expr::Try { inner, .. } | Expr::Await { inner, .. } => collect_expr_refs(inner, skip, out),
        Expr::Lambda {
            params,
            return_ty,
            body,
            ..
        } => {
            for p in params {
                collect_ty_refs(&p.ty, skip, out);
            }
            collect_ty_refs(return_ty, skip, out);
            for e in &body.exprs {
                collect_expr_refs(e, skip, out);
            }
        }
        Expr::ProductValue { fields, .. } => {
            for f in fields {
                collect_expr_refs(f, skip, out);
            }
        }
        Expr::FieldAccess { receiver, .. } => collect_expr_refs(receiver, skip, out),
        // A bare identifier is a parameter, already named by the
        // signature — unless it is package-qualified, which names a
        // declaration in another package.
        Expr::Ident(id) if crate::ast::qualified_name(&id.name).is_some() => {
            add_ref(&id.name, id.span, skip, out);
        }
        Expr::JsonLit { parts, .. } => {
            for p in parts {
                if let JsonLitPart::Interp(e) = p {
                    collect_expr_refs(e, skip, out);
                }
            }
        }
        Expr::HtmlLit { parts, .. } => {
            for p in parts {
                if let HtmlLitPart::Interp(e) = p {
                    collect_expr_refs(e, skip, out);
                }
            }
        }
        Expr::FormatLit { parts, .. } => {
            for p in parts {
                if let FormatLitPart::Interp(e) = p {
                    collect_expr_refs(e, skip, out);
                }
            }
        }
        Expr::Ident(_) | Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {}
    }
}

/// One place a discovered name resolved to.
enum Found {
    Local(PathBuf),
    Bundled(&'static BundledPackage, &'static BundledFile),
}

impl Found {
    fn label(&self) -> String {
        match self {
            Found::Local(p) => p.display().to_string(),
            Found::Bundled(pkg, file) => format!("{}/{} (bundled)", pkg.name, file.path),
        }
    }
}

/// Resolve every name `items` references but the module doesn't define.
/// `dir` is the referencing file's directory — the root of the local
/// search. Loading a discovered file recursively discovers *its*
/// references, so a single type reference pulls in the whole closure.
fn discover_references(
    items: &[Item],
    dir: &Path,
    origin: &Origin,
    ctx: &mut LoadCtx,
) -> Result<()> {
    let mut refs = Refs::new();
    for item in items {
        collect_item_refs(item, &mut refs);
    }
    for (name, span) in refs {
        if let Some((pkg, plain)) = crate::ast::qualified_name(&name) {
            resolve_qualified(pkg, plain, span, ctx)?;
            continue;
        }
        if is_undiscoverable(&name) || ctx.declares(origin, &name) {
            continue;
        }
        resolve_reference(&name, span, dir, origin, ctx)?;
    }
    Ok(())
}

/// Load what `pkg.name` names: the declaration of `name` inside the
/// package called `pkg` — the prelude, or a vendored dependency by
/// the name segment of its `deps/<ns>/<name>@<version>/` directory.
fn resolve_qualified(pkg: &str, name: &str, span: Span, ctx: &mut LoadCtx) -> Result<()> {
    if pkg == PRELUDE {
        let candidates = bundled_decl_matches(name, false);
        if candidates.is_empty() {
            return Err(CanonError::CheckError {
                message: format!("the standard library declares no `{name}` (in `{pkg}.{name}`)"),
                span,
            });
        }
        for (bundled, file) in candidates {
            let key = format!("{}/{}", bundled.name, file.path);
            if ctx.seen_bundled.insert(key) {
                load_bundled_source(bundled, file, ctx)?;
            }
        }
        return Ok(());
    }
    let deps_dir = ctx.deps_dir.clone();
    let paths: Vec<PathBuf> = ctx
        .deps_decl_matches(name)
        .into_iter()
        .filter(|path| {
            deps_dir
                .as_deref()
                .and_then(|root| vendored_pkg_for_file(path, root).ok().flatten())
                .and_then(|p| p.qualifier)
                .is_some_and(|q| q == pkg)
        })
        .collect();
    if paths.is_empty() {
        let vendored = deps_dir.as_deref().is_some_and(|root| {
            fs::read_dir(root)
                .into_iter()
                .flatten()
                .flatten()
                .any(|ns| {
                    fs::read_dir(ns.path())
                        .into_iter()
                        .flatten()
                        .flatten()
                        .any(|dir| {
                            dir.file_name()
                                .to_string_lossy()
                                .split_once('@')
                                .is_some_and(|(n, _)| n == pkg)
                        })
                })
        });
        return Err(CanonError::CheckError {
            message: if vendored {
                format!("package `{pkg}` declares no `{name}` (in `{pkg}.{name}`)")
            } else {
                format!(
                    "`{pkg}.{name}` names a package that is not vendored: `{pkg}` is neither \
                     the standard library (`canon`) nor a `deps/<ns>/{pkg}@<version>/`"
                )
            },
            span,
        });
    }
    for path in paths {
        load_into(&path, ctx)?;
    }
    Ok(())
}

fn resolve_reference(
    name: &str,
    span: Span,
    dir: &Path,
    origin: &Origin,
    ctx: &mut LoadCtx,
) -> Result<()> {
    let mut found: Vec<Found> = Vec::new();

    // 1. Local tree — name → file convention.
    let stem = kebab_case(name);
    for path in ctx.local_stem_matches(dir, &stem) {
        found.push(Found::Local(path));
    }

    // 2. Project `bindgen/` — where `canon install` materializes the
    //    bindings generated from the project's `wit/` sources.
    for path in ctx.bindgen_decl_matches(name) {
        found.push(Found::Local(path));
    }

    // 3. Vendored dependencies under `deps/`.
    for path in ctx.deps_decl_matches(name) {
        found.push(Found::Local(path));
    }

    // 4. The prelude. Wrapper (`src/`) declarations shadow the
    //    package's own bindgen substrate — that split is an internal
    //    layering detail of the package, not a user-visible ambiguity.
    for (pkg, file) in bundled_decl_matches(name, false) {
        found.push(Found::Bundled(pkg, file));
    }

    // De-duplicate: a path can be reachable through more than one root
    // (e.g. a deps file is also inside the referencing file's tree when
    // the referencing file itself lives under `deps/`), and a local
    // file that is a bundled file's own source is that bundled file.
    let found: Vec<Found> = found
        .into_iter()
        .map(|f| match f {
            Found::Local(p) => match bundled_twin(&p) {
                Some((pkg, file)) => Found::Bundled(pkg, file),
                None => Found::Local(p),
            },
            bundled => bundled,
        })
        .collect();
    let mut unique: Vec<Found> = Vec::new();
    let mut seen_labels: HashSet<String> = HashSet::new();
    for f in found {
        let key = match &f {
            Found::Local(p) => p
                .canonicalize()
                .unwrap_or_else(|_| p.clone())
                .display()
                .to_string(),
            Found::Bundled(pkg, file) => format!("{}/{}", pkg.name, file.path),
        };
        if seen_labels.insert(key) {
            unique.push(f);
        }
    }

    // How each candidate declares the name: a type definition, or only
    // constructor-family members for a type declared elsewhere.
    let mut profiles: Vec<Option<NameDeclProfile>> = Vec::new();
    if unique.len() > 1 {
        profiles = unique
            .iter()
            .map(|f| match f {
                Found::Local(p) => fs::read_to_string(p)
                    .ok()
                    .and_then(|src| name_decl_profile(&src, name)),
                Found::Bundled(_, file) => name_decl_profile(file.source, name),
            })
            .collect();
        // The type resolves within the referencing package first: its
        // own definition shadows every other package's. Across packages
        // there is no precedence — a type two foreign packages define
        // is reached only by its qualified spelling. Family members
        // load from every package: they construct whichever type wins.
        let packages: Vec<Origin> = unique.iter().map(|f| ctx.package_of(f)).collect();
        let defines_type = |i: usize| {
            profiles[i]
                .as_ref()
                .is_some_and(|p| !p.type_bodies.is_empty())
        };
        if (0..unique.len()).any(|i| packages[i] == *origin && defines_type(i)) {
            let mut own = Vec::new();
            let mut own_profiles = Vec::new();
            for (i, (f, p)) in unique.into_iter().zip(profiles).enumerate() {
                if packages[i] == *origin {
                    own.push(f);
                    own_profiles.push(p);
                }
            }
            unique = own;
            profiles = own_profiles;
        } else {
            let mut definers: Vec<&Origin> = Vec::new();
            for (i, p) in packages.iter().enumerate() {
                if defines_type(i) && !definers.contains(&p) {
                    definers.push(p);
                }
            }
            if definers.len() > 1 {
                let spellings: Vec<String> = definers
                    .iter()
                    .map(|p| format!("{}.{name}", p.qualifier()))
                    .collect();
                return Err(CanonError::CheckError {
                    message: format!(
                        "`{name}` is ambiguous: more than one package declares it — write \
                         the package-qualified name (`{}`)",
                        spellings.join("` or `")
                    ),
                    span,
                });
            }
        }
    }

    // Every candidate already loaded means this reference was resolved
    // by files currently mid-load (mutual references) — the name lands
    // in the module either way, so there's nothing to do. A *partially*
    // loaded candidate set still resolves: a constructor-family member
    // loaded early (a prelude injection, an earlier reference) must not
    // hide its siblings, and each load below is seen-guarded, so only
    // the missing files actually load.
    let all_loaded = unique.iter().all(|f| match f {
        Found::Local(p) => {
            let canonical = p.canonicalize().unwrap_or_else(|_| p.clone());
            ctx.seen.contains(&canonical)
        }
        Found::Bundled(pkg, file) => ctx
            .seen_bundled
            .contains(&format!("{}/{}", pkg.name, file.path)),
    });
    // Vacuously true for an empty candidate set, which is not "already
    // loaded" but "nothing named this" — that case belongs to the match
    // below, which reports a file the naming rule hid.
    if !unique.is_empty() && all_loaded {
        return Ok(());
    }

    match unique.len() {
        0 => {
            // Nothing named this. If a local file *declares* it, the
            // file-naming rule is why it was never read — note it for
            // `load_module` to confirm against the finished module.
            if let Some(path) = ctx.local_decl_match(name, dir) {
                ctx.unnamed_decls.push((name.to_string(), span, path));
            }
            Ok(())
        }
        1 => match unique.remove(0) {
            Found::Local(p) => load_into(&p, ctx),
            Found::Bundled(pkg, file) => {
                let key = format!("{}/{}", pkg.name, file.path);
                if ctx.seen_bundled.insert(key) {
                    load_bundled_source(pkg, file, ctx)?;
                }
                Ok(())
            }
        },
        _ => {
            // Constructor/shape families (the language spec,
            // § Types-Only Canon,
            // name-resolution rule 4): several files may declare the same
            // *function* name — one implementation per receiver type, like
            // `Length` on `Map` in map.can and on `Set` in set.can. A
            // reference to such a name loads every declaring file; call
            // sites select by receiver, and the checker's coherence guard
            // (duplicate (receiver, name, first-input) definitions) reports
            // real conflicts. Type names never multi-resolve: two type
            // definitions sharing a name stay a hard ambiguity error.
            let compatible = profiles.iter().all(|p| p.is_some()) && {
                // Type declarations under the name must all share one
                // canonical spelling (`Length = Int` in two files is one
                // type, not a clash); pure function declarations are
                // always family-eligible.
                let mut bodies: Vec<&String> = Vec::new();
                for p in profiles.iter().flatten() {
                    bodies.extend(p.type_bodies.iter());
                }
                bodies.windows(2).all(|w| w[0] == w[1])
            };
            if compatible {
                for f in unique {
                    match f {
                        Found::Local(p) => load_into(&p, ctx)?,
                        Found::Bundled(pkg, file) => {
                            let key = format!("{}/{}", pkg.name, file.path);
                            if ctx.seen_bundled.insert(key) {
                                load_bundled_source(pkg, file, ctx)?;
                            }
                        }
                    }
                }
                return Ok(());
            }
            let labels: Vec<String> = unique.iter().map(Found::label).collect();
            Err(CanonError::CheckError {
                message: format!(
                    "`{}` is declared differently by `{}` (names are unique within a \
                     package — rename one side)",
                    name,
                    labels.join("`, `"),
                ),
                span,
            })
        }
    }
}

/// How `source` declares `name`: function bodies are always
/// family-eligible; type definitions carry their canonical spelling so
/// the caller can check that co-declared types are structurally
/// identical (one type, merged) rather than a genuine clash. `None`
/// when the file doesn't parse or doesn't declare the name at all.
struct NameDeclProfile {
    type_bodies: Vec<String>,
}

fn name_decl_profile(source: &str, name: &str) -> Option<NameDeclProfile> {
    let tokens = Scanner::new(source).scan_tokens().ok()?;
    let module = Parser::new(tokens).parse().ok()?;
    let mut declares = false;
    let mut type_bodies = Vec::new();
    for item in &module.items {
        match item {
            Item::TypeDef(td) if td.name.name == name => {
                declares = true;
                type_bodies.push(crate::ast::type_def_canonical(td));
            }
            Item::Function(f) if f.name.name == name => declares = true,
            _ => {}
        }
    }
    declares.then_some(NameDeclProfile { type_bodies })
}

impl LoadCtx {
    /// Files in the tree rooted at `dir` whose stem is `stem` (or
    /// `<stem>/main.can`). The scan is recursive, skips `deps/`,
    /// `bindgen/`, `target/`, and hidden directories, and is cached per
    /// root.
    fn local_stem_matches(&mut self, dir: &Path, stem: &str) -> Vec<PathBuf> {
        let root = dir.to_path_buf();
        let index = self
            .local_stems
            .entry(root.clone())
            .or_insert_with(|| build_stem_index(&root));
        index.get(stem).cloned().unwrap_or_default()
    }

    fn bindgen_decl_matches(&mut self, name: &str) -> Vec<PathBuf> {
        let Some(root) = self.project_root.as_ref().map(|r| r.join("bindgen")) else {
            return Vec::new();
        };
        let index = self
            .bindgen_decls
            .get_or_insert_with(|| build_decl_index(&root, false));
        index.get(name).cloned().unwrap_or_default()
    }

    /// A local `.can` that declares `name`, for a reference that
    /// resolved nowhere. Searches the same tree `local_stem_matches`
    /// does — by declaration rather than by file stem, which is the
    /// difference that made the file invisible in the first place.
    fn local_decl_match(&mut self, name: &str, dir: &Path) -> Option<PathBuf> {
        let root = dir.to_path_buf();
        let index = self
            .local_decls
            .get_or_insert_with(|| build_decl_index(&root, true));
        index.get(name).and_then(|paths| paths.first()).cloned()
    }

    /// Whether a reference to `name` from a file of `origin` needs no
    /// discovery: a type the same package already declared, or a
    /// method (a camelCase binding). A constructor declares nothing but
    /// its bodies — `Model => Html` in the entry still needs the file
    /// that declares `Html`, the prelude's or a sibling's — so a
    /// function's PascalCase name never counts. A prelude declaration
    /// never counts either: a constructor family spans files, and a
    /// member loaded early must not hide its siblings (see
    /// `defined_bundled`).
    fn declares(&self, origin: &Origin, name: &str) -> bool {
        let own_type = match origin {
            Origin::Local => self.defined_types.contains(name),
            Origin::Dep(pkg) => self.dep_types.get(pkg).is_some_and(|t| t.contains(name)),
            Origin::Bundled(_) => false,
        };
        own_type
            || (self.defined.contains(name)
                && !self.defined_bundled.contains(name)
                && !crate::ast::is_type_name(name))
    }

    /// The package a resolved candidate belongs to.
    fn package_of(&self, found: &Found) -> Origin {
        match found {
            Found::Bundled(pkg, _) => Origin::Bundled(pkg.name),
            Found::Local(path) => self
                .deps_dir
                .as_deref()
                .and_then(|root| vendored_pkg_for_file(path, root).ok().flatten())
                .and_then(|p| p.qualifier)
                .map_or(Origin::Local, Origin::Dep),
        }
    }

    fn extend_items(&mut self, items: Vec<Item>, origin: Origin) {
        self.origins
            .extend(std::iter::repeat_n(origin, items.len()));
        self.items.extend(items);
    }

    fn deps_decl_matches(&mut self, name: &str) -> Vec<PathBuf> {
        let Some(root) = self.deps_dir.clone() else {
            return Vec::new();
        };
        let index = self
            .deps_decls
            .get_or_insert_with(|| build_decl_index(&root, false));
        index.get(name).cloned().unwrap_or_default()
    }
}

const SKIPPED_DIR_NAMES: &[&str] = &["bindgen", "deps", "target"];

/// Recursive file-stem index over a local tree: `foo.can` registers
/// under `foo`; `foo/main.can` additionally registers under `foo`
/// (the module-directory form). Entries are visited in sorted order so
/// candidate lists are deterministic.
fn build_stem_index(root: &Path) -> HashMap<String, Vec<PathBuf>> {
    let mut map: HashMap<String, Vec<PathBuf>> = HashMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let path = e.path();
            let file_name = e.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if file_name.starts_with('.') || SKIPPED_DIR_NAMES.contains(&file_name.as_str()) {
                    continue;
                }
                stack.push(path);
            } else if let Some(stem) = file_name.strip_suffix(".can") {
                if stem == "main" {
                    if let Some(parent) = path
                        .parent()
                        .filter(|p| *p != root)
                        .and_then(|p| p.file_name())
                    {
                        map.entry(parent.to_string_lossy().to_string())
                            .or_default()
                            .push(path.clone());
                    }
                }
                map.entry(stem.to_string()).or_default().push(path);
            } else if let Some(stem) = file_name.strip_suffix(".md") {
                // A `.md` file is a Markdown asset: referencing the
                // PascalCase name it kebab-cases to (`Notes` → `notes.md`)
                // loads its contents as a `Markdown` value — the same
                // name → file rule that governs `.can`, extended to
                // documents so markdown lives in `.md`, not in string
                // literals. `load_into` synthesizes the Canon module.
                map.entry(stem.to_string()).or_default().push(path);
            }
        }
    }
    map
}

/// Declaration index over an on-disk tree: every top-level name each
/// `.can` file declares, mapped to the declaring files. Files that fail
/// to parse contribute nothing — they'll error properly if and when
/// they're actually loaded.
fn build_decl_index(root: &Path, skip_nested_roots: bool) -> HashMap<String, Vec<PathBuf>> {
    let mut map: HashMap<String, Vec<PathBuf>> = HashMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let path = e.path();
            if path.is_dir() {
                if skip_nested_roots {
                    let name = e.file_name().to_string_lossy().to_string();
                    if name.starts_with('.') || SKIPPED_DIR_NAMES.contains(&name.as_str()) {
                        continue;
                    }
                }
                stack.push(path);
            } else if path.extension().is_some_and(|x| x == "can") {
                let Ok(src) = fs::read_to_string(&path) else {
                    continue;
                };
                for name in declared_names_of_source(&src) {
                    map.entry(name).or_default().push(path.clone());
                }
            }
        }
    }
    map
}

/// Top-level names a source declares. Runs the real parser — bindings
/// files' function-type aliases are `TypeDef`s pre-rewrite, so the name
/// set is the same either side of `apply_bindings`.
fn declared_names_of_source(source: &str) -> Vec<String> {
    let Ok(tokens) = Scanner::new(source).scan_tokens() else {
        return Vec::new();
    };
    let Ok(module) = Parser::new(tokens).parse() else {
        return Vec::new();
    };
    module
        .items
        .iter()
        .map(|item| match item {
            Item::TypeDef(td) => td.name.name.clone(),
            Item::Function(f) => f.name.name.clone(),
        })
        .collect()
}

/// Every name the prelude declares, loaded or not — the vocabulary a
/// misspelt reference is measured against.
pub(crate) fn prelude_names() -> impl Iterator<Item = &'static str> {
    bundled_decl_index().keys().map(String::as_str)
}

/// Global declaration index over every bundled file:
/// name → (package index, file index) pairs. Built once per process.
fn bundled_decl_index() -> &'static HashMap<String, Vec<(usize, usize)>> {
    static INDEX: OnceLock<HashMap<String, Vec<(usize, usize)>>> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut map: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
        for (pi, pkg) in BUNDLED_PACKAGES.iter().enumerate() {
            if pkg.name != PRELUDE {
                continue;
            }
            for (fi, file) in pkg.files.iter().enumerate() {
                for name in declared_names_of_source(file.source) {
                    let entry = map.entry(name).or_default();
                    if !entry.contains(&(pi, fi)) {
                        entry.push((pi, fi));
                    }
                }
            }
        }
        map
    })
}

/// Bundled files declaring `name`. A bundled package is two trees
/// flattened into one namespace: hand-written wrappers (`src/`, no
/// versioned package path) and generated bindings (`bindgen/`, a
/// versioned `<ns>/<name>@<ver>/<iface>.can` path). When a name is
/// declared in both, the referrer's own tier wins: user code and
/// wrappers see the wrapper (`Request` means the stdlib `Request`, not
/// the raw resource newtype), while a bindings file referencing a
/// sibling interface's type stays inside the bindings substrate. A
/// file is a binding file exactly when its path spells a URN.
fn bundled_decl_matches(
    name: &str,
    referrer_is_bindgen: bool,
) -> Vec<(&'static BundledPackage, &'static BundledFile)> {
    let Some(hits) = bundled_decl_index().get(name) else {
        return Vec::new();
    };
    let resolve = |&(pi, fi): &(usize, usize)| {
        let pkg = &BUNDLED_PACKAGES[pi];
        (pkg, &pkg.files[fi])
    };
    let tier: Vec<_> = hits
        .iter()
        .map(resolve)
        .filter(|(_, f)| urn_base_for_bundled_path(f.path).is_some() == referrer_is_bindgen)
        .collect();
    if !tier.is_empty() {
        return tier;
    }
    hits.iter().map(resolve).collect()
}

/// Load the transitive import closure of `items` — a parsed (possibly
/// unsaved) buffer — the way `load_module` would, rooted at `dir`.
/// Tooling entry point (the LSP): resolution errors are swallowed
/// because a half-typed buffer shouldn't lose every diagnostic to one
/// ambiguous name.
pub fn load_import_closure(items: &[Item], dir: &Path) -> Vec<Item> {
    let project_root = find_project_root(dir);
    let deps_dir = project_root
        .as_deref()
        .unwrap_or(dir)
        .join("deps")
        .canonicalize()
        .ok();
    let bindgen_dir = project_root
        .as_ref()
        .map(|root| root.join("bindgen"))
        .and_then(|p| p.canonicalize().ok());
    let mut ctx = LoadCtx {
        seen: HashSet::new(),
        seen_bundled: HashSet::new(),
        items: Vec::new(),
        origins: Vec::new(),
        defined: HashSet::new(),
        defined_bundled: HashSet::new(),
        defined_types: HashSet::new(),
        dep_types: HashMap::new(),
        local_stems: HashMap::new(),
        bindgen_decls: None,
        deps_decls: None,
        unnamed_decls: Vec::new(),
        local_decls: None,
        local_sources: Vec::new(),
        project_root,
        deps_dir,
        bindgen_dir,
    };
    register_defined_names(items, &mut ctx, &Origin::Local);
    let _ = inject_json_prelude(items, &mut ctx);
    let _ = inject_html_prelude(items, &mut ctx);
    let _ = inject_string_prelude(items, &mut ctx);
    let _ = discover_references(items, dir, &Origin::Local, &mut ctx);
    ctx.items
}

/// Every item of the bundled packages' wrapper tier (the non-versioned,
/// hand-written `src/` files — bindgen-tier FFI files are excluded),
/// parsed once per process. Tooling entry point: LSP completion
/// enumerates the full stdlib surface for discovery, unlike
/// compilation, which only loads what a program references. The
/// bindgen tier is left out deliberately — its camelCase names are the
/// FFI boundary, reached through the wrappers' PascalCase types.
pub(crate) fn bundled_wrapper_items() -> &'static [Item] {
    static ITEMS: OnceLock<Vec<Item>> = OnceLock::new();
    ITEMS.get_or_init(|| {
        let mut items = Vec::new();
        for pkg in BUNDLED_PACKAGES.iter().filter(|p| p.name == PRELUDE) {
            for file in pkg.files {
                if urn_base_for_bundled_path(file.path).is_some() {
                    continue;
                }
                if let Ok(parsed) = parsed_bundled_items(file) {
                    items.extend(parsed);
                }
            }
        }
        items
    })
}

/// Bundled files declaring `name`, wrapper tier first. Tooling helper
/// (go-to-definition into the shipped sources).
pub fn bundled_files_declaring(name: &str) -> Vec<&'static BundledFile> {
    bundled_decl_matches(name, false)
        .into_iter()
        .map(|(_, file)| file)
        .collect()
}

/// Discovery for a file inside a bundled package: no filesystem, so the
/// only root is the bundled registry itself, tiered by the referrer.
fn discover_bundled_references(
    items: &[Item],
    current: &'static BundledFile,
    ctx: &mut LoadCtx,
) -> Result<()> {
    let referrer_is_bindgen = urn_base_for_bundled_path(current.path).is_some();
    let mut refs = Refs::new();
    for item in items {
        collect_item_refs(item, &mut refs);
    }
    // A file's own declarations aren't references: `string.can`
    // declaring `String * OtherString => Ge` names `Ge` without
    // reaching for the Int/Float members of the family, so its
    // self-declared names must not chain-load the other declaring
    // files. (A stdlib file that *uses* a family member on another
    // receiver type must therefore not also declare one — the current
    // files keep to builtins internally.)
    let own: HashSet<&str> = items
        .iter()
        .map(|item| match item {
            Item::TypeDef(td) => td.name.name.as_str(),
            Item::Function(f) => f.name.name.as_str(),
        })
        .collect();
    for (name, span) in refs {
        if own.contains(name.as_str()) || is_undiscoverable(&name) {
            continue;
        }
        let candidates = bundled_decl_matches(&name, referrer_is_bindgen);
        // All loaded → nothing to do; partially loaded → the missing
        // family members still load (each load below is seen-guarded).
        // See the mirror comment in `resolve_reference`.
        let all_loaded = !candidates.is_empty()
            && candidates.iter().all(|(pkg, file)| {
                ctx.seen_bundled
                    .contains(&format!("{}/{}", pkg.name, file.path))
            });
        if all_loaded {
            continue;
        }
        match candidates.len() {
            0 => {}
            1 => {
                let (pkg, file) = candidates[0];
                let key = format!("{}/{}", pkg.name, file.path);
                if ctx.seen_bundled.insert(key) {
                    load_bundled_source(pkg, file, ctx)?;
                }
            }
            _ => {
                // Constructor/shape families and structurally-identical
                // type merges co-resolve here exactly as in
                // `resolve_reference`: `Length` (declared `Length = Int`
                // in both map.can and set.can, with per-receiver
                // constructors) is one type reachable from a `-> Length`
                // pipe, not a clash. Load every candidate when they're
                // compatible; only genuinely divergent declarations
                // error.
                let profiles: Vec<Option<NameDeclProfile>> = candidates
                    .iter()
                    .map(|(_, file)| name_decl_profile(file.source, &name))
                    .collect();
                let compatible = profiles.iter().all(|p| p.is_some()) && {
                    let mut bodies: Vec<&String> = Vec::new();
                    for p in profiles.iter().flatten() {
                        bodies.extend(p.type_bodies.iter());
                    }
                    bodies.windows(2).all(|w| w[0] == w[1])
                };
                if compatible {
                    for (pkg, file) in &candidates {
                        let key = format!("{}/{}", pkg.name, file.path);
                        if ctx.seen_bundled.insert(key) {
                            load_bundled_source(pkg, file, ctx)?;
                        }
                    }
                    continue;
                }
                let labels: Vec<String> = candidates
                    .iter()
                    .map(|(pkg, file)| format!("{}/{}", pkg.name, file.path))
                    .collect();
                return Err(CanonError::CheckError {
                    message: format!(
                        "`{}` is ambiguous inside the bundled packages: it resolves to `{}`",
                        name,
                        labels.join("`, `"),
                    ),
                    span,
                });
            }
        }
    }
    Ok(())
}

/// Synthesize the Canon module for a Markdown asset file. A file
/// `notes.md` referenced as `Notes` becomes a nullary constructor
/// carrying the document's text as a `Markdown` value:
///
/// ```text
/// Notes = Markdown
///
/// Unit => Notes {
///     "…file contents, escaped…" -> Markdown
/// }
/// ```
///
/// So `Notes()` is the document and `Notes() -> Html` renders it — the
/// markdown lives in the `.md` file, never in a `.can` string literal.
/// The `= Markdown` alias reaches the `canon/markdown` renderer through
/// the project's `deps/`.
fn markdown_asset_source(path: &Path, content: &str) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Doc");
    let name = crate::bindgen::naming::kebab_to_pascal(stem);
    let mut lit = String::with_capacity(content.len() + 16);
    for ch in content.chars() {
        match ch {
            '\\' => lit.push_str("\\\\"),
            '"' => lit.push_str("\\\""),
            '\n' => lit.push_str("\\n"),
            '\r' => lit.push_str("\\r"),
            '\t' => lit.push_str("\\t"),
            c if (c as u32) < 0x20 => lit.push_str(&format!("\\x{:02x}", c as u32)),
            c => lit.push(c),
        }
    }
    format!("{name} = Markdown\n\nUnit => {name} {{\n    \"{lit}\" -> Markdown\n}}\n")
}

/// Load a discovered file. `path` is the path discovery found it under
/// — a vendored package's file keeps its `deps/<ns>/<name>@<version>/`
/// identity even when that directory is a symlink elsewhere — and the
/// canonical path is what `seen` deduplicates on.
fn load_into(path: &Path, ctx: &mut LoadCtx) -> Result<()> {
    let canonical = path.canonicalize().map_err(|err| CanonError::CheckError {
        message: format!("could not resolve `{}`: {}", path.display(), err),
        span: Span::default(),
    })?;
    if let Some((pkg, file)) = bundled_twin(&canonical) {
        let key = format!("{}/{}", pkg.name, file.path);
        if ctx.seen_bundled.insert(key) {
            load_bundled_source(pkg, file, ctx)?;
        }
        return Ok(());
    }
    if !ctx.seen.insert(canonical.clone()) {
        return Ok(());
    }
    let raw = fs::read_to_string(&canonical).map_err(|err| CanonError::CheckError {
        message: format!("could not read `{}`: {}", path.display(), err),
        span: Span::default(),
    })?;
    // A `.md` file isn't Canon source — it's a Markdown document loaded
    // as a `Markdown` value. Synthesize the module that binds it.
    let source_is_markdown = canonical.extension().and_then(|e| e.to_str()) == Some("md");
    let source = if source_is_markdown {
        markdown_asset_source(&canonical, &raw)
    } else {
        raw
    };
    ctx.local_sources.push(LoadedSource {
        path: canonical.clone(),
        source: source.clone(),
    });
    let deps_pkg = deps_pkg_for_file(path, ctx)?;
    let origin = match deps_pkg.as_ref().and_then(|p| p.qualifier.clone()) {
        Some(name) => Origin::Dep(name),
        None => Origin::Local,
    };
    load_source(
        &source,
        canonical.parent().unwrap_or_else(|| Path::new(".")),
        deps_pkg.as_ref(),
        origin,
        ctx,
        file_id_of(&canonical),
    )?;
    // The synthesized module is nothing but a `Markdown` value, so the
    // renderer package is the one thing it can be missing — name it,
    // rather than leaving the checker to report an undefined type in a
    // file the user never wrote.
    if source_is_markdown && !ctx.defined.contains("Markdown") {
        return Err(CanonError::CheckError {
            message: format!(
                "`{}` is a Markdown document, which needs the `canon/markdown` package: run `canon add canon/markdown`",
                path.display()
            ),
            span: Span::default(),
        });
    }
    Ok(())
}

/// The id spans lexed from `path` carry (`error::file_id` over the
/// path as displayed) — the one place a path becomes an id, so the
/// loader and the format phase agree on it.
pub fn file_id_of(path: &Path) -> u32 {
    crate::error::file_id(&path.display().to_string())
}

/// A file's vendored-package context (it lives under `deps/` or the
/// project's `bindgen/`).
struct DepsPkg {
    /// The path-derived WIT interface URN,
    /// `"<ns>:<name>/<iface>@<version>"`, for a file sitting *directly*
    /// in the package directory. WIT interfaces are flat within a
    /// package, so only top-level files are binding files; files in
    /// nested directories are ordinary vendored source and get `None`.
    urn_base: Option<String>,
    /// The package's name segment — its qualifier in `name.Type` —
    /// for a file under `deps/`; the project's own `bindgen/` is not a
    /// package of its own.
    qualifier: Option<String>,
}

/// True for a lowercase-kebab package namespace or name segment
/// (matching the OCI / wkg package-name grammar Canon adopts).
fn valid_pkg_seg(seg: &str) -> bool {
    !seg.is_empty()
        && seg
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// True for a non-empty semver-ish version string (`1.2.3`,
/// `0.3.3`, …).
fn valid_pkg_version(version: &str) -> bool {
    !version.is_empty()
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '+')
}

/// When `path` lives under one of the project's vendored trees
/// (`deps/` or `bindgen/`), parse the versioned package directory it
/// belongs to and derive the file's binding URN (see [`DepsPkg`]).
/// Identity is validated where it lives — the path — so a malformed
/// vendor layout is an error here, with nothing left for file contents
/// to get wrong. Returns `None` for ordinary project files.
fn deps_pkg_for_file(path: &Path, ctx: &LoadCtx) -> Result<Option<DepsPkg>> {
    if let Some(root) = ctx.deps_dir.as_deref() {
        if let Some(pkg) = vendored_pkg_for_file(path, root)? {
            return Ok(Some(pkg));
        }
    }
    if let Some(root) = ctx.bindgen_dir.as_deref() {
        if let Some(pkg) = vendored_pkg_for_file(path, root)? {
            return Ok(Some(DepsPkg {
                qualifier: None,
                ..pkg
            }));
        }
    }
    Ok(None)
}

/// The per-root half of [`deps_pkg_for_file`].
fn vendored_pkg_for_file(path: &Path, root: &Path) -> Result<Option<DepsPkg>> {
    let Ok(rel) = path.strip_prefix(root) else {
        return Ok(None);
    };
    let root_label = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "deps".to_string());
    let rel_str = rel.to_string_lossy().replace('\\', "/");
    let label = format!("{root_label}/{rel_str}");
    let components: Vec<&str> = rel_str.split('/').collect();
    if components.len() < 3 {
        // `deps/foo.can` or `deps/acme/foo.can` — no package directory
        // to belong to, so no identity can be derived.
        return Err(CanonError::CheckError {
            message: format!(
                "vendored file `{label}` must live under `{root_label}/<namespace>/<name>@<version>/`"
            ),
            span: Span::default(),
        });
    }
    let (ns, dir) = (components[0], components[1]);
    let Some((name, version)) = dir.split_once('@') else {
        return Err(CanonError::CheckError {
            message: format!(
                "vendored package directory `{root_label}/{ns}/{dir}/` is missing its version (expected `{root_label}/{ns}/{dir}@<version>/`)",
            ),
            span: Span::default(),
        });
    };
    if !valid_pkg_seg(ns) || !valid_pkg_seg(name) || !valid_pkg_version(version) {
        return Err(CanonError::CheckError {
            message: format!(
                "malformed vendored package directory `{root_label}/{ns}/{dir}/` (expected `{root_label}/<namespace>/<name>@<version>/` with a lowercase kebab name and a semver-ish version)",
            ),
            span: Span::default(),
        });
    }
    let urn_base = (components.len() == 3).then(|| {
        let stem = components[2].trim_end_matches(".can").replace('_', "-");
        format!("{ns}:{name}/{stem}@{version}")
    });
    Ok(Some(DepsPkg {
        urn_base,
        qualifier: Some(name.to_string()),
    }))
}

/// Derive the binding-base URN a *bundled* file's package-relative path
/// spells, when it has the versioned shape
/// `<ns>/<name>@<version>/<iface>.can`. Lenient counterpart of
/// [`vendored_pkg_for_file`]: the bundled tree ships with the compiler,
/// so a non-versioned path is simply an ordinary source file, never an
/// error.
pub(crate) fn urn_base_for_bundled_path(rel: &str) -> Option<String> {
    let components: Vec<&str> = rel.split('/').collect();
    if components.len() != 3 {
        return None;
    }
    let (ns, dir, file) = (components[0], components[1], components[2]);
    let (name, version) = dir.split_once('@')?;
    if !valid_pkg_seg(ns) || !valid_pkg_seg(name) || !valid_pkg_version(version) {
        return None;
    }
    let stem = file.strip_suffix(".can")?.replace('_', "-");
    Some(format!("{ns}:{name}/{stem}@{version}"))
}

fn load_source(
    source: &str,
    dir: &Path,
    deps_pkg: Option<&DepsPkg>,
    origin: Origin,
    ctx: &mut LoadCtx,
    file: u32,
) -> Result<()> {
    let mut scanner = Scanner::in_file(source, file);
    let tokens = scanner.scan_tokens()?;
    let mut parser = Parser::new(tokens);
    let mut module = parser.parse()?;
    // A vendored top-level file's path seeds the base URN — a binding
    // file is recognized by shape, not by a header. Rewrite runs before
    // resolve_new_syntax so the produced FunctionDefs go through the
    // same PascalCase / trait-impl / constructor normalisation as
    // hand-written functions.
    let seed_urn = deps_pkg.and_then(|p| p.urn_base.as_deref());
    apply_bindings(&mut module.items, seed_urn);
    resolve_new_syntax(&mut module);

    let other_items = module.items;
    register_defined_names(&other_items, ctx, &origin);
    inject_json_prelude(&other_items, ctx)?;
    inject_html_prelude(&other_items, ctx)?;
    inject_string_prelude(&other_items, ctx)?;
    discover_references(&other_items, dir, &origin, ctx)?;
    ctx.extend_items(other_items, origin);
    Ok(())
}

/// Load a bundled file's source. References inside the source resolve
/// against the bundled registry only — the bundle is in-memory, so
/// there are no local-disk roots to search.
fn load_bundled_source(
    pkg: &'static BundledPackage,
    current: &'static BundledFile,
    ctx: &mut LoadCtx,
) -> Result<()> {
    let other_items = parsed_bundled_items(current)?;
    register_defined_names(&other_items, ctx, &Origin::Bundled(pkg.name));
    // Stdlib files render through `-> String` too (`web/html.can`'s
    // escaping, `time/now.can`'s padding) — the same prelude rule
    // applies to them. `seen_bundled` already holds `string.can`'s own
    // key by the time its items get here, so this terminates.
    inject_string_prelude(&other_items, ctx)?;
    discover_bundled_references(&other_items, current, ctx)?;
    ctx.extend_items(other_items, Origin::Bundled(pkg.name));
    Ok(())
}

/// Lex + parse + bind + resolve a bundled file, memoised per file.
///
/// Bundled sources are `'static`, and the processing here depends only
/// on `(current.path, current.source)` — `apply_bindings` seeds its URN
/// from the path, `resolve_new_syntax` is a pure rewrite, and neither
/// touches load context. So the finished item list is cached and cloned
/// on reuse: each stdlib file is lexed/parsed once per process rather
/// than once per referrer. Under `canon test <dir>` this collapses the
/// stdlib parse from once-per-test-file to once total. `Item` is cheap
/// to clone (it's a plain AST), and the cache key pairs the path with
/// the source pointer so a path collision can never return the wrong
/// bytes.
fn parsed_bundled_items(current: &'static BundledFile) -> Result<Vec<Item>> {
    // Key: (path, source pointer) — see the doc comment above.
    type Cache = HashMap<(&'static str, usize), Vec<Item>>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(Cache::new()));
    let key = (current.path, current.source.as_ptr() as usize);
    if let Some(items) = cache.lock().unwrap().get(&key) {
        return Ok(items.clone());
    }

    let mut scanner = Scanner::in_file(
        current.source,
        crate::error::file_id(&format!("canon/{}", current.path)),
    );
    let tokens = scanner.scan_tokens()?;
    let mut parser = Parser::new(tokens);
    let mut module = parser.parse()?;
    // A bundled file at a versioned package path
    // (`wasi/random@0.3.0/random.can`) seeds its path-derived URN,
    // exactly like a vendored file under `deps/`.
    let seed_urn = urn_base_for_bundled_path(current.path);
    apply_bindings(&mut module.items, seed_urn.as_deref());
    resolve_new_syntax(&mut module);

    let items = module.items;
    cache.lock().unwrap().insert(key, items.clone());
    Ok(items)
}

// ---------------------------------------------------------------------------
// Package-qualified names
// ---------------------------------------------------------------------------
//
// A name resolves within its own package before anything outside it,
// so a project's `Key` shadows the prelude's. The loaded module is one
// flat item list, though, and the checker keys everything by name — so
// once every file is in, each declaration the module holds under a
// contested name is given one internal spelling: the project's keeps
// the plain name, and a foreign package's becomes its qualified name,
// `canon.Key`, exactly as a reference spells it. References follow:
// inside the package that declares it and from any other foreign
// package that reaches it. A qualified spelling written for a name
// nothing shadows is an error — the plain name is the one form.

/// Where an item came from: the project itself (its `src/` and
/// `bindgen/`), a bundled package, or a vendored dependency by name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Origin {
    Local,
    Bundled(&'static str),
    Dep(String),
}

impl Origin {
    /// The package's spelling in a qualified name.
    fn qualifier(&self) -> &str {
        match self {
            Origin::Local => "",
            Origin::Bundled(name) => name.rsplit('/').next().unwrap_or(name),
            Origin::Dep(name) => name,
        }
    }
}

fn qualify_shadowed(items: &mut [Item], origins: &[Origin]) -> Result<()> {
    let mut declared: HashMap<&Origin, HashSet<&str>> = HashMap::new();
    for (item, origin) in items.iter().zip(origins) {
        if let Item::TypeDef(td) = item {
            declared
                .entry(origin)
                .or_default()
                .insert(td.name.name.as_str());
        }
    }
    let declarers = |name: &str| -> Vec<&Origin> {
        let mut out: Vec<&Origin> = declared
            .iter()
            .filter(|(_, names)| names.contains(name))
            .map(|(origin, _)| *origin)
            .collect();
        out.sort_by_key(|o| o.qualifier().to_string());
        out
    };
    // The internal spelling of `name` as `origin` declares it.
    let internal = |origin: &Origin, name: &str| -> String {
        if *origin == Origin::Local || declarers(name).len() < 2 {
            name.to_string()
        } else {
            format!("{}.{name}", origin.qualifier())
        }
    };
    let mut renames: HashMap<&Origin, HashMap<String, String>> = HashMap::new();
    for (item, origin) in items.iter().zip(origins) {
        let mut names: Refs = Refs::new();
        collect_item_refs(item, &mut names);
        if let Item::TypeDef(td) = item {
            names.insert(td.name.name.clone(), td.name.span);
        }
        for (name, span) in names {
            if let Some((pkg, plain)) = crate::ast::qualified_name(&name) {
                let Some(target) = declarers(plain)
                    .into_iter()
                    .find(|o| o.qualifier() == pkg)
                    .cloned()
                else {
                    return Err(CanonError::CheckError {
                        message: format!("`{pkg}` declares no `{plain}` (in `{name}`)"),
                        span,
                    });
                };
                if internal(&target, plain) != name {
                    return Err(CanonError::CheckError {
                        message: format!(
                            "`{name}`: nothing shadows `{plain}`, so the plain name is its \
                             one spelling — write `{plain}`"
                        ),
                        span,
                    });
                }
                continue;
            }
            if *origin == Origin::Local {
                continue;
            }
            let own = declared
                .get(origin)
                .is_some_and(|d| d.contains(name.as_str()));
            let target = if own {
                origin.clone()
            } else {
                let foreign: Vec<&Origin> = declarers(&name)
                    .into_iter()
                    .filter(|o| **o != Origin::Local && *o != origin)
                    .collect();
                match foreign.as_slice() {
                    [one] => (*one).clone(),
                    _ => continue,
                }
            };
            let spelling = internal(&target, &name);
            if spelling != name {
                renames.entry(origin).or_default().insert(name, spelling);
            }
        }
    }
    for (item, origin) in items.iter_mut().zip(origins) {
        if let Some(map) = renames.get(origin) {
            rename_item(item, map);
        }
    }
    Ok(())
}

fn rename_item(item: &mut Item, map: &HashMap<String, String>) {
    let rename = |id: &mut Ident| {
        if let Some(to) = map.get(&id.name) {
            id.name = to.clone();
        }
    };
    match item {
        Item::TypeDef(td) => {
            rename(&mut td.name);
            rename_ty(&mut td.body, map);
        }
        Item::Function(f) => {
            if let Some(r) = &mut f.receiver {
                rename(r);
            }
            rename(&mut f.name);
            for p in &mut f.params {
                rename_ty(&mut p.ty, map);
            }
            rename_ty(&mut f.return_ty, map);
            for e in &mut f.body.exprs {
                rename_expr(e, map);
            }
        }
    }
}

fn rename_ty(ty: &mut TypeExpr, map: &HashMap<String, String>) {
    match ty {
        TypeExpr::Named { name, generics, .. } => {
            if let Some(to) = map.get(name) {
                *name = to.clone();
            }
            for g in generics {
                rename_ty(g, map);
            }
        }
        TypeExpr::Union { variants: tys, .. } | TypeExpr::Product { fields: tys, .. } => {
            for t in tys {
                rename_ty(t, map);
            }
        }
        TypeExpr::Repeat { ty, .. } => rename_ty(ty, map),
        TypeExpr::Function {
            params, return_ty, ..
        } => {
            for p in params {
                rename_ty(p, map);
            }
            rename_ty(return_ty, map);
        }
    }
}

fn rename_expr(expr: &mut Expr, map: &HashMap<String, String>) {
    let rename = |id: &mut Ident| {
        if let Some(to) = map.get(&id.name) {
            id.name = to.clone();
        }
    };
    match expr {
        Expr::Ident(id) => rename(id),
        Expr::Constructor {
            name,
            type_args,
            args,
            ..
        } => {
            rename(name);
            for t in type_args {
                rename_ty(t, map);
            }
            for a in args {
                rename_expr(a, map);
            }
        }
        Expr::MethodCall {
            receiver,
            method,
            type_args,
            args,
            ..
        } => {
            rename_expr(receiver, map);
            rename(method);
            for t in type_args {
                rename_ty(t, map);
            }
            for a in args {
                rename_expr(a, map);
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            rename_expr(scrutinee, map);
            for arm in arms {
                rename_ty(&mut arm.param_ty, map);
                rename_ty(&mut arm.return_ty, map);
                for e in &mut arm.body.exprs {
                    rename_expr(e, map);
                }
            }
        }
        Expr::Try { inner, .. } | Expr::Await { inner, .. } => rename_expr(inner, map),
        Expr::Lambda {
            params,
            return_ty,
            body,
            ..
        } => {
            for p in params {
                rename_ty(&mut p.ty, map);
            }
            rename_ty(return_ty, map);
            for e in &mut body.exprs {
                rename_expr(e, map);
            }
        }
        Expr::ProductValue { fields, .. } => {
            for f in fields {
                rename_expr(f, map);
            }
        }
        Expr::FieldAccess {
            receiver, field, ..
        } => {
            rename_expr(receiver, map);
            rename(field);
        }
        Expr::JsonLit { parts, .. } => {
            for p in parts {
                if let JsonLitPart::Interp(e) = p {
                    rename_expr(e, map);
                }
            }
        }
        Expr::HtmlLit { parts, .. } => {
            for p in parts {
                if let HtmlLitPart::Interp(e) = p {
                    rename_expr(e, map);
                }
            }
        }
        Expr::FormatLit { parts, .. } => {
            for p in parts {
                if let FormatLitPart::Interp(e) = p {
                    rename_expr(e, map);
                }
            }
        }
        Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {}
    }
}

// ---------------------------------------------------------------------------
// Naming
// ---------------------------------------------------------------------------

/// Convert a PascalCase type name to its kebab-case file stem.
/// `UserRole` → `user-role`, `HttpServer` → `http-server`, `Color` → `color`
pub fn kebab_case(s: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if c.is_ascii_uppercase() && i > 0 && chars[i - 1].is_ascii_lowercase() {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}
