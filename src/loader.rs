use crate::ast::{
    extract_receiver_from_params, resolve_new_syntax, Block, Expr, ExternWasm, FunctionDef, Ident,
    Import, Item, LitPart, MatchArm, Module, Param, TypeExpr,
};
use crate::bindgen;
use crate::error::{CanonError, Result, Span, SOURCE};

use crate::packed::unpacked;
use crate::settled::settled;
use crate::syntax::spans::numbered;
use crate::syntax::tree::{File, Item as SyntaxItem};
use crate::syntax::types::names_interface;
use crate::syntax::NAMELESS;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

/// Walk `items` and rewrite function-type aliases into real
/// `Item::Function`s with `extern_wasm` populated, when the file is a
/// binding file — recognized by *shape and path*, never by a header.
/// `seed_urn` is the WIT interface URN the
/// file's dependency path spells (`<ns>/<name>@<ver>/<iface>/main.can`),
/// and `None` means the file is ordinary source and nothing is
/// rewritten.
///
/// Rewrite rules, given a seed:
///   * A camelCase alias whose first parameter is a resource declared
///     in the same file (`X = Handle`) is that resource's method —
///     `set = (Headers * String * String) -> Headers` derives
///     `#[method]headers.set`. This is the one surviving camelCase
///     form, kept by the hand-written `wasi:http/types` file whose
///     calls the HTTP world emits inline.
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
// `canon add`, which copies it into a project's `src/`.

/// One package shipped with the compiler.
#[derive(Debug, Clone, Copy)]
pub struct BundledPackage {
    /// Canonical name, e.g. `"canon"` (the stdlib) or `"acme/http-kit"`, derived from the package's
    /// directory path under `packages/<namespace>/<package>/`.
    pub name: &'static str,
    /// Every `.can` file under the package root, sorted alphabetically by
    /// package-relative path.
    pub files: &'static [BundledFile],
    /// The package's `wit/` and `components/` files, vendored beside its
    /// sources by `canon add`; paths relative to the package root.
    pub assets: &'static [BundledAsset],
}

/// A non-source file of a bundled package.
#[derive(Debug, Clone, Copy)]
pub struct BundledAsset {
    /// Path relative to the package root, e.g. `"components/sqlite.wasm"`.
    pub path: &'static str,
    pub bytes: &'static [u8],
}

/// One file inside a bundled package.
#[derive(Debug, Clone, Copy)]
pub struct BundledFile {
    /// Path relative to the package root, e.g. `"wasi/clocks@0.3.3/monotonic-clock/main.can"`.
    /// Always uses `/` separators.
    pub path: &'static str,
    /// What the file declares, packed at build time.
    pub tree: &'static str,
    /// The file as it is written.
    pub written: &'static str,
    /// The equations, packed, from which `tree` was generated, if any.
    pub equations: Option<&'static str>,
    /// Build-time absolute path. Used by the LSP for go-to-definition when
    /// the binary is run against its source tree. For an installed binary
    /// this path won't exist on the user's filesystem; the LSP must cope
    /// (same caveat as the previous `CARGO_MANIFEST_DIR` baked-in path).
    pub abs_path: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/bundled_packages.rs"));

/// The one bundled package every program sees without vendoring it: the
/// standard library. Its names are global; the other bundled packages'
/// names reach a program only as its dependencies.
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
        // This covers `use canon/wasi/clocks/monotonic-clock`.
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
    /// Every declaration loaded, as its file writes it, by the piece that
    /// the items the passes read of it carry.
    pub pieces: HashMap<u32, Arc<Item>>,
    /// Per file id, the internal spelling of each name it uses that
    /// two modules declare (`Id` → `billing.Id`).
    pub spellings: HashMap<u32, HashMap<String, String>>,
    /// Errors from the generic-instantiation pass (`monomorph::expand`),
    /// reported through `check_loaded` alongside the checker's own.
    pub expand_errors: Vec<CanonError>,
    /// Loaded from a package's `src/` folder rather than an entry file:
    /// a library, which needs no entry and builds to a component
    /// exporting its constructors.
    pub library: bool,
    /// The laws of the local files, checked and never run.
    pub laws: Vec<FunctionDef>,
    /// Why no body follows from them, reported once they are well typed.
    pub refusal: Option<CanonError>,
    /// The entry `canon test` writes, calling each test of the file.
    pub harness: Vec<Item>,
}

/// A user-authored Canon source file as the loader saw it on disk.
/// Used by the pipeline to enforce canonical formatting (see
/// `enforce_format` in `main.rs`).
#[derive(Debug, Clone)]
pub struct LoadedSource {
    pub path: PathBuf,
    pub source: String,
    /// The file's import lines, as the core has them (`Name <- path`).
    pub written_imports: Vec<String>,
    /// The import lines the file needs: one per name it takes from
    /// outside its own folder and the prelude, sorted. The format phase
    /// reports a difference from `written_imports`; `--fix` writes these.
    pub imports: Vec<String>,
}

#[derive(Default)]
struct LoadCtx {
    /// Loaded by `canon test`.
    is_tested: bool,
    /// Every declaration loaded, as `LoadResult::pieces` has them.
    pieces: HashMap<u32, Arc<Item>>,
    refusal: Option<CanonError>,
    /// Per file whose laws ask for bodies: the spellings of the names that
    /// were found for it. No program can write one, so they never meet
    /// another declaration.
    found: HashMap<u32, HashMap<String, String>>,
    seen: HashSet<PathBuf>,
    /// Deduplicates bundled imports so a single package is loaded once even
    /// when multiple files transitively reference it. Keyed by absolute
    /// bundled file path (`pkg.name + "/" + file.path`).
    seen_bundled: HashSet<String>,
    items: Vec<Item>,
    /// Where each entry of `items` was declared, index for index.
    homes: Vec<Home>,
    /// The file each entry of `items` came from, index for index.
    files: Vec<u32>,
    /// The passages between what is refused, whichever file wrote them.
    /// Per file: the homes each imported name resolved to.
    file_imports: HashMap<u32, HashMap<String, Vec<Home>>>,
    /// Per file: the name and path of each import it needs (see `LoadedSource::imports`).
    required: HashMap<u32, BTreeSet<(String, String)>>,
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
    /// Type declarations by the module that declares them: a file
    /// resolves a name its own module declares before anything else.
    module_types: HashSet<(Home, String)>,
    /// The local package's root — the entry file's directory — from
    /// which local modules are named.
    local_root: PathBuf,
    /// The local package's name, which spells its root module in a
    /// qualified name: the project directory's name.
    local_name: String,
    /// Lazily-built declaration index over `<project_root>/bindgen/`:
    /// declared name → declaring files.
    bindgen_decls: Option<HashMap<String, Vec<PathBuf>>>,
    /// Lazily-built declaration index over the dependencies.
    deps_decls: Option<HashMap<String, Vec<PathBuf>>>,
    /// References that resolved nowhere, paired with a local `.can` that
    /// *declares* the name. Resolution is name → file, so a file no
    /// reference can name is never read and its constructors never
    /// exist. Recorded here rather than reported on the spot: a name
    /// declared alongside others in an already-loaded file resolves
    /// fine, and only the finished module can tell the two apart.
    unnamed_decls: Vec<(String, Span, PathBuf)>,
    /// Entered at a file that is no program: the one it is a part of may
    /// declare, in a file of any name, what this one takes from it.
    is_part: bool,
    /// What each name leads to, by the file that declares it.
    led: HashMap<(PathBuf, String), Led>,
    /// Lazily-built declaration index over the local package, rooted at
    /// `local_root`.
    local_decls: Option<HashMap<String, Vec<PathBuf>>>,
    /// User-authored sources accumulated during load (entry + transitive
    /// local imports). Mirrors `seen` but keeps each file's full
    /// text so callers can validate canonical formatting later.
    local_sources: Vec<LoadedSource>,
    /// Root of the project that contains the entry file, identified by
    /// the nearest ancestor directory carrying a structural project
    /// marker (a `src/` tree of `.can` files, `wit/`, or `bindgen/`).
    /// `None`
    /// when the entry is a loose `.can` file outside any project (in that
    /// case references resolve via the local tree and bundled packages
    /// only).
    ///
    /// When set, reference discovery consults `<project_root>/bindgen/` —
    /// where `canon install` writes the bindings materialized from the
    /// project's `wit/` sources.
    project_root: Option<PathBuf>,
    /// Canonicalized view of every dependency the entry's sources reach
    /// (`crate::deps::dir`, laid out `<ns>/<name>@<version>/`), when they
    /// have one.
    ///
    /// `Some` enables two things: reference discovery resolves names
    /// against the dependencies, and `load_into` recognizes files under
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
/// `.can` files, or a `wit/` or `bindgen/` tree (see
/// `install::is_project_root`; there is no manifest file). Returns
/// that directory, or `None` if the walk reaches the filesystem root
/// without finding one. Used to anchor the `bindgen/` lookup so a
/// project's installed bindings are reachable from any source file
/// beneath the project root.
fn find_project_root(start: &Path) -> Option<PathBuf> {
    crate::install::find_project_root(start)
}

/// The local package's name: its directory's, as a qualifier spells it.
fn local_package_name(root: &Path) -> String {
    root.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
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
    // items of their own — by the name written, before `qualify_names`
    // spelled a contested one (`rust.Comment`).
    let mut provided: HashSet<&str> = HashSet::new();
    for item in &module.items {
        match item {
            Item::Function(f) => {
                provided.insert(crate::ast::plain_name(&f.name.name));
            }
            Item::TypeDef(t) => {
                provided.insert(crate::ast::plain_name(&t.name.name));
                if let TypeExpr::Union { variants, .. } = &t.body {
                    for v in variants {
                        if let TypeExpr::Named { name, .. } = v {
                            provided.insert(crate::ast::plain_name(name));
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
            file_stem(name),
        ),
        span: *span,
    })
}

/// The stem of the file that declares what the core calls `name`.
fn file_stem(name: &str) -> String {
    kebab_case(crate::syntax::written(name))
}

pub fn load_text(path: &Path, source: &str) -> Result<LoadResult> {
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    let ctx = LoadCtx {
        local_root: dir.to_path_buf(),
        local_name: local_package_name(dir),
        ..LoadCtx::default()
    };
    load(
        ctx,
        vec![(path.to_path_buf(), source.to_string())],
        dir,
        false,
    )
}

/// Loads the file at `path` as an editor holds it: `source`, saved or
/// not, a program or any other file of its package.
pub fn load_open(path: &Path, source: &str) -> Result<LoadResult> {
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    let mut ctx = LoadCtx::within(dir)?;
    let file = tree(source, file_id_of(path))?;
    ctx.is_part = !file.items.iter().any(is_entry);
    load(
        ctx,
        vec![(path.to_path_buf(), source.to_string())],
        dir,
        true,
    )
}

/// Whether a program, a server or a page starts at `item`.
fn is_entry(item: &SyntaxItem) -> bool {
    let SyntaxItem::Passage(p) = item else {
        return false;
    };
    match p.gives() {
        Some("Response") => p.inputs[0].head() == Some("Request"),
        gives => matches!(gives, Some("Init" | "Run")),
    }
}

/// The program entered at `entries`, its errors where the source has them.
fn load(
    mut ctx: LoadCtx,
    entries: Vec<(PathBuf, String)>,
    dir: &Path,
    library: bool,
) -> Result<LoadResult> {
    let mut sources = Vec::new();
    for (path, source) in entries {
        sources.push((source.clone(), file_id_of(&path)));
        ctx.seen.insert(path.clone());
        if let Some((pkg, file)) = bundled_twin(&path) {
            ctx.seen_bundled
                .insert(format!("{}/{}", pkg.name, file.path));
        }
        ctx.local_sources.push(LoadedSource {
            path,
            source,
            written_imports: Vec::new(),
            imports: Vec::new(),
        });
    }
    let read = load_program(&mut ctx, &sources, dir);
    let (module, entry_items_start, spellings, expand_errors, laws) = read.map_err(placed)?;
    Ok(LoadResult {
        module,
        entry_items_start,
        local_sources: ctx.local_sources,
        pieces: ctx.pieces,
        spellings,
        expand_errors,
        laws,
        refusal: ctx.refusal,
        library,
        harness: Vec::new(),
    })
}

type Spellings = HashMap<u32, HashMap<String, String>>;

/// The whole program, where the entry's items start, how each file spells
/// its names, what is wrong in it and the laws the checker tries.
type Program = (Module, usize, Spellings, Vec<CanonError>, Vec<FunctionDef>);

fn load_program(ctx: &mut LoadCtx, sources: &[(String, u32)], dir: &Path) -> Result<Program> {
    let mut entry_items_start = load_entry_sources(sources, dir, ctx)?;
    derive_from_shapes(ctx, &mut entry_items_start)?;
    settle_measures(ctx, &mut entry_items_start)?;
    let mut items = std::mem::take(&mut ctx.items);
    let spellings = qualify_names(&mut items, ctx);
    carry_once(&mut items, &mut entry_items_start);
    ctx.finish_imports();
    let mut module = Module {
        imports: Vec::new(),
        items,
        span: Span::default(),
        wit: project_wit(ctx.project_root.as_deref())?,
    };
    unnamed_decl_error(&module, &ctx.unnamed_decls)?;
    let (expand_errors, minted) = crate::monomorph::expand(&mut module);
    entry_items_start += minted;
    crate::checker::settle_fields(&mut module);
    let laws = take_laws(&mut module, &mut entry_items_start);
    Ok((module, entry_items_start, spellings, expand_errors, laws))
}

/// `error` in the words of the source, the passes having read the core.
pub fn placed(error: CanonError) -> CanonError {
    let at = *error.span();
    let error = match at.file & SOURCE {
        0 => error.reworded(crate::syntax::shown),
        _ => error.moved(at.with_file(at.file & !SOURCE)),
    };
    error.reworded(crate::syntax::aloud)
}

impl LoadResult {
    /// What the source writes at `span`.
    pub fn written(&self, span: &Span) -> Option<&str> {
        let is_it = |src: &&LoadedSource| file_id_of(&src.path) == span.file;
        let source = &self.local_sources.iter().find(is_it)?.source;
        source.get(span.start..span.end)
    }
}

/// A law has nothing to run: it leaves the program for the checker.
fn take_laws(module: &mut Module, entry_items_start: &mut usize) -> Vec<FunctionDef> {
    let mut laws = Vec::new();
    let mut items = Vec::new();
    let start = *entry_items_start;
    for (i, item) in std::mem::take(&mut module.items).into_iter().enumerate() {
        match item {
            Item::Function(f) if f.is_law() => {
                *entry_items_start -= usize::from(i < start);
                laws.push(f);
            }
            item => items.push(item),
        }
    }
    module.items = items;
    laws
}

/// Loads the program entered at `entry`, or, where `entry` is a
/// package's `src/` folder, the library it holds: every file at the top
/// of the folder, its tests left out, is the entry.
pub fn load_module(entry: &Path) -> Result<LoadResult> {
    load_entry(entry, false)
}

/// Loads a test file, and what writes a number as a text: `canon test`
/// says what a failed example gives.
pub fn load_tests(entry: &Path) -> Result<LoadResult> {
    load_entry(entry, true)
}

fn load_entry(entry: &Path, is_tested: bool) -> Result<LoadResult> {
    let canonical = entry.canonicalize().map_err(|err| CanonError::CheckError {
        message: format!("could not resolve `{}`: {}", entry.display(), err),
        span: Span::default(),
    })?;
    let library = canonical.is_dir();
    let entries: Vec<PathBuf> = if library {
        let mut files: Vec<PathBuf> = fs::read_dir(&canonical)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension().is_some_and(|e| e == "can")
                    && !p.to_string_lossy().ends_with("_test.can")
            })
            .collect();
        files.sort();
        files
    } else {
        vec![canonical.clone()]
    };
    let dir = if library {
        canonical.as_path()
    } else {
        canonical.parent().unwrap_or_else(|| Path::new("."))
    };
    let mut sources = Vec::new();
    for path in entries {
        let source = fs::read_to_string(&path).map_err(|err| CanonError::CheckError {
            message: format!("could not read `{}`: {}", path.display(), err),
            span: Span::default(),
        })?;
        sources.push((path, source));
    }
    let mut ctx = LoadCtx::within(dir)?;
    ctx.is_tested = is_tested;
    load(ctx, sources, dir, library)
}

fn deps_of(dir: &Path) -> Result<Option<PathBuf>> {
    crate::deps::dir(dir).map_err(|message| CanonError::CheckError {
        message,
        span: Span::default(),
    })
}

/// The WIT a project's bindings import: each source directly under its
/// `wit/` and its dependencies', parsed as `canon install` parses it and
/// merged over the vendored WASI. `None` when the project declares none.
fn project_wit(root: Option<&Path>) -> Result<Option<std::sync::Arc<wit_parser::Resolve>>> {
    let Some(root) = root else {
        return Ok(None);
    };
    let entries = crate::install::import_paths(root).map_err(|e| CanonError::CheckError {
        message: e.0,
        span: Span::default(),
    })?;
    if entries.is_empty() {
        return Ok(None);
    }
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
fn load_entry_sources(sources: &[(String, u32)], dir: &Path, ctx: &mut LoadCtx) -> Result<usize> {
    // Every entry file's names are defined before any file's references
    // are followed, so one entry file never loads another.
    let mut modules = Vec::new();
    for (source, file) in sources {
        let home = { ctx.local_sources.iter() }
            .find(|source| file_id_of(&source.path) == *file)
            .and_then(|source| bundled_twin(&source.path))
            .map_or_else(
                || ctx.home_in(dir, Origin::Local),
                |(pkg, file)| bundled_home(pkg, file),
            );
        let mut module = ctx.module_of(source, *file, dir, &home)?;
        // The entry file is never a binding file (binding files live in
        // vendored package directories), so no bindings rewrite applies.
        resolve_new_syntax(&mut module);
        ctx.note_written(*file, &module.imports);
        register_defined_names(&module.items, ctx, &home);
        modules.push((module, *file, home));
    }
    for ((module, file, home), (source, _)) in modules.iter().zip(sources) {
        let items = &module.items;
        inject_json_prelude(items, ctx)?;
        inject_html_prelude(items, ctx)?;
        inject_int_prelude(items, ctx)?;
        inject_string_prelude(items, ctx)?;
        discover_references(source, &module.imports, items, dir, home, *file, ctx)?;
    }
    if ctx.is_tested {
        load_family(ctx, "String")?;
    }
    let start = ctx.items.len();
    for (module, file, home) in modules {
        ctx.extend_items(module.items, home, file);
    }
    Ok(start)
}

/// The JSON readers and writers `crate::derive` writes for the types
/// the program reads from or writes to JSON, and the `T => String` of
/// each error type it returns without one, each loaded with its type's
/// home and file as if declared beside it, together with the prelude
/// module they go through. All of it goes ahead of the entry file's own items, like
/// any declaration the program did not write.
fn derive_from_shapes(ctx: &mut LoadCtx, entry_items_start: &mut usize) -> Result<()> {
    let before = ctx.items.len();
    if let Some((model, update)) = crate::ast::web_message_reader(&ctx.items) {
        let index = ctx
            .items
            .iter()
            .position(|item| matches!(item, Item::TypeDef(td) if td.name.name == model));
        if let Some(index) = index {
            derived_items(ctx, index, "update", vec![update]);
        }
        // The update reads a product message through `Field`, which
        // has to be known as `Json` before the readers are derived.
        load_bundled_once(ctx, "canon/Json")?;
    }
    let homes = &ctx.homes;
    let written = |i: usize| !matches!(homes[i].origin, Origin::Bundled(_));
    // Two packages' types of one name (`mcp`'s `Fault` and `acp`'s) are
    // two shapes: told apart by their spellings, which the sources leave
    // out, a type's file resolving the names written beside it. The
    // prelude's names are the ones `derive` goes by: another's type of
    // one of them is told apart too.
    let mut spelled = ctx.items.clone();
    let mut spellings: BTreeSet<String> = BTreeSet::new();
    let of_prelude: HashSet<&str> = (ctx.items.iter().zip(&ctx.homes))
        .filter_map(|(item, home)| match item {
            Item::TypeDef(td) if home.origin == Origin::Bundled(PRELUDE) => {
                Some(td.name.name.as_str())
            }
            _ => None,
        })
        .collect();
    let prelude = format!("{}.", ctx.package_name(&Origin::Bundled(PRELUDE)));
    let mut maps = contested_names(&ctx.items, ctx);
    for names in maps.values_mut() {
        names.retain(|name, spelling| {
            let is_taken = of_prelude.contains(name.as_str());
            if is_taken && !spelling.contains('.') {
                *spelling = format!("own.{name}");
            }
            !is_taken || !spelling.starts_with(&prelude)
        });
        spellings.extend(names.values().filter(|s| s.contains('.')).cloned());
    }
    for (item, file) in spelled.iter_mut().zip(&ctx.files) {
        if let Some(names) = maps.get(file) {
            crate::ast::rename_item(item, names);
        }
    }
    let names = spellings.into_iter().map(|spelling| {
        let name = crate::ast::plain_name(&spelling).to_string();
        (spelling, name)
    });
    let names: HashMap<String, String> = names.collect();
    let plain = |mut derived: Vec<crate::derive::Derived>| {
        let items = derived.iter_mut().flat_map(|d| &mut d.items);
        items.for_each(|item| crate::ast::rename_item(item, &names));
        derived
    };
    let mut derived = plain(crate::derive::json_codecs(&spelled, written));
    let shown = plain(crate::derive::shown(&spelled, written));
    let equalities = plain(crate::derive::equalities(&spelled, written));
    let json = ctx.items.len() != before || !derived.is_empty();
    let displays = !shown.is_empty();
    let compares = !equalities.is_empty();
    if !json && !displays && !compares {
        return Ok(());
    }
    for (k, equality) in equalities.into_iter().enumerate() {
        derived_items(ctx, equality.type_index, &format!("eq {k}"), equality.items);
    }
    for (k, display) in shown.into_iter().enumerate() {
        derived_items(
            ctx,
            display.type_index,
            &format!("shown {k}"),
            display.items,
        );
    }
    let mut is_required = false;
    for item in derived.iter_mut().flat_map(|d| &mut d.items) {
        crate::ast::each_name(item, &mut |name, _| is_required |= name == "Required");
    }
    if is_required {
        load_bundled_once(ctx, "canon/Required")?;
    }
    for (k, reader) in derived.into_iter().enumerate() {
        derived_items(ctx, reader.type_index, &k.to_string(), reader.items);
    }
    if json {
        for module in ["canon/Int", "canon/Json", "canon/Reverse"] {
            load_bundled_once(ctx, module)?;
        }
        load_family(ctx, "Encoded")?;
    }
    if displays {
        load_family(ctx, "String")?;
    }
    if compares {
        load_family(ctx, "Eq")?;
    }
    let at = *entry_items_start;
    let items: Vec<Item> = ctx.items.drain(before..).collect();
    let homes: Vec<Home> = ctx.homes.drain(before..).collect();
    let files: Vec<u32> = ctx.files.drain(before..).collect();
    *entry_items_start += items.len();
    ctx.items.splice(at..at, items);
    ctx.homes.splice(at..at, homes);
    ctx.files.splice(at..at, files);
    Ok(())
}

/// Whether `item` reads or writes in JSON a type that declares a unit: the
/// compiler makes it where the type stands (`syntax::units`).
pub fn counts_in_json(item: &Item) -> bool {
    let Item::Function(f) = item else {
        return false;
    };
    let inputs = f.params.iter().filter_map(|p| match &p.ty {
        TypeExpr::Named { name, .. } => Some(&name[..]),
        _ => None,
    });
    let mut inputs = inputs.chain(f.receiver.as_ref().map(|r| &r.name[..]));
    if f.name.name != "Encoded" && !inputs.any(|name| name == "Json") {
        return false;
    }
    let mut names = HashSet::new();
    crate::ast::each_name(&mut item.clone(), &mut |name, _| {
        names.insert(name.clone());
    });
    let is_one = f.params.len() + usize::from(f.receiver.is_some())
        - usize::from(f.name.name == "Self")
        == 1;
    is_one
        && (names.contains("UnitDigits") && names.contains("Encoded")
            || names.contains("UnitsRead"))
}

/// Brings what the measures are read from JSON with, or leaves their
/// readers and writers out of a program that has no JSON.
fn settle_measures(ctx: &mut LoadCtx, entry_items_start: &mut usize) -> Result<()> {
    let (mut is_kept, before) = (Vec::new(), ctx.items.len());
    let has_json = ctx.defined_bundled.contains("JsonEntries");
    let is_made: Vec<bool> = ctx.items.iter().map(counts_in_json).collect();
    is_kept.extend(is_made.iter().map(|is| has_json || !is));
    if has_json && is_made.contains(&true) {
        load_bundled_once(ctx, "canon/JsonUnits")?;
    }
    is_kept.resize(ctx.items.len(), true);
    let at = is_kept[..*entry_items_start]
        .iter()
        .filter(|is| **is)
        .count();
    let made = ctx.items.len() - before;
    fn settle<T>(all: &mut Vec<T>, is_kept: &[bool], at: usize, made: usize) {
        let mut is_kept = is_kept.iter();
        all.retain(|_| *is_kept.next().unwrap());
        let start = all.len() - made;
        all[at..].rotate_left(start - at);
    }
    settle(&mut ctx.items, &is_kept, at, made);
    settle(&mut ctx.homes, &is_kept, at, made);
    settle(&mut ctx.files, &is_kept, at, made);
    *entry_items_start = at + made;
    Ok(())
}

/// Loads a bundled module unless an earlier step did.
fn load_bundled_once(ctx: &mut LoadCtx, module: &str) -> Result<()> {
    if let Some((pkg, file)) = resolve_bundled_use(module) {
        if ctx
            .seen_bundled
            .insert(format!("{}/{}", pkg.name, file.path))
        {
            load_bundled_source(pkg, file, ctx)?;
        }
    }
    Ok(())
}

/// Loads `items`, made by the compiler, as if declared beside the type at
/// `type_index`.
fn derived_items(ctx: &mut LoadCtx, type_index: usize, label: &str, items: Vec<Item>) {
    let file = ctx.files[type_index];
    let home = ctx.homes[type_index].clone();
    let path = crate::error::file_path(file).unwrap_or_default();
    let text = crate::error::file_id(&format!("{path} (derived {label})"));
    let module = Module {
        imports: vec![],
        items,
        span: crate::packed::NOWHERE,
        wit: None,
    };
    let mut module = ctx.kept(numbered(module, text));
    resolve_new_syntax(&mut module);
    ctx.extend_items(module.items, home, file);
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
    load_bundled_once(ctx, "canon/Int")
}

/// Members of an implicit constructor family can come from separate
/// handwritten and synthesized modules, just like explicit references.
fn load_family(ctx: &mut LoadCtx, name: &str) -> Result<()> {
    for (pkg, file) in bundled_decl_matches(name, false) {
        if ctx
            .seen_bundled
            .insert(format!("{}/{}", pkg.name, file.path))
        {
            load_bundled_source(pkg, file, ctx)?;
        }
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
/// the Int prelude — the module loads when a render site appears,
/// beside any `String` constructor the program declares (`Error =>
/// String`): the family is open.
fn inject_string_prelude(other_items: &[Item], ctx: &mut LoadCtx) -> Result<()> {
    if !items_use_rendering(other_items) {
        return Ok(());
    }
    load_family(ctx, "String")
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
            matches!(
                method.name.as_str(),
                "print" | "Print" | "eprint" | "Eprint"
            ) || (method.name == "String" && args.is_empty())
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
        Expr::Try { inner, .. } => expr_uses_rendering(inner),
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
        Expr::Try { inner, .. } => expr_uses_int_parse(inner),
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
    load_bundled_once(ctx, "canon/Json")?;
    load_family(ctx, "Encoded")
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
            LitPart::Static(_) => false,
            // The interpolation itself needs `Escaped`, whatever the
            // inner expression is.
            LitPart::Interp(_) => true,
        }),
        Expr::JsonLit { parts, .. } => parts.iter().any(|p| match p {
            LitPart::Static(_) => false,
            LitPart::Interp(e) => expr_uses_html_machinery(e),
        }),
        // A format string needs no HTML machinery itself, but a hole may.
        Expr::FormatLit { parts, .. } => parts.iter().any(|p| match p {
            LitPart::Static(_) => false,
            LitPart::Interp(e) => expr_uses_html_machinery(e),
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
        Expr::Try { inner, .. } => expr_uses_html_machinery(inner),
        Expr::Lambda { body, .. } => body.exprs.iter().any(expr_uses_html_machinery),
        Expr::ProductValue { fields, .. } => fields.iter().any(expr_uses_html_machinery),
        Expr::FieldAccess { receiver, .. } => expr_uses_html_machinery(receiver),
        Expr::Ident(_) | Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {
            false
        }
    }
}

fn expr_uses_json_machinery(expr: &Expr) -> bool {
    use crate::ast::LitPart;
    match expr {
        Expr::JsonLit { parts, .. } => parts.iter().any(|p| match p {
            LitPart::Static(_) => false,
            LitPart::Interp(e) => {
                // The interpolation itself needs `Encoded`, whatever the
                // inner expression is.
                let _ = e;
                true
            }
        }),
        Expr::HtmlLit { parts, .. } => parts.iter().any(|p| match p {
            LitPart::Static(_) => false,
            LitPart::Interp(e) => expr_uses_json_machinery(e),
        }),
        // A format string needs no JSON machinery itself, but a hole may.
        Expr::FormatLit { parts, .. } => parts.iter().any(|p| match p {
            LitPart::Static(_) => false,
            LitPart::Interp(e) => expr_uses_json_machinery(e),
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
        Expr::Try { inner, .. } => expr_uses_json_machinery(inner),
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
//      `<kebab(Z)>.can` or `<kebab(Z)>/main.can`, skipping dependencies (`<name>@<version>`),
//      `bindgen/`, `target/`, and hidden directories;
//   2. the project's `bindgen/` tree, by declared name;
//   3. the dependencies, by declared name;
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
    "Bool", "Err", "False", "Float", "Future", "Handle", "Int", "Json", "Never", "None", "Ok",
    "Option", "Result", "Self", "Some", "Stream", "String", "True", "Unit",
];

/// Builtin method names (mirrors the checker's `is_known_method`).
/// Calling one of these can never mean "load a file" — they're implemented by the codegen directly.
const UNDISCOVERABLE_METHODS: &[&str] = &[
    "add",
    "append",
    "bitAnd",
    "bitOr",
    "bitXor",
    "byteAt",
    "concat",
    "contains",
    "div",
    "empty",
    "eprint",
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
    "print",
    "rem",
    "remove",
    "shl",
    "shr",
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
fn register_defined_names(items: &[Item], ctx: &mut LoadCtx, home: &Home) {
    for item in items {
        let name = match item {
            Item::TypeDef(td) => &td.name.name,
            Item::Function(f) => &f.name.name,
        };
        ctx.defined.insert(name.clone());
        if let Origin::Bundled(_) = home.origin {
            ctx.defined_bundled.insert(name.clone());
        }
        if let Item::TypeDef(_) = item {
            if home.origin == Origin::Local {
                ctx.defined_types.insert(name.clone());
            }
            ctx.module_types.insert((home.clone(), name.clone()));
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
        Expr::Constructor {
            name,
            type_args,
            args,
            ..
        } => {
            add_ref(&name.name, name.span, skip, out);
            for g in type_args {
                collect_ty_refs(g, skip, out);
            }
            for a in args {
                collect_expr_refs(a, skip, out);
            }
        }
        Expr::MethodCall {
            receiver,
            method,
            type_args,
            args,
            ..
        } => {
            add_ref(&method.name, method.span, skip, out);
            for g in type_args {
                collect_ty_refs(g, skip, out);
            }
            // `ByteAt` answers `Option<Byte>`: the chain after it names
            // `Byte` without spelling it.
            if method.name == "ByteAt" {
                add_ref("Byte", method.span, skip, out);
            }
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
        Expr::Try { inner, .. } => collect_expr_refs(inner, skip, out),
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
        Expr::JsonLit { parts, .. }
        | Expr::HtmlLit { parts, .. }
        | Expr::FormatLit { parts, .. } => {
            for p in parts {
                if let LitPart::Interp(e) = p {
                    collect_expr_refs(e, skip, out);
                }
            }
        }
        Expr::Ident(_) | Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {}
    }
}

/// The files of the package that a name leads to, each with the name it
/// declares.
type Led = Rc<Vec<(PathBuf, String)>>;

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
/// `dir` is the referencing file's directory — its own folder. A name
/// resolves through the file's import for it, else its own folder, else
/// the prelude; one declared anywhere else, or by the folder and the
/// prelude both, must be imported, and the line it needs is recorded for the format phase
/// (`LoadedSource::imports`). Loading a discovered file recursively
/// discovers *its* references, so a single type reference pulls in the
/// whole closure.
fn discover_references(
    source: &str,
    imports: &[Import],
    items: &[Item],
    dir: &Path,
    home: &Home,
    file: u32,
    ctx: &mut LoadCtx,
) -> Result<()> {
    let written = written_imports(imports)?;
    let words = source.split(|c: char| !c.is_alphanumeric());
    let said: HashSet<String> = words.map(crate::syntax::core_name).collect();
    let mut refs = Refs::new();
    for item in items.iter().filter(|item| !counts_in_json(item)) {
        collect_item_refs(item, &mut refs);
    }
    for (name, span) in refs {
        if is_undiscoverable(&name) {
            continue;
        }
        if let Some(import) = written.get(name.as_str()) {
            let targets = resolve_import(import, home, file, ctx)?;
            let implicit = implicit_candidates(&name, dir);
            if !same_files(&targets, &implicit)
                || takes_from_prelude(&name, &implicit)
                || !dep_rivals(&name, home, &implicit, ctx)?.is_empty()
            {
                ctx.require(file, &name, &import.path);
            }
            continue;
        }
        if ctx.declares(home, &name) {
            load_namesake(&name, &*tree(source, file)?, dir, home, ctx)?;
            continue;
        }
        if !said.contains(&name) {
            let known = said
                .iter()
                .map(|name| (name, written.get(name).map(|i| &i.path[..])));
            if resolve_unsaid(&name, span, known, dir, home, file, ctx)? {
                continue;
            }
        }
        resolve_reference(&name, span, dir, home, file, ctx)?;
    }
    Ok(())
}

/// A file's imports by the name its tree gives them; a name imported
/// twice is an error.
fn written_imports(imports: &[Import]) -> Result<HashMap<String, &Import>> {
    let mut written: HashMap<String, &Import> = HashMap::new();
    for import in imports {
        let name = crate::ast::capitalised(&import.name.name);
        if written.insert(name, import).is_some() {
            return Err(CanonError::CheckError {
                message: format!(
                    "`{}` is imported twice: a file names one declaration per name",
                    import.name.name
                ),
                span: import.name.span,
            });
        }
    }
    Ok(written)
}

/// Load what `Name from path` names: the declarations of the name in the
/// module the path spells.
fn resolve_import(
    import: &Import,
    home: &Home,
    file: u32,
    ctx: &mut LoadCtx,
) -> Result<Vec<Found>> {
    let name = crate::ast::capitalised(&import.name.name);
    let targets = ctx.module_declarers(&name, &import.path, home)?;
    if targets.is_empty() {
        return Err(undeclared(&name, &import.path, import.name.span));
    }
    let homes = targets.iter().map(|f| ctx.home_of(f)).collect();
    ctx.file_imports
        .entry(file)
        .or_default()
        .insert(name, homes);
    for f in &targets {
        load_found(f, ctx)?;
    }
    Ok(targets)
}

/// The dependencies declaring a type under `name` when a file of the
/// local package would otherwise take the prelude's (`found`, its
/// implicit candidates): `Key` from `redis` beside the prelude's
/// `Key<K>`.
fn dep_rivals(name: &str, home: &Home, found: &[Found], ctx: &mut LoadCtx) -> Result<Vec<Found>> {
    if home.origin != Origin::Local
        || found.is_empty()
        || !found.iter().all(|f| matches!(f, Found::Bundled(..)))
    {
        return Ok(Vec::new());
    }
    Ok(ctx
        .declarers(name)?
        .into_iter()
        .filter(|f| matches!(ctx.home_of(f).origin, Origin::Dep(_)))
        .filter(|f| profile_of(f, name).is_some_and(|p| !p.type_bodies.is_empty()))
        .collect())
}

/// Whether the file's own folder (`found`, the implicit candidates) takes
/// `name` from the prelude: its import says so.
fn takes_from_prelude(name: &str, found: &[Found]) -> bool {
    !found.is_empty()
        && found.iter().all(|f| matches!(f, Found::Local(_)))
        && !bundled_decl_matches(name, false).is_empty()
}

/// Whether two candidate sets are the same files.
fn same_files(a: &[Found], b: &[Found]) -> bool {
    let labels = |fs: &[Found]| fs.iter().map(Found::label).collect::<BTreeSet<_>>();
    labels(a) == labels(b)
}

/// Where `name` resolves without an import: the file's own folder
/// (`dir`, by the name → file rule), then the prelude. A type the own
/// folder declares shadows the prelude's.
fn implicit_candidates(name: &str, dir: &Path) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    // A file named after the type that declares nothing under the name
    // (a `list.can` program beside the prelude's `List`) is no candidate.
    for path in LoadCtx::local_stem_matches(dir, &file_stem(name)) {
        let program = path.extension().is_some_and(|e| e == "can");
        found.extend(local_found(path, name).filter(|f| !program || profile_of(f, name).is_some()));
    }
    // The prelude's wrappers (`src/`) shadow its binding substrate —
    // an internal layering detail of the package, not an ambiguity.
    for (pkg, file) in bundled_decl_matches(name, false) {
        found.push(Found::Bundled(pkg, file));
    }
    let mut unique: Vec<Found> = Vec::new();
    for f in found {
        if !unique.iter().any(|g| g.label() == f.label()) {
            unique.push(f);
        }
    }
    let defines_type = |f: &Found| profile_of(f, name).is_some_and(|p| !p.type_bodies.is_empty());
    if unique
        .iter()
        .any(|f| matches!(f, Found::Local(_)) && defines_type(f))
    {
        unique.retain(|f| matches!(f, Found::Local(_)));
    }
    unique
}

/// A local file declaring `name`, as a candidate: a file that is a
/// bundled file's own source is that bundled file — or, for a
/// `bindgen/` file a `src/` one shadows, no candidate unless the
/// shadowing file declares the name too.
fn local_found(path: PathBuf, name: &str) -> Option<Found> {
    match bundled_twin(&path) {
        Some((pkg, file)) => crate::syntax::names(&bundled_tree(file))
            .iter()
            .any(|n| n == name)
            .then_some(Found::Bundled(pkg, file)),
        None => Some(Found::Local(path)),
    }
}

/// How a candidate declares `name`.
fn profile_of(found: &Found, name: &str) -> Option<NameDeclProfile> {
    let type_bodies = crate::syntax::bodies(&*tree_of(found)?, name)?;
    Some(NameDeclProfile { type_bodies })
}

/// The tree of a file, read once.
fn tree_of(found: &Found) -> Option<Arc<File>> {
    match found {
        Found::Local(path) => local_tree(path),
        Found::Bundled(_, file) => Some(bundled_tree(file)),
    }
}

fn bundled_tree(file: &BundledFile) -> Arc<File> {
    tree(file.written, bundled_file_id(file)).unwrap_or_default()
}

fn local_tree(path: &Path) -> Option<Arc<File>> {
    let text = fs::read_to_string(path).ok()?;
    let text = match path.extension().is_some_and(|e| e == "md") {
        true => markdown_asset_source(path, &text),
        false => text,
    };
    tree(&text, file_id_of(path)).ok()
}

/// The files that the program at `path` names, and those that they do.
fn named_from(path: &Path) -> HashSet<PathBuf> {
    let dir = path.parent().unwrap_or(Path::new(""));
    let mut near = HashSet::new();
    let mut queue = vec![path.to_path_buf()];
    while let Some(path) = queue.pop() {
        let text = fs::read_to_string(&path).unwrap_or_default();
        let words = text.split(|c: char| !c.is_ascii_alphanumeric());
        let names: HashSet<&str> = words.filter(|w| crate::ast::is_type_name(w)).collect();
        for name in names {
            let found = LoadCtx::local_stem_matches(dir, &kebab_case(name));
            queue.extend(found.into_iter().filter(|p| near.insert(p.clone())));
        }
    }
    near
}

/// Whether the file at `path` is one of a package fetched or generated.
pub fn is_packaged(path: &Path) -> bool {
    path.iter().any(|s| s.to_string_lossy().contains('@'))
}

fn tree(text: &str, file: u32) -> Result<Arc<File>> {
    type Trees = HashMap<u32, (String, Arc<File>)>;
    static TREES: OnceLock<Mutex<Trees>> = OnceLock::new();
    let trees = TREES.get_or_init(Mutex::default);
    if let Some((read, tree)) = trees.lock().unwrap().get(&file) {
        if read == text {
            return Ok(tree.clone());
        }
    }
    let tree = Arc::new(crate::syntax::read(text, file)?);
    let read = (text.to_string(), tree.clone());
    trees.lock().unwrap().insert(file, read);
    Ok(tree)
}

fn load_found(found: &Found, ctx: &mut LoadCtx) -> Result<()> {
    match found {
        Found::Local(p) => load_into(p, ctx),
        Found::Bundled(pkg, file) => {
            let key = format!("{}/{}", pkg.name, file.path);
            if ctx.seen_bundled.insert(key) {
                load_bundled_source(pkg, file, ctx)?;
            }
            Ok(())
        }
    }
}

/// Load the type `name`, which the file does not write, where what it does
/// write (`said`, each with the module it is imported from) leads to one of
/// its package or of a dependency: the item of a `Values` it reads. The
/// nearest is meant, and two as near are an ambiguity.
fn resolve_unsaid<'a>(
    name: &str,
    span: Span,
    said: impl Iterator<Item = (&'a String, Option<&'a str>)>,
    dir: &Path,
    home: &Home,
    file: u32,
    ctx: &mut LoadCtx,
) -> Result<bool> {
    let meant = ctx.nearest(name, said, dir, home)?;
    if meant.len() > 1 {
        let paths: Vec<String> = meant.into_keys().collect();
        return Err(module_ambiguity(name, &paths, span));
    }
    let Some(found) = meant.into_values().next() else {
        return Ok(false);
    };
    let homes = found.iter().map(|f| ctx.home_of(f)).collect();
    let imports = ctx.file_imports.entry(file).or_default();
    imports.insert(name.to_string(), homes);
    for f in &found {
        load_found(f, ctx)?;
    }
    Ok(true)
}

fn resolve_reference(
    name: &str,
    span: Span,
    dir: &Path,
    home: &Home,
    file: u32,
    ctx: &mut LoadCtx,
) -> Result<()> {
    let found = implicit_candidates(name, dir);
    // The prelude is the last circle: a type the own package declares
    // in another folder wins over the prelude's, as an import.
    let own_package_first = !found.is_empty()
        && found.iter().all(|f| matches!(f, Found::Bundled(..)))
        && ctx.shadows_prelude(name);
    if found.is_empty() || own_package_first {
        return resolve_elsewhere(name, span, home, file, ctx, own_package_first);
    }
    if takes_from_prelude(name, &found) {
        let path = ctx.import_path(home, home);
        ctx.require(file, name, &path);
    }
    // A dependency declaring a prelude type's name contests it: the
    // prelude stays bare only where nothing else could be meant.
    let rivals = dep_rivals(name, home, &found, ctx)?;
    if !rivals.is_empty() {
        let paths: Vec<String> = found
            .iter()
            .chain(&rivals)
            .map(|f| ctx.import_path(home, &ctx.home_of(f)))
            .collect();
        return Err(module_ambiguity(name, &paths, span));
    }
    if found.iter().all(|f| ctx.loaded(f)) {
        return Ok(());
    }
    // Constructor/shape families (the language spec, § Types and
    // Functions, name-resolution rule 4): several files may declare the
    // same *function* name — one implementation per receiver type, like
    // `Length` on `Map` in map.can and on `Set` in set.can. A reference
    // to such a name loads every declaring file; call sites select by
    // receiver, and the checker's coherence guard reports real
    // conflicts. Type declarations under the name must all share one
    // canonical spelling (`Length = Int` in two files is one type).
    // Each load is seen-guarded, so a family member loaded early (a
    // prelude injection, an earlier reference) doesn't hide its
    // siblings.
    if found.len() > 1 {
        let profiles: Vec<Option<NameDeclProfile>> =
            found.iter().map(|f| profile_of(f, name)).collect();
        if !compatible(&profiles) {
            let paths: Vec<String> = found
                .iter()
                .map(|f| ctx.import_path(home, &ctx.home_of(f)))
                .collect();
            return Err(module_ambiguity(name, &paths, span));
        }
    }
    for f in &found {
        load_found(f, ctx)?;
    }
    Ok(())
}

/// A type its folder already declared may have passages in the file named
/// after it too, where that file says the same of the type.
fn load_namesake(name: &str, own: &File, dir: &Path, home: &Home, ctx: &mut LoadCtx) -> Result<()> {
    for path in LoadCtx::local_stem_matches(dir, &file_stem(name)) {
        let namesake = Found::Local(path);
        if ctx.loaded(&namesake) {
            continue;
        }
        let mut profiles = vec![profile_of(&namesake, name)];
        let own = crate::syntax::bodies(own, name);
        profiles.extend(own.map(|type_bodies| Some(NameDeclProfile { type_bodies })));
        for f in ctx.declarers(name)? {
            if ctx.loaded(&f) && ctx.home_of(&f) == *home {
                profiles.push(profile_of(&f, name));
            }
        }
        if compatible(&profiles) {
            load_found(&namesake, ctx)?;
        }
    }
    Ok(())
}

/// Whether the candidates' declarations of a name can all load: every
/// one declares it, and their type bodies agree.
fn compatible(profiles: &[Option<NameDeclProfile>]) -> bool {
    profiles.iter().all(Option::is_some) && distinct_bodies(profiles) < 2
}

/// A name neither the file's own folder nor the prelude declares: find
/// the one other module that does, load it, and record the import the
/// file needs — unless the own folder declares it in a file not named
/// after it, which is noted for `unnamed_decl_error` instead. With
/// `own_package_only`, only the file's own package is searched.
fn resolve_elsewhere(
    name: &str,
    span: Span,
    home: &Home,
    file: u32,
    ctx: &mut LoadCtx,
    own_package_only: bool,
) -> Result<()> {
    let mut modules: BTreeMap<String, Vec<Found>> = BTreeMap::new();
    let mut unnamed: Option<PathBuf> = None;
    for f in ctx.declarers(name)? {
        let h = ctx.home_of(&f);
        if own_package_only && h.origin != home.origin {
            continue;
        }
        match f {
            Found::Local(path) if h == *home => unnamed = Some(path),
            f => modules
                .entry(ctx.import_path(home, &h))
                .or_default()
                .push(f),
        }
    }
    // The file's own folder declares it, in a file of another name (a
    // variant beside its union): that is the one meant, whatever other
    // modules or packages declare under the name.
    if let Some(path) = unnamed {
        if ctx.is_part {
            return load_found(&Found::Local(path), ctx);
        }
        ctx.unnamed_decls.push((name.to_string(), span, path));
        return Ok(());
    }
    if modules.len() > 1 {
        let paths: Vec<String> = modules.into_keys().collect();
        return Err(module_ambiguity(name, &paths, span));
    }
    let Some((path, found)) = modules.into_iter().next() else {
        return Ok(());
    };
    let homes = found.iter().map(|f| ctx.home_of(f)).collect();
    ctx.file_imports
        .entry(file)
        .or_default()
        .insert(name.to_string(), homes);
    ctx.require(file, name, &path);
    for f in &found {
        load_found(f, ctx)?;
    }
    Ok(())
}

/// How `source` declares `name`: function bodies are always
/// family-eligible; type definitions carry their canonical spelling so
/// the caller can check that co-declared types are structurally
/// identical (one type, merged) rather than a genuine clash. `None`
/// when the file doesn't parse or doesn't declare the name at all.
struct NameDeclProfile {
    type_bodies: Vec<String>,
}

impl LoadCtx {
    fn rooted(dir: &Path, deps_dir: Option<PathBuf>) -> Self {
        let project_root = find_project_root(dir);
        let bindgen_dir = project_root.as_ref().map(|root| root.join("bindgen"));
        LoadCtx {
            local_root: dir.to_path_buf(),
            local_name: local_package_name(project_root.as_deref().unwrap_or(dir)),
            project_root,
            deps_dir: deps_dir.and_then(|d| d.canonicalize().ok()),
            bindgen_dir: bindgen_dir.and_then(|d| d.canonicalize().ok()),
            ..LoadCtx::default()
        }
    }

    /// Rooted at the package that `dir` is a folder of.
    fn within(dir: &Path) -> Result<Self> {
        let mut ctx = LoadCtx::rooted(dir, deps_of(dir)?);
        let src = ctx.project_root.as_ref().map(|root| root.join("src"));
        if let Some(src) = src.filter(|src| dir.starts_with(src)) {
            ctx.local_root = src;
        }
        Ok(ctx)
    }

    /// The file `stem` names in the folder `dir`: `<stem>.can`, or a
    /// Markdown document `<stem>.md` — referencing the PascalCase name
    /// it kebab-cases to (`Notes` → `notes.md`) loads its contents as a
    /// `Markdown` value, so markdown lives in `.md`, not in string
    /// literals (`load_into` synthesizes the Canon module).
    fn local_stem_matches(dir: &Path, stem: &str) -> Vec<PathBuf> {
        ["can", "md"]
            .iter()
            .map(|ext| dir.join(format!("{stem}.{ext}")))
            .filter(|p| p.is_file())
            .collect()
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

    /// Every local `.can` that declares `name`, anywhere under the local
    /// package's root — by declaration rather than by file stem, which
    /// is what finds a file no reference can name.
    fn local_decl_matches(&mut self, name: &str) -> Vec<PathBuf> {
        let root = self.local_root.clone();
        let index = self
            .local_decls
            .get_or_insert_with(|| build_decl_index(&root, true));
        index.get(name).cloned().unwrap_or_default()
    }

    /// Whether a reference to `name` from a file at `home` needs no
    /// discovery: a type its own module already declared, or a method
    /// (a camelCase binding). A constructor declares nothing but its
    /// bodies — `Model => Html` in the entry still needs the file that
    /// declares `Html`, the prelude's or a sibling's — so a function's
    /// PascalCase name never counts. A prelude declaration never counts
    /// either: a constructor family spans files, and a member loaded
    /// early must not hide its siblings (see `defined_bundled`).
    fn declares(&self, home: &Home, name: &str) -> bool {
        let own_type = !matches!(home.origin, Origin::Bundled(_))
            && self
                .module_types
                .contains(&(home.clone(), name.to_string()));
        own_type
            || (self.defined.contains(name)
                && !self.defined_bundled.contains(name)
                && !crate::ast::is_type_name(name))
    }

    /// The files beside a program that declare what it calls `name`, in the
    /// `module` it is imported from or in its own folder, `dir`.
    fn near(
        &mut self,
        name: &str,
        module: Option<&str>,
        dir: &Path,
        home: &Home,
    ) -> Result<Vec<(PathBuf, String)>> {
        let found = match module {
            Some(module) => self.module_declarers(name, module, home)?,
            None => implicit_candidates(name, dir),
        };
        let local = found.into_iter().filter_map(|f| match f {
            Found::Local(path) => Some((path, name.to_string())),
            Found::Bundled(..) => None,
        });
        Ok(local.collect())
    }

    /// Where a resolved candidate lives.
    fn home_of(&self, found: &Found) -> Home {
        match found {
            Found::Bundled(pkg, file) => bundled_home(pkg, file),
            Found::Local(path) => {
                let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
                let origin = self
                    .deps_dir
                    .as_deref()
                    .and_then(|root| vendored_pkg_for_file(path, root).ok().flatten())
                    .and_then(|p| p.qualifier)
                    .map_or(Origin::Local, Origin::Dep);
                self.home_in(canonical.parent().unwrap_or_else(|| Path::new("")), origin)
            }
        }
    }

    /// The home of a file of `origin` in directory `dir`: its module is
    /// the folders between its package's root and `dir`.
    fn home_in(&self, dir: &Path, origin: Origin) -> Home {
        let deps_pkg_dir = self
            .deps_dir
            .as_deref()
            .and_then(|root| dir.strip_prefix(root).ok())
            .map(|rel| {
                // A dependency's `bindgen/` is its package root, as a
                // project's is.
                let inner: PathBuf = rel.components().skip(2).collect();
                inner
                    .strip_prefix("bindgen")
                    .map_or(inner.clone(), Path::to_path_buf)
            });
        let rel = deps_pkg_dir
            .or_else(|| {
                let root = self.bindgen_dir.as_deref()?;
                dir.strip_prefix(root).ok().map(Path::to_path_buf)
            })
            .or_else(|| {
                dir.strip_prefix(&self.local_root)
                    .ok()
                    .map(Path::to_path_buf)
            })
            .unwrap_or_default();
        Home {
            origin,
            binding: false,
            module: module_segments(rel.iter().filter_map(|c| c.to_str())),
        }
    }

    fn extend_items(&mut self, items: Vec<Item>, home: Home, file: u32) {
        self.homes.extend(std::iter::repeat_n(home, items.len()));
        self.files.extend(std::iter::repeat_n(file, items.len()));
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

/// The name of the type that is one of several refusals, `AOrB = AOrB1 +
/// AOrB2`, which no source writes.
fn refusals_of(item: &Item) -> Option<String> {
    let Item::TypeDef(td) = item else { return None };
    let TypeExpr::Union { variants, .. } = &td.body else {
        return None;
    };
    let name = &td.name.name;
    let first = variants.first()?.simple_name()?;
    (first.strip_suffix('1') == Some(name)).then(|| name.clone())
}

/// Each file writes the passages its refusals climb by, and those that
/// give a name: one of each is kept.
fn carry_once(items: &mut Vec<Item>, entry_items_start: &mut usize) {
    let cases: HashSet<_> = items.iter().filter_map(refusals_of).collect();
    let mut carried = HashSet::new();
    let mut at = 0;
    let start = *entry_items_start;
    items.retain(|item| {
        at += 1;
        let Item::Function(f) = item else { return true };
        let into = crate::ast::type_expr_canonical(&f.return_ty);
        let is_carried = cases.contains(&into) || carried_from(f).contains(NAMELESS);
        let is_new = !is_carried || carried.insert((carried_from(f), into));
        *entry_items_start -= usize::from(!is_new && at <= start);
        is_new
    });
}

/// What a constructor of one input takes.
fn carried_from(f: &FunctionDef) -> String {
    let receiver = f.receiver.iter().map(|r| r.name.clone());
    let params = { f.params.iter() }.map(|p| crate::ast::type_expr_canonical(&p.ty));
    receiver.chain(params).collect::<Vec<_>>().join(" ")
}

const SKIPPED_DIR_NAMES: &[&str] = &["bindgen", "target"];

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
                    if name.starts_with('.')
                        || SKIPPED_DIR_NAMES.contains(&name.as_str())
                        || crate::deps::is_dependency(&name)
                    {
                        continue;
                    }
                }
                stack.push(path);
            } else if path.to_string_lossy().ends_with("_test.can") {
                // What a test declares is its own.
            } else if path.extension().is_some_and(|x| x == "can") {
                let Some(tree) = local_tree(&path) else {
                    continue;
                };
                for name in crate::syntax::names(&tree) {
                    map.entry(name).or_default().push(path.clone());
                }
            } else if let Some(stem) = path
                .extension()
                .filter(|x| *x == "md")
                .and(path.file_stem())
                .and_then(|s| s.to_str())
            {
                // A Markdown asset declares the name it kebab-cases to.
                let name = crate::bindgen::naming::kebab_to_pascal(stem);
                map.entry(crate::syntax::core_name(&name))
                    .or_default()
                    .push(path.clone());
            }
        }
    }
    map
}

/// Every name the prelude declares, loaded or not — the vocabulary a
/// misspelt reference is measured against.
pub fn prelude_names() -> impl Iterator<Item = &'static str> {
    bundled_decl_index().keys().map(String::as_str)
}

/// Whether the prelude declares `name` where every file sees it.
pub(crate) fn is_prelude_name(name: &str) -> bool {
    let hits = bundled_decl_index().get(name).into_iter().flatten();
    let mut files = hits.map(|&(pi, fi)| &BUNDLED_PACKAGES[pi].files[fi]);
    files.any(|file| !file.path.contains('/'))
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
                for name in crate::syntax::names(&bundled_tree(file)) {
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
/// versioned `<ns>/<name>@<ver>/<iface>/main.can` path). When a name is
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
        .filter(|(_, f)| in_binding_tree(f.path) == referrer_is_bindgen)
        .collect();
    // A tier whose passages only answer `name` leaves its type to the other.
    let has_type = |(_, f): &(_, &'static BundledFile)| {
        let tree = bundled_tree(f);
        let mut items = tree.items.iter();
        items.any(|i| matches!(i, SyntaxItem::Type(t) if crate::syntax::core_name(&t.name) == name))
    };
    let all: Vec<_> = hits.iter().map(resolve).collect();
    match tier.is_empty() || !tier.iter().any(has_type) && all.iter().any(has_type) {
        true => all,
        false => tier,
    }
}

/// The names of the functions `module` declares.
fn functions(module: &Module) -> HashSet<String> {
    let types = module.items.iter().filter_map(|item| match item {
        Item::TypeDef(td) if td.function => Some(td.name.name.clone()),
        _ => None,
    });
    types.collect()
}

/// Mark the types of `module` that stand for the functions `written`, the
/// file before its bodies were found, declares. One the prelude already
/// declares (`ord = Ticket^2 => Order`) gains a constructor, not a second
/// type.
fn note_functions(module: &mut Module, written: Option<&Module>, outside: bool) {
    let declared = functions(written.unwrap_or(module));
    module.items.retain_mut(|item| {
        let Item::TypeDef(td) = item else { return true };
        if !declared.contains(&td.name.name) {
            return true;
        }
        td.function = true;
        let body = crate::ast::type_def_canonical(td);
        let is_it = |item: &Item| {
            matches!(item, Item::TypeDef(given)
                if given.function
                    && given.name.name == td.name.name
                    && crate::ast::type_def_canonical(given) == body)
        };
        let is_bundled = |(pkg, file): &(&BundledPackage, &BundledFile)| {
            let tree = unpacked(file.equations.unwrap_or(file.tree));
            pkg.name == PRELUDE && settled(tree).items.iter().any(is_it)
        };
        !outside
            || !bundled_decl_matches(&td.name.name, false)
                .iter()
                .any(is_bundled)
    });
}

/// Whether the file at `path` is one of the prelude's own, which every
/// program loads from the compiler.
pub fn is_bundled(path: &Path) -> bool {
    bundled_twin(path).is_some()
}

/// What the file at `path`, open as `source`, may name, each declaration
/// with its file: its own, those of its folder, of the modules it imports
/// from, and the prelude's. A declaration that does not read yet is left
/// out, and so is what does not resolve: a file being written loses
/// nothing else to it.
pub fn in_sight(path: &Path, source: &str) -> Vec<(PathBuf, SyntaxItem)> {
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    let (file, _) = crate::syntax::parser::parse_all(source, file_id_of(path));
    let mut out: Vec<(PathBuf, SyntaxItem)> = Vec::new();
    let mut add = |path: &Path, items: Vec<SyntaxItem>| {
        out.extend(items.into_iter().map(|item| (path.to_path_buf(), item)));
    };
    add(path, file.items.clone());
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut near: Vec<PathBuf> = entries.map(|e| e.path()).collect();
    near.retain(|p| {
        let is_module = p.to_string_lossy().ends_with(".can");
        is_module && !p.to_string_lossy().ends_with("_test.can") && p != path
    });
    near.sort();
    for near in near.iter().filter(|p| bundled_twin(p).is_none()) {
        add(near, local_tree(near).map_or(vec![], |t| t.items.clone()));
    }
    if let Ok(mut ctx) = LoadCtx::within(dir) {
        let home = ctx.home_in(dir, Origin::Local);
        for import in &file.imports {
            for (name, _) in &import.names {
                let core = crate::syntax::core_name(name);
                let found = ctx.module_declarers(&core, &import.path, &home);
                for found in found.unwrap_or_default() {
                    let at = match &found {
                        Found::Local(path) => path,
                        Found::Bundled(_, file) => Path::new(file.abs_path),
                    };
                    let tree = tree_of(&found).unwrap_or_default();
                    add(at, crate::syntax::declaring(&tree, name).cloned().collect());
                }
            }
        }
    }
    // A type of the package takes the place of the prelude's.
    let types = out.iter().filter_map(|(_, item)| match item {
        SyntaxItem::Type(t) => Some(t.name.clone()),
        _ => None,
    });
    let own: HashSet<String> = types.collect();
    let prelude = BUNDLED_PACKAGES.iter().filter(|p| p.name == PRELUDE);
    for file in prelude.flat_map(|p| p.files) {
        if Path::new(file.abs_path) == path {
            continue;
        }
        // Of the host, a program names the capabilities.
        let of_host = in_binding_tree(file.path);
        let items = bundled_tree(file).items.clone().into_iter();
        let items = items.filter(|item| match item {
            SyntaxItem::Type(t) => {
                !own.contains(&t.name)
                    && (!of_host || names_interface(&crate::syntax::core_name(&t.name), t.span))
            }
            SyntaxItem::Passage(_) if of_host => false,
            SyntaxItem::Passage(p) => p.gives().is_none_or(|name| !own.contains(name)),
            SyntaxItem::Example(..) => false,
        });
        out.extend(items.map(|item| (PathBuf::from(file.abs_path), item)));
    }
    out
}

/// The file that says what a type is to a file of laws: one of its folder, or
/// of the prelude.
fn telling(path: &Path, name: &str) -> Option<Rc<Module>> {
    let near = path.with_file_name(format!("{}.can", kebab_case(name)));
    let near = std::fs::read_to_string(near).unwrap_or_default();
    let of_prelude = |name: &str| {
        let found = bundled_decl_matches(&crate::syntax::core_name(name), false).into_iter();
        let trees: Vec<_> = found.map(|(_, file)| bundled_tree(file)).collect();
        { trees.iter() }
            .flat_map(|tree| crate::syntax::declaring(tree, name).cloned())
            .collect()
    };
    let near = crate::syntax::module(&near, 0, &of_prelude).ok();
    let near = near.map(|near| Rc::new(settled(near)));
    crate::laws::by_type(near)
        .remove(name)
        .or_else(|| telling_bundled(name))
}

/// The file of the prelude that says what a type is.
fn telling_bundled(name: &str) -> Option<Rc<Module>> {
    thread_local! {
        static PRELUDE_TYPES: HashMap<String, Rc<Module>> = {
            let files = bundled_package(PRELUDE).into_iter().flat_map(|p| p.files);
            let files = files.filter(|f| !f.path.contains('@'));
            let files = files.map(|f| numbered(unpacked(f.equations.unwrap_or(f.tree)), 0));
            let files = files.map(|module| Rc::new(settled(module)));
            crate::laws::by_type(files)
        };
    }
    PRELUDE_TYPES.with(|types| types.get(name).cloned())
}

/// `module` with the bodies that `canonc` finds for its `question`.
fn solved(module: &Module, question: String) -> Result<Module> {
    match crate::codegen::canonc::solved(question) {
        Some(answer) => crate::laws::answered(module, &answer),
        None => Err(CanonError::CheckError {
            message: "the solver stopped on these laws".to_string(),
            span: module.span,
        }),
    }
}

/// What the laws of a bundled file ask of `canonc`, if any wait for a body.
pub fn bundled_question(file: &BundledFile) -> Option<String> {
    let laws = numbered(unpacked(file.equations?), 0);
    crate::laws::question(&laws, &telling_bundled)
}

/// Discovery for a file inside a bundled package: no filesystem, so the
/// only root is the bundled registry itself, tiered by the referrer.
fn discover_bundled_references(
    imports: &[Import],
    items: &[Item],
    current: &'static BundledFile,
    home: &Home,
    file: u32,
    ctx: &mut LoadCtx,
) -> Result<()> {
    let referrer_is_bindgen = in_binding_tree(current.path);
    let written = written_imports(imports)?;
    let mut refs = Refs::new();
    for item in items.iter().filter(|item| !counts_in_json(item)) {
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
        if let Some(import) = written.get(name.as_str()) {
            resolve_import(import, home, file, ctx)?;
            continue;
        }
        let mut candidates = bundled_decl_matches(&name, referrer_is_bindgen);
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
                let mut profiles: Vec<Option<NameDeclProfile>> = candidates
                    .iter()
                    .map(|(pkg, file)| profile_of(&Found::Bundled(pkg, file), &name))
                    .collect();
                // A module's own declaration shadows its siblings'.
                let own_module = |i: usize| {
                    bundled_home(candidates[i].0, candidates[i].1) == *home
                        && profiles[i]
                            .as_ref()
                            .is_some_and(|p| !p.type_bodies.is_empty())
                };
                if distinct_bodies(&profiles) > 1 && (0..candidates.len()).any(own_module) {
                    let keep: Vec<bool> = candidates
                        .iter()
                        .map(|(pkg, file)| bundled_home(pkg, file) == *home)
                        .collect();
                    let mut k = keep.iter();
                    candidates.retain(|_| *k.next().unwrap());
                    let mut k = keep.iter();
                    profiles.retain(|_| *k.next().unwrap());
                }
                if compatible(&profiles) {
                    for (pkg, file) in &candidates {
                        let key = format!("{}/{}", pkg.name, file.path);
                        if ctx.seen_bundled.insert(key) {
                            load_bundled_source(pkg, file, ctx)?;
                        }
                    }
                    continue;
                }
                let paths: Vec<String> = candidates
                    .iter()
                    .map(|(pkg, file)| ctx.import_path(home, &bundled_home(pkg, file)))
                    .collect();
                return Err(module_ambiguity(&name, &paths, span));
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
/// The `= Markdown` alias reaches the `markdown` renderer through
/// the project's dependencies.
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
            '{' => lit.push_str("{{"),
            '}' => lit.push_str("}}"),
            c if (c as u32) < 0x20 => lit.push_str(&format!("\\x{:02x}", c as u32)),
            c => lit.push(c),
        }
    }
    format!("{name} = Markdown\n\nNothing -> {name}\n  {name} = \"{lit}\"\n")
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
        written_imports: Vec::new(),
        imports: Vec::new(),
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
                "`{}` is a Markdown document, which needs the `markdown` package: run `{}`",
                path.display(),
                crate::add::moved_add("markdown")
            ),
            span: Span::default(),
        });
    }
    Ok(())
}

/// `Name from path`, as the source calls what the core does `name`.
fn import_line(name: &str, path: &str) -> String {
    let name = crate::ast::capitalised(name);
    format!("{} from {path}", crate::syntax::written(&name))
}

/// The id spans lexed from `path` carry (`error::file_id` over the
/// path as displayed) — the one place a path becomes an id, so the
/// loader and the format phase agree on it.
pub fn file_id_of(path: &Path) -> u32 {
    crate::error::file_id(&path.display().to_string())
}

/// Whether `file` is one of the prelude's, which every program loads from
/// the compiler.
pub(crate) fn is_library(file: u32) -> bool {
    static FILES: OnceLock<HashSet<u32>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let packages = BUNDLED_PACKAGES.iter().filter(|pkg| pkg.name == PRELUDE);
        packages
            .flat_map(|pkg| pkg.files)
            .map(bundled_file_id)
            .collect()
    });
    files.contains(&file)
}

/// A file's vendored-package context (it lives under `deps/` or the
/// project's `bindgen/`).
struct DepsPkg {
    /// The path-derived WIT interface URN,
    /// `"<ns>:<name>/<iface>@<version>"`, for an interface module's
    /// `<iface>/main.can`; any other file is ordinary vendored source
    /// and gets `None`.
    urn_base: Option<String>,
    /// The package's name segment — its qualifier in `name.Type` —
    /// for a file under `deps/`; the project's own `bindgen/` is not a
    /// package of its own.
    qualifier: Option<String>,
}

/// True for a lowercase-kebab package namespace or name segment
/// (matching the OCI / wkg package-name grammar Canon adopts).
pub(crate) fn valid_pkg_seg(seg: &str) -> bool {
    !seg.is_empty()
        && seg
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// True for a non-empty semver-ish version string (`1.2.3`,
/// `0.3.3`, …).
pub(crate) fn valid_pkg_version(version: &str) -> bool {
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
    // A dependency's own bindings sit under its `bindgen/`, laid out as
    // a project's are.
    let urn_base = match &components[2..] {
        ["bindgen", binding @ ..] => urn_base_for_bundled_path(&binding.join("/")),
        _ => interface_of(&components).map(|iface| format!("{ns}:{name}/{iface}@{version}")),
    };
    Ok(Some(DepsPkg {
        urn_base,
        qualifier: Some(name.to_string()),
    }))
}

/// Derive the binding-base URN a *bundled* file's package-relative path
/// spells, when it has the versioned shape
/// `<ns>/<name>@<version>/<iface>/main.can`. Lenient counterpart of
/// [`vendored_pkg_for_file`]: the bundled tree ships with the compiler,
/// so a non-versioned path is simply an ordinary source file, never an
/// error.
pub(crate) fn urn_base_for_bundled_path(rel: &str) -> Option<String> {
    let components: Vec<&str> = rel.split('/').collect();
    let iface = interface_of(&components)?;
    let (ns, dir) = (components[0], components[1]);
    let (name, version) = dir.split_once('@')?;
    if !valid_pkg_seg(ns) || !valid_pkg_seg(name) || !valid_pkg_version(version) {
        return None;
    }
    Some(format!("{ns}:{name}/{iface}@{version}"))
}

/// Whether a bundled file sits in a versioned package's tree: an
/// interface's `main.can`, or a type's beside it
/// (`<ns>/<name>@<version>/<iface>/<type>/main.can`).
fn in_binding_tree(rel: &str) -> bool {
    let components: Vec<&str> = rel.split('/').collect();
    let [ns, dir, .., "main.can"] = components[..] else {
        return false;
    };
    components.len() >= 4
        && valid_pkg_seg(ns)
        && dir
            .split_once('@')
            .is_some_and(|(name, version)| valid_pkg_seg(name) && valid_pkg_version(version))
}

/// The WIT interface a versioned package path's file binds: each
/// interface is a module, `<ns>/<name>@<version>/<iface>/main.can`.
fn interface_of<'a>(components: &[&'a str]) -> Option<&'a str> {
    match components {
        [_, _, iface, "main.can"] if valid_pkg_seg(iface) => Some(iface),
        _ => None,
    }
}

fn load_source(
    source: &str,
    dir: &Path,
    deps_pkg: Option<&DepsPkg>,
    origin: Origin,
    ctx: &mut LoadCtx,
    file: u32,
) -> Result<()> {
    let home = ctx.home_in(dir, origin);
    let mut module = ctx.module_of(source, file, dir, &home)?;
    // A vendored top-level file's path seeds the base URN — a binding
    // file is recognized by shape, not by a header. Rewrite runs before
    // resolve_new_syntax so the produced FunctionDefs go through the
    // same PascalCase / trait-impl / constructor normalisation as
    // hand-written functions.
    let seed_urn = deps_pkg.and_then(|p| p.urn_base.as_deref());
    apply_bindings(&mut module.items, seed_urn);
    resolve_new_syntax(&mut module);
    ctx.note_written(file, &module.imports);

    let other_items = module.items;
    register_defined_names(&other_items, ctx, &home);
    inject_json_prelude(&other_items, ctx)?;
    inject_html_prelude(&other_items, ctx)?;
    inject_string_prelude(&other_items, ctx)?;
    discover_references(source, &module.imports, &other_items, dir, &home, file, ctx)?;
    ctx.extend_items(other_items, home, file);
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
    let (imports, other_items, written) = parsed_bundled_items(current)?;
    let home = bundled_home(pkg, current);
    let file = bundled_file_id(current);
    ctx.pieces.extend(written);
    register_defined_names(&other_items, ctx, &home);
    // Bundled files also parse and render. JSON reading an integer must
    // not depend on some other member happening to live in int.can.
    inject_int_prelude(&other_items, ctx)?;
    inject_string_prelude(&other_items, ctx)?;
    discover_bundled_references(&imports, &other_items, current, &home, file, ctx)?;
    ctx.extend_items(other_items, home, file);
    Ok(())
}

/// What a file imports, the items the passes read of it, and those it
/// writes, by their piece.
type Parsed = (Vec<Import>, Vec<Item>, HashMap<u32, Arc<Item>>);

/// The declarations of `module`, as `LoadResult::pieces` has them.
fn pieces(module: &Module) -> HashMap<u32, Arc<Item>> {
    let items = module.items.iter();
    let pieces = items.map(|item| (item.span().piece, Arc::new(item.clone())));
    pieces.collect()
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
fn parsed_bundled_items(current: &'static BundledFile) -> Result<Parsed> {
    // Key: (path, source pointer) — see the doc comment above.
    type Cache = HashMap<(&'static str, usize), Parsed>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(Cache::new()));
    let key = (current.path, current.tree.as_ptr() as usize);
    if let Some(parsed) = cache.lock().unwrap().get(&key) {
        return Ok(parsed.clone());
    }

    let file = bundled_file_id(current);
    let mut written = numbered(unpacked(current.tree), file);
    // A prelude just edited is ahead of the answers kept with the compiler.
    if current.equations == Some(current.tree) {
        if let Some(question) = bundled_question(current) {
            written = numbered(solved(&written, question)?, file);
        }
    }
    let kept = pieces(&written);
    let mut module = settled(written);
    // A bundled file at a versioned package path
    // (`wasi/random@0.3.0/random.can`) seeds its path-derived URN,
    // exactly like a vendored file under `deps/`.
    let seed_urn = urn_base_for_bundled_path(current.path);
    apply_bindings(&mut module.items, seed_urn.as_deref());
    let laws = current.equations.map(|laws| settled(unpacked(laws)));
    note_functions(&mut module, laws.as_ref(), false);
    resolve_new_syntax(&mut module);

    let parsed = (module.imports, module.items, kept);
    cache.lock().unwrap().insert(key, parsed.clone());
    Ok(parsed)
}

/// The id spans lexed from a bundled file carry.
pub(crate) fn bundled_file_id(file: &BundledFile) -> u32 {
    crate::error::file_id(&format!("canon/{}", file.path))
}

// ---------------------------------------------------------------------------
// Modules and qualified names
// ---------------------------------------------------------------------------
//
// A module is a folder, and a package is the root folder of a tree of
// them. Two modules may declare the same name; two declarations with
// the same body are one type wherever they sit (`Length = Int` in
// map.can and set.can). A name resolves within its own module first,
// then the rest of its package, where no module takes precedence, then
// other packages, which are all equal too. The loaded module is one
// flat item list, though, and the checker keys everything by name — so
// once every file is in, each declaration under a contested name is
// given one internal spelling, exactly as a reference spells it: the
// shortest run of folders, ending at its own, that tells it from the
// other declarations of the name in its package (`monotonic-clock.Now`),
// behind its package's name when another package declares the name
// too (`canon.Key`). References follow. A qualified spelling other
// than that one is an error — the plain name, when nothing contests
// it, is the one form.

/// Where an item came from: the project itself (its `src/` and
/// `bindgen/`), a bundled package, or a vendored dependency by name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Origin {
    Local,
    Bundled(&'static str),
    Dep(String),
}

/// Where an item was declared: its package; whether it sits in the
/// prelude's binding tier, which its wrappers shadow; and its module,
/// the folders from the package's root to its file, versions dropped.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Home {
    origin: Origin,
    binding: bool,
    module: Vec<String>,
}

/// Folder names as a qualifier spells them: `clocks@0.3.3` is `clocks`.
fn module_segments<'a>(folders: impl Iterator<Item = &'a str>) -> Vec<String> {
    folders
        .map(|f| f.split('@').next().unwrap_or(f).to_string())
        .collect()
}

fn bundled_home(pkg: &'static BundledPackage, file: &'static BundledFile) -> Home {
    let folders = file.path.rsplit_once('/').map_or("", |(dir, _)| dir);
    Home {
        origin: Origin::Bundled(pkg.name),
        binding: in_binding_tree(file.path),
        module: module_segments(folders.split('/').filter(|f| !f.is_empty())),
    }
}

/// How many different type bodies the candidates declare.
fn distinct_bodies(profiles: &[Option<NameDeclProfile>]) -> usize {
    let mut bodies: Vec<&String> = profiles
        .iter()
        .flatten()
        .flat_map(|p| &p.type_bodies)
        .collect();
    bodies.sort();
    bodies.dedup();
    bodies.len()
}

/// An import of `name` from the module `path`, which has none.
fn undeclared(name: &str, path: &str, span: Span) -> CanonError {
    CanonError::CheckError {
        message: format!(
            "`{name} from {path}`: no module `{path}` declares `{name}` — a path names a folder \
             from its package's root, behind the package's name when it is another package"
        ),
        span,
    }
}

fn module_ambiguity(name: &str, paths: &[String], span: Span) -> CanonError {
    let mut lines: Vec<String> = paths.iter().map(|p| format!("{name} from {p}")).collect();
    lines.sort();
    lines.dedup();
    CanonError::CheckError {
        message: format!(
            "`{name}` is ambiguous: more than one module declares it — import the one meant (`{}`)",
            lines.join("` or `")
        ),
        span,
    }
}

impl LoadCtx {
    /// A package's spelling in a qualified name.
    fn package_name(&self, origin: &Origin) -> String {
        match origin {
            Origin::Local => self.local_name.clone(),
            Origin::Bundled(name) => name.rsplit('/').next().unwrap_or(name).to_string(),
            Origin::Dep(name) => name.clone(),
        }
    }

    /// Every file that declares `name`, loaded or not: the local
    /// package, the project's bindings, vendored packages, the prelude.
    /// A vendored directory that isn't `<ns>/<name>@<version>/` is an
    /// error here, before its files are taken for the local package's.
    fn declarers(&mut self, name: &str) -> Result<Vec<Found>> {
        let mut found: Vec<Found> = Vec::new();
        let local = self.local_decl_matches(name);
        let bindgen = self.bindgen_decl_matches(name);
        let deps = self.deps_decl_matches(name);
        for path in &deps {
            deps_pkg_for_file(path, self)?;
        }
        for path in local.into_iter().chain(bindgen).chain(deps) {
            let Some(f) = local_found(path, name) else {
                continue;
            };
            if !found.iter().any(|g| g.label() == f.label()) {
                found.push(f);
            }
        }
        for (pkg, file) in bundled_decl_matches(name, true)
            .into_iter()
            .chain(bundled_decl_matches(name, false))
        {
            let f = Found::Bundled(pkg, file);
            if !found.iter().any(|g| g.label() == f.label()) {
                found.push(f);
            }
        }
        Ok(found)
    }

    /// The files declaring `name` in the module `path` spells, seen
    /// from `from`: a folder of its own package from the root (the
    /// root itself by the package's name), or another package's name
    /// and then its folders.
    fn module_declarers(&mut self, name: &str, path: &str, from: &Home) -> Result<Vec<Found>> {
        let segs: Vec<String> = path.split('.').map(str::to_string).collect();
        let own_package = self.package_name(&from.origin);
        let mut own = Vec::new();
        let mut foreign = Vec::new();
        for f in self.declarers(name)? {
            let h = self.home_of(&f);
            if h.origin == from.origin
                && (h.module == segs || (h.module.is_empty() && segs == [own_package.clone()]))
            {
                own.push(f);
            } else if segs.first() == Some(&self.package_name(&h.origin)) && h.module == segs[1..] {
                foreign.push(f);
            }
        }
        Ok(if own.is_empty() { foreign } else { own })
    }

    /// The path a file at `from` imports a declaration at `to` by.
    fn import_path(&self, from: &Home, to: &Home) -> String {
        let mut segs: Vec<String> = Vec::new();
        if from.origin != to.origin || to.module.is_empty() {
            segs.push(self.package_name(&to.origin));
        }
        segs.extend(to.module.iter().cloned());
        segs.join(".")
    }

    /// What a file of the package `home`, in `dir`, declares, with the
    /// bodies its laws ask for.
    fn module_of(&mut self, source: &str, file: u32, dir: &Path, home: &Home) -> Result<Module> {
        let written = numbered(self.written(source, file, dir, home)?, file);
        let outside = !matches!(home.origin, Origin::Bundled(_));
        let Some(found) = self.with_bodies(&written, file) else {
            let mut module = self.kept(written);
            note_functions(&mut module, None, outside);
            return Ok(module);
        };
        let written = settled(written);
        let mut module = self.kept(found);
        let names = crate::laws::names_found(&written, &module);
        crate::laws::state(&mut module, &written);
        note_functions(&mut module, Some(&written), outside);
        // By the order of the program, not of what the process read before.
        let nth = self.found.len() + 1;
        let names = names.into_iter().map(|name| {
            let spelling = format!("{FOUND}{nth}.{name}");
            (name, spelling)
        });
        let names = names.collect();
        for item in &mut module.items {
            crate::ast::rename_item(item, &names);
        }
        self.found.insert(file, names);
        Ok(module)
    }

    /// The program the passes read of `module`, whose declarations are kept
    /// as they are written.
    fn kept(&mut self, module: Module) -> Module {
        self.pieces.extend(pieces(&module));
        settled(module)
    }

    /// The declarations of a file of the package `home`, in `dir`.
    fn written(&mut self, source: &str, file: u32, dir: &Path, home: &Home) -> Result<Module> {
        let path = PathBuf::from(crate::error::file_path(file).unwrap_or_default());
        let read = tree(source, file)?;
        for import in &read.imports {
            for (name, span) in &import.names {
                let core = crate::syntax::core_name(name);
                if self.module_declarers(&core, &import.path, home)?.is_empty() {
                    return Err(undeclared(name, &import.path, *span));
                }
            }
        }
        let ctx = std::cell::RefCell::new(&mut *self);
        // Programs side by side in a folder see the files they name only.
        let is_package = dir.iter().any(|s| s == "src") || home.origin != Origin::Local;
        let near = (!is_package).then(|| named_from(&path));
        let find = |name: &str| {
            let near = near.as_ref();
            ctx.borrow_mut().declaring(name, &read, near, dir, home)
        };
        let module = crate::syntax::module(source, file, &find).map_err(|error| {
            let unknown = error.message().strip_prefix('`');
            let Some((name, _)) = unknown.and_then(|m| m.split_once("` is not known here")) else {
                return error;
            };
            let own = crate::syntax::names(&read);
            let hint = crate::checker::did_you_mean(name, own.iter().map(String::as_str));
            error.reworded(|message| format!("{message}{hint}"))
        })?;
        Ok(module)
    }

    /// What other files declare under `name`, as `file` in `dir` sees it:
    /// those `near`, where not every file of the folder is its package's.
    fn declaring(
        &mut self,
        name: &str,
        file: &File,
        near: Option<&HashSet<PathBuf>>,
        dir: &Path,
        home: &Home,
    ) -> Vec<SyntaxItem> {
        let core = crate::syntax::core_name(name);
        let import = file
            .imports
            .iter()
            .find(|i| i.names.iter().any(|(n, _)| n == name));
        let mut found = match import {
            Some(import) => self
                .module_declarers(&core, &import.path, home)
                .unwrap_or_default(),
            None => implicit_candidates(&core, dir),
        };
        let named = found.len();
        // The declaration of the folder before the same one of another.
        let mut others = self.declarers(&core).unwrap_or_default();
        others.sort_by_key(|found| self.home_of(found) != *home);
        found.extend(others);
        fn body_of<'a>(
            mut items: impl Iterator<Item = &'a SyntaxItem>,
        ) -> Option<&'a crate::syntax::tree::Node> {
            items.find_map(|item| match item {
                SyntaxItem::Type(t) => Some(&t.body),
                SyntaxItem::Passage(_) | SyntaxItem::Example(..) => None,
            })
        }
        let is_near = |found: &Found| match found {
            // A dependency sees nothing of the package that uses it.
            Found::Local(path) => {
                let is_own = home.origin == Origin::Local;
                is_packaged(path) || is_own && near.is_none_or(|near| near.contains(path))
            }
            Found::Bundled(..) => true,
        };
        // Two folders may each declare a type of this name: what the others
        // say is of the one that they see.
        let homes: Vec<Home> = found.iter().map(|found| self.home_of(found)).collect();
        let trees: Vec<_> = found.iter().map(tree_of).collect();
        let types = homes.iter().zip(&trees).filter_map(|(home, tree)| {
            let body = body_of(crate::syntax::declaring(tree.as_ref()?, name))?;
            (!matches!(home.origin, Origin::Bundled(_))).then_some((home, body))
        });
        let types: Vec<_> = types.collect();
        // A name that is not imported is of a part, and of the folder that
        // the type which holds it comes from, or else the prelude's.
        let of_prelude = { found.iter().zip(&trees) }
            .filter(|(found, _)| matches!(found, Found::Bundled(..)))
            .filter_map(|(_, tree)| tree.as_ref())
            .any(|tree| body_of(crate::syntax::declaring(tree, name)).is_some())
            && !self.shadows_prelude(&core);
        let mut beside: Vec<_> = { types.iter() }
            .map(|(at, body)| (self.import_path(home, at), body))
            .filter(|(path, _)| {
                of_prelude || file.imports.iter().any(|import| import.path == *path)
            })
            .collect();
        if import.is_none() && (of_prelude || beside.len() > 1) {
            let said: Vec<_> = { file.imports.iter() }
                .flat_map(|i| {
                    i.names
                        .iter()
                        .map(|(n, _)| (crate::syntax::core_name(n), &i.path))
                })
                .collect();
            let own = crate::syntax::names(file);
            let said = { said.iter() }
                .map(|(name, path)| (name, Some(&path[..])))
                .chain(own.iter().map(|name| (name, None)));
            let meant = self.nearest(&core, said, dir, home).unwrap_or_default();
            beside.retain(|(path, _)| meant.contains_key(path));
        }
        let beside = match beside[..] {
            [(_, body)] => Some(body),
            _ => None,
        };
        let sees = |home: &Home, file: &File| {
            let imports = file.imports.iter();
            let import = { imports }.find(|i| i.names.iter().any(|(n, _)| n == name));
            let is_it = |at: &Home| match import {
                Some(import) => self.import_path(home, at) == import.path,
                None => home == at,
            };
            types.iter().find(|(at, _)| is_it(at)).map(|(_, body)| body)
        };
        let mine = sees(home, file).or(beside);
        let mut seen: HashSet<String> = HashSet::new();
        let mut own = body_of(crate::syntax::declaring(file, name));
        let mut out = Vec::new();
        let mut prelude = Vec::new();
        for (i, found) in found.iter().enumerate() {
            if !seen.insert(found.label()) || (i >= named && !is_near(found)) {
                continue;
            }
            let Some(tree) = &trees[i] else { continue };
            let theirs = sees(&homes[i], tree);
            if theirs.is_some() && mine != theirs && (of_prelude || mine.is_some()) {
                continue;
            }
            let items: Vec<_> = crate::syntax::declaring(tree, name).collect();
            if matches!(found, Found::Bundled(..)) && !matches!(home.origin, Origin::Bundled(_)) {
                prelude.extend(items);
            } else {
                own = own.or_else(|| body_of(items.iter().copied()));
                out.extend(items);
            }
        }
        // A type of the package takes the place of the prelude's.
        if own.is_none() || own == body_of(prelude.iter().copied()) {
            out.extend(prelude);
        }
        out.into_iter().cloned().collect()
    }

    /// Whether a file of the package named after `name` declares it as a type,
    /// which is then meant before the prelude's.
    fn shadows_prelude(&mut self, name: &str) -> bool {
        self.local_decl_matches(name).into_iter().any(|path| {
            path.file_stem()
                .is_some_and(|stem| stem == file_stem(name).as_str())
                && local_found(path, name).is_some_and(|f| {
                    matches!(f, Found::Local(_))
                        && profile_of(&f, name).is_some_and(|p| !p.type_bodies.is_empty())
                })
        })
    }

    /// The declarations of `name` that the types `said` lead to in the fewest
    /// steps, each `said` with the module it is imported from, by module.
    fn nearest<'a>(
        &mut self,
        name: &str,
        said: impl Iterator<Item = (&'a String, Option<&'a str>)>,
        dir: &Path,
        home: &Home,
    ) -> Result<BTreeMap<String, Vec<Found>>> {
        let mut next: Vec<(PathBuf, String)> = Vec::new();
        for (name, module) in said {
            next.extend(self.near(name, module, dir, home)?);
        }
        let mut meant: BTreeMap<String, Vec<Found>> = BTreeMap::new();
        let mut seen = HashSet::new();
        while !next.is_empty() && meant.is_empty() {
            for (path, from) in std::mem::take(&mut next) {
                if !seen.insert((path.clone(), from.clone())) {
                    continue;
                }
                for (path, reached) in self.led(path, from)?.iter().cloned() {
                    if reached != name {
                        next.push((path, reached));
                        continue;
                    }
                    let found = Found::Local(path);
                    let module = self.import_path(home, &self.home_of(&found));
                    meant.entry(module).or_default().push(found);
                }
            }
        }
        Ok(meant)
    }

    /// The files of the package that `from` leads to, as the file at `path`
    /// declares it, each with the name it declares.
    fn led(&mut self, path: PathBuf, from: String) -> Result<Led> {
        let key = (path, from);
        if let Some(led) = self.led.get(&key) {
            return Ok(led.clone());
        }
        let (path, from) = &key;
        let mut out = Vec::new();
        if let Some(tree) = local_tree(path) {
            let at = self.home_of(&Found::Local(path.clone()));
            let dir = path.parent().unwrap_or(Path::new(""));
            for reached in crate::syntax::leads_to(&tree, from) {
                let module = crate::syntax::module_of(&tree, &reached);
                out.extend(self.near(&reached, module, dir, &at)?);
                if crate::syntax::declaring(&tree, &reached).next().is_some() {
                    out.push((path.clone(), reached));
                }
            }
        }
        let led = Led::new(out);
        self.led.insert(key, led.clone());
        Ok(led)
    }

    /// The declarations of a file with the bodies its laws ask for, if they
    /// ask for any. Without them when no body follows.
    fn with_bodies(&mut self, module: &Module, file: u32) -> Option<Module> {
        let path = crate::error::file_path(file).unwrap_or_default();
        let imports = &module.imports;
        let ctx = std::cell::RefCell::new(&mut *self);
        let near = |name: &str| {
            let Some(import) = imports.iter().find(|i| i.name.name == name) else {
                return telling(Path::new(&path), name);
            };
            let mut ctx = ctx.borrow_mut();
            let home = ctx.home_of(&Found::Local(PathBuf::from(&path)));
            let found = ctx.module_declarers(name, &import.path, &home).ok()?;
            found.iter().find_map(|f| match f {
                Found::Local(path) => telling(path, name),
                Found::Bundled(..) => None,
            })
        };
        let question = crate::laws::question(module, &near)?;
        match solved(module, question) {
            Ok(found) => Some(numbered(found, file)),
            Err(error) => {
                self.refusal.get_or_insert(error);
                Some(module.clone())
            }
        }
    }

    /// Keep a local file's import lines as written, for the format phase.
    fn note_written(&mut self, file: u32, imports: &[Import]) {
        if let Some(src) = self
            .local_sources
            .iter_mut()
            .rev()
            .find(|s| file_id_of(&s.path) == file)
        {
            src.written_imports = imports
                .iter()
                .map(|i| import_line(&i.name.name, &i.path))
                .collect();
        }
    }

    /// Hand each local file the import lines it needs.
    fn finish_imports(&mut self) {
        for src in &mut self.local_sources {
            let required = self.required.remove(&file_id_of(&src.path));
            let lines = required.iter().flatten();
            src.imports = lines.map(|(name, path)| import_line(name, path)).collect();
        }
    }

    /// Record that `file` needs `name from path`.
    fn require(&mut self, file: u32, name: &str, path: &str) {
        self.required
            .entry(file)
            .or_default()
            .insert((name.to_string(), path.to_string()));
    }

    /// Whether a candidate is already loaded.
    fn loaded(&self, found: &Found) -> bool {
        match found {
            Found::Local(p) => {
                let canonical = p.canonicalize().unwrap_or_else(|_| p.clone());
                self.seen.contains(&canonical)
            }
            Found::Bundled(pkg, file) => self
                .seen_bundled
                .contains(&format!("{}/{}", pkg.name, file.path)),
        }
    }
}

/// The module segment of a declaration the laws of a file ask for, before
/// the number of that file among those with laws.
pub const FOUND: &str = "found-";

/// The spelling of each contested name and of each name found, by the text
/// that writes it.
fn qualify_names(items: &mut [Item], ctx: &mut LoadCtx) -> HashMap<u32, HashMap<String, String>> {
    let mut maps = contested_names(items, ctx);
    ctx.homes.clear();
    for (item, file) in items.iter_mut().zip(std::mem::take(&mut ctx.files)) {
        if let Some(names) = maps.get(&file).cloned() {
            crate::ast::rename_by(item, &|name, of| {
                let theirs = of.and_then(|of| maps.get(&of));
                theirs.unwrap_or(&names).get(name).cloned()
            });
            // What is written beside a type is another text.
            let text = match item {
                Item::Function(f) => f.span.file,
                Item::TypeDef(td) => td.span.file,
            };
            maps.entry(text).or_insert(names);
        }
    }
    for (file, names) in &ctx.found {
        maps.entry(*file).or_default().extend(names.clone());
    }
    maps
}

/// By file, the internal spelling of every contested name — one that
/// more than one loaded declaration holds: its package and module ahead
/// of the name (`canon.wasi.clocks.monotonic-clock.Now`), those of the
/// declaration a reference there resolves to: the file's import for the
/// name, else its own folder's, else the prelude's.
fn contested_names(items: &[Item], ctx: &LoadCtx) -> HashMap<u32, HashMap<String, String>> {
    let (homes, files) = (&ctx.homes, &ctx.files);
    // Each name's loaded declarations, one per package and body — the
    // same body in two modules of a package is one type — with every
    // module that declares it.
    let mut declared: HashMap<String, Vec<(Vec<Home>, String)>> = HashMap::new();
    let defined: HashSet<(&Origin, &str)> = items
        .iter()
        .zip(homes)
        .filter_map(|(item, home)| match item {
            Item::TypeDef(td) => Some((&home.origin, td.name.name.as_str())),
            Item::Function(_) => None,
        })
        .collect();
    // A union's payload-less variant that names no declared type (`Empty`
    // in `Map<K, V> = Empty + Node<K, V>`) is declared by that union: a
    // program's own `Empty` is another type. A local union's variant may
    // name any package's type; a package's, its own or the prelude's.
    let names_a_type = |origin: &Origin, name: &str| {
        crate::checker::BUILTIN_TYPES.contains(&name)
            || defined.contains(&(origin, name))
            || defined.contains(&(&Origin::Bundled(PRELUDE), name))
            || (*origin == Origin::Local && defined.iter().any(|(_, n)| *n == name))
    };
    for (item, home) in items.iter().zip(homes) {
        if let Item::TypeDef(td) = item {
            if let TypeExpr::Union { variants, .. } = &td.body {
                for v in variants {
                    if let TypeExpr::Named { name, generics, .. } = v {
                        if generics.is_empty() && !names_a_type(&home.origin, name) {
                            let entry = declared.entry(name.clone()).or_default();
                            match entry
                                .iter_mut()
                                .find(|(hs, b)| hs[0].origin == home.origin && b == "Unit")
                            {
                                Some((hs, _)) if hs.contains(home) => {}
                                Some((hs, _)) => hs.push(home.clone()),
                                None => entry.push((vec![home.clone()], "Unit".to_string())),
                            }
                        }
                    }
                }
            }
            if td.name.name == NAMELESS {
                continue;
            }
            let body = crate::ast::type_def_canonical(td);
            let entry = declared.entry(td.name.name.clone()).or_default();
            match entry
                .iter_mut()
                .find(|(hs, b)| hs[0].origin == home.origin && *b == body)
            {
                Some((hs, _)) if hs.contains(home) => {}
                Some((hs, _)) => hs.push(home.clone()),
                None => entry.push((vec![home.clone()], body)),
            }
        }
    }
    let target = |ids: &[(Vec<Home>, String)], file: u32, home: &Home, name: &str| {
        let imported = ctx.file_imports.get(&file).and_then(|m| m.get(name));
        if let Some(hs) = imported {
            if let Some(i) = ids
                .iter()
                .position(|(ih, _)| ih.iter().any(|h| hs.contains(h)))
            {
                return Some(i);
            }
        }
        if let Some(i) = ids.iter().position(|(ih, _)| ih.contains(home)) {
            return Some(i);
        }
        let prelude = |binding: bool| {
            ids.iter().position(|(ih, _)| {
                ih.iter()
                    .any(|h| h.origin == Origin::Bundled(PRELUDE) && h.binding == binding)
            })
        };
        prelude(home.binding).or_else(|| prelude(!home.binding))
    };
    // One body in two modules is two types where a name in it is: each
    // time some are told apart, those that name them may be.
    let written_in = |home: &Home, name: &str| {
        let of = |item: &Item| matches!(item, Item::TypeDef(td) if td.name.name == name);
        let mut all = items.iter().zip(homes).zip(files);
        all.find(|((item, at), _)| *at == home && of(item))
            .map(|(_, &file)| file)
    };
    loop {
        let mut apart: Vec<(String, usize, Vec<Home>)> = Vec::new();
        for (name, ids) in &declared {
            for (i, (at, body)) in ids.iter().enumerate().filter(|(_, (at, _))| at.len() > 1) {
                let words = body.split(|c: char| !c.is_ascii_alphanumeric());
                let words: Vec<_> = words
                    .filter_map(|word| {
                        declared
                            .get_key_value(word)
                            .filter(|(_, ids)| ids.len() > 1)
                    })
                    .collect();
                let means = |home: &Home| {
                    let file = written_in(home, name).unwrap_or_default();
                    let means = words
                        .iter()
                        .map(|(word, ids)| target(ids, file, home, word));
                    means.collect::<Vec<_>>()
                };
                let first = means(&at[0]);
                let others: Vec<_> = at.iter().filter(|h| means(h) != first).cloned().collect();
                if !others.is_empty() {
                    apart.push((name.clone(), i, others));
                }
            }
        }
        if apart.is_empty() {
            break;
        }
        for (name, i, others) in apart {
            let ids = declared.get_mut(&name).unwrap();
            ids[i].0.retain(|home| !others.contains(home));
            let body = ids[i].1.clone();
            ids.push((others, body));
        }
    }
    // The spelling of each declaration under a contested name: the
    // local package's own keeps the plain name when it is the only one
    // there, so diagnostics about the user's types read as written.
    let mut spelled: HashMap<String, Vec<String>> = HashMap::new();
    for (name, ids) in &declared {
        let locals = ids
            .iter()
            .filter(|(hs, _)| hs[0].origin == Origin::Local)
            .count();
        let spellings: Vec<String> = ids
            .iter()
            .map(|(hs, _)| {
                let home = hs.iter().min_by_key(|h| &h.module).unwrap();
                if home.origin == Origin::Local && locals == 1 {
                    return name.clone();
                }
                let mut segs = vec![ctx.package_name(&home.origin)];
                segs.extend(home.module.iter().cloned());
                format!("{}.{name}", segs.join("."))
            })
            .collect();
        if spellings.iter().any(|s| *s != spellings[0]) {
            spelled.insert(name.clone(), spellings);
        }
    }
    if spelled.is_empty() {
        return HashMap::new();
    }
    let spelling = |name: &str, i: usize| spelled[name][i].clone();
    let mut names: Vec<&String> = spelled.keys().collect();
    names.sort();
    let mut maps: HashMap<u32, HashMap<String, String>> = HashMap::new();
    for (home, &file) in homes.iter().zip(files) {
        maps.entry(file).or_insert_with(|| {
            names
                .iter()
                .filter_map(|name| {
                    Some((
                        (*name).clone(),
                        spelling(name, target(&declared[*name], file, home, name)?),
                    ))
                })
                .collect()
        });
    }
    maps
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
