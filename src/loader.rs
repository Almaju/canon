use crate::ast::{
    extract_receiver_from_params, resolve_new_syntax, Block, Expr, ExternWasm, FunctionDef, Ident,
    Item, Module, Param, TypeExpr,
};
use crate::bindgen;
use crate::error::{CanonError, Result, Span, SOURCE};
use crate::made::NAMELESS;
use crate::packed::unpacked;
use crate::prelude;
use crate::reading::{declared, Cargo, Filed, Read, Refused, Shelf};
use crate::settled::settled;
use crate::spans::numbered;
use crate::written::{self, Declaration, Kind};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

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
    /// The file as it is written.
    pub written: &'static str,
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
    /// The text of each example, by its piece.
    pub examples: HashMap<u32, String>,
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
    /// The source as the format phase lays it out: `source`, but for what
    /// is said there in more words than it takes.
    pub shorter: String,
    /// The file's import lines, as the core has them (`Name <- path`).
    pub written_imports: Vec<String>,
    /// The import lines the file needs: one per name it takes from
    /// outside its own folder and the prelude, sorted. The format phase
    /// reports a difference from `written_imports`; `--fix` writes these.
    pub imports: Vec<String>,
}

// ---------------------------------------------------------------------------
// The files a program may name
// ---------------------------------------------------------------------------

/// Every file under `dir` that may declare a name: a folder's files, then
/// its folders from the last. The package's own leave out what is fetched,
/// generated or hidden.
fn shelved(dir: &Path, is_own: bool, out: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut entries: Vec<PathBuf> = entries.map(|e| e.path()).collect();
    entries.sort();
    let (folders, files): (Vec<_>, Vec<_>) = entries.into_iter().partition(|path| path.is_dir());
    let is_read = |path: &PathBuf| path.extension().is_some_and(|e| e == "can" || e == "md");
    out.extend(files.into_iter().filter(is_read));
    for folder in folders.into_iter().rev() {
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        let is_left = name.starts_with('.') || SKIPPED_DIR_NAMES.contains(&&name[..]);
        if !is_own || !(is_left || crate::deps::is_dependency(&name)) {
            shelved(&folder, is_own, out);
        }
    }
}

/// The names a file imports, each with the path it is imported by, as its
/// first lines write them.
pub(crate) fn imports_of(text: &str) -> Vec<(&str, &str)> {
    let lines = text.lines().map_while(|line| line.rsplit_once(" from "));
    let lines = lines.filter(|(names, _)| !names.contains('='));
    lines
        .flat_map(|(names, path)| names.split(" & ").map(move |name| (name, path)))
        .collect()
}

/// The names that a file writes, one that starts a type at least.
fn words_of(text: &str) -> HashSet<&str> {
    let words = text.split(|c: char| !c.is_ascii_alphanumeric());
    words.filter(|w| crate::ast::is_type_name(w)).collect()
}

/// The file `stem` names in the folder `dir`: `<stem>.can`, or a
/// Markdown document `<stem>.md` — referencing the PascalCase name
/// it kebab-cases to (`Notes` → `notes.md`) loads its contents as a
/// `Markdown` value, so markdown lives in `.md`, not in string
/// literals.
fn stem_matches(dir: &Path, stem: &str) -> Vec<PathBuf> {
    let files = ["can", "md"].map(|ext| dir.join(format!("{stem}.{ext}")));
    files.into_iter().filter(|path| path.is_file()).collect()
}

/// The files beside a loose program at `path` that it names, and those that
/// they do, in its folder or in one they import from.
fn named_from(path: &Path, text: &str) -> Vec<PathBuf> {
    let mut near = Vec::new();
    let mut queue = vec![(path.to_path_buf(), text.to_string())];
    let root = path.parent().unwrap_or(Path::new("")).to_path_buf();
    while let Some((path, text)) = queue.pop() {
        let dir = path.parent().unwrap_or(Path::new(""));
        let folders = imports_of(&text).into_iter();
        let folders = folders.map(|(_, path)| root.join(path.replace('.', "/")));
        let mut folders: BTreeSet<PathBuf> = folders.collect();
        folders.insert(dir.to_path_buf());
        let words = words_of(&text);
        for folder in folders {
            let mut found: Vec<PathBuf> = { words.iter() }
                .flat_map(|name| stem_matches(&folder, &kebab_case(name)))
                .collect();
            found.sort();
            for found in found {
                if found != path && !near.contains(&found) {
                    near.push(found.clone());
                    let text = fs::read_to_string(&found).unwrap_or_default();
                    queue.push((found, text));
                }
            }
        }
    }
    near.sort();
    near
}

impl Shelf {
    /// The files that the program made of `entries`, in the folder `dir`,
    /// may name, and how `canonc` calls each entry.
    fn around(dir: &Path, entries: &[(PathBuf, String)]) -> Result<(Shelf, Vec<String>)> {
        let project = find_project_root(dir);
        let src = project.as_ref().map(|root| root.join("src"));
        let src = src.filter(|src| dir.starts_with(src));
        let root = src.as_deref().unwrap_or(dir);
        let mut paths = Vec::new();
        match &src {
            Some(src) => shelved(src, true, &mut paths),
            // Programs side by side in a folder see the files they name only.
            None => {
                for (path, text) in entries {
                    paths.push(path.clone());
                    paths.extend(named_from(path, text));
                }
            }
        }
        let bindgen = project.as_ref().map(|root| root.join("bindgen"));
        let view = deps_of(dir)?.and_then(|view| view.canonicalize().ok());
        let mut files: Vec<Filed> = Vec::new();
        let mut berths = vec![String::new(); entries.len()];
        let mut seen = HashSet::new();
        let mut add = |at: &Path, origin: &str, place: String, urn| -> Result<()> {
            let path = at.canonicalize().unwrap_or_else(|_| at.to_path_buf());
            if !seen.insert(path.clone()) {
                return Ok(());
            }
            let entry = entries.iter().position(|(entry, _)| *entry == path);
            let (origin, place) = match (bundled_twin(&path), entry) {
                (Some((pkg, file)), Some(_)) => (pkg.name.to_string(), file.path.to_string()),
                (Some(_), None) => return Ok(()),
                (None, _) => (origin.to_string(), place),
            };
            let text = match entry {
                Some(entry) => entries[entry].1.clone(),
                None => fs::read_to_string(&path).map_err(|err| CanonError::CheckError {
                    message: format!("could not read `{}`: {}", path.display(), err),
                    span: Span::default(),
                })?,
            };
            let file = Filed {
                origin,
                place,
                file: file_id_of(&path),
                text: text.into(),
                path,
                urn,
            };
            if let Some(entry) = entry {
                berths[entry] = file.berth();
            }
            files.push(file);
            Ok(())
        };
        let within = |path: &Path, root: &Path| -> String {
            let place = path.strip_prefix(root).unwrap_or(path);
            place.to_string_lossy().replace('\\', "/")
        };
        for (path, _) in entries.iter().filter(|(path, _)| !paths.contains(path)) {
            add(path, "", within(path, root), None)?;
        }
        for path in &paths {
            add(path, "", within(path, root), None)?;
        }
        if let Some(bindgen) = &bindgen {
            let mut paths = Vec::new();
            shelved(bindgen, false, &mut paths);
            for path in paths {
                let place = within(&path, bindgen);
                let urn = vendored_urn(&path, bindgen)?;
                add(&path, "", format!("bindgen/{place}"), urn)?;
            }
        }
        if let Some(view) = &view {
            let mut paths = Vec::new();
            shelved(view, false, &mut paths);
            for path in paths {
                let place = within(&path, view);
                let urn = vendored_urn(&path, view)?;
                let mut parts = place.splitn(3, '/').skip(1);
                let origin = parts.next().unwrap_or_default();
                let origin = origin.split('@').next().unwrap_or_default();
                let place = parts.next().unwrap_or_default();
                add(&path, origin, place.to_string(), urn)?;
            }
        }
        let owner = local_package_name(project.as_deref().unwrap_or(dir));
        Ok((Shelf { owner, files }, berths))
    }

    /// The same files as those of the package `origin` see them.
    fn seen_from(&self, origin: &str) -> Shelf {
        let files = self.files.iter().filter(|file| !file.origin.is_empty());
        let files = files.cloned().map(|mut file| {
            if file.origin == origin {
                file.origin.clear();
            }
            file
        });
        Shelf {
            owner: origin.to_string(),
            files: files.collect(),
        }
    }

    fn at(&self, berth: &str) -> Option<&Filed> {
        self.files.iter().find(|file| file.berth() == berth)
    }

    /// Where `file` imports the module `path` from: the package, and the
    /// module in it.
    fn module(&self, file: &Filed, path: &str) -> [(String, String); 2] {
        let owner = match &file.origin[..] {
            "" => &self.owner[..],
            origin => origin,
        };
        let own = if path == owner { "" } else { path };
        let (package, module) = path.split_once('.').unwrap_or((path, ""));
        [
            (file.origin.clone(), own.to_string()),
            (package.to_string(), module.to_string()),
        ]
    }

    /// The files that `from` names, and those that they do.
    fn closure<'a>(
        &'a self,
        from: Vec<&'a Filed>,
        seen: &HashMap<u32, Result<Told>>,
    ) -> Vec<&'a Filed> {
        let mut by_name: HashMap<(&str, String, &str), &Filed> = HashMap::new();
        for file in &self.files {
            let stem = file
                .name()
                .split_once('.')
                .map_or(file.name(), |(stem, _)| stem);
            by_name
                .entry((&file.origin, file.module(), stem))
                .or_insert(file);
        }
        let mut met: HashSet<u32> = seen.keys().copied().collect();
        let mut out = Vec::new();
        let mut queue = from;
        while let Some(file) = queue.pop() {
            if !met.insert(file.file) {
                continue;
            }
            out.push(file);
            let paths: BTreeSet<&str> = imports_of(&file.text).iter().map(|i| i.1).collect();
            let mut modules = vec![(file.origin.clone(), file.module())];
            modules.extend(paths.into_iter().flat_map(|path| self.module(file, path)));
            for word in words_of(&file.text) {
                let stem = kebab_case(word);
                let found = modules.iter().filter_map(|(origin, module)| {
                    by_name.get(&(&origin[..], module.clone(), &stem[..]))
                });
                queue.extend(found.copied());
            }
        }
        out
    }
}

impl Filed {
    fn name(&self) -> &str {
        self.place
            .rsplit_once('/')
            .map_or(&self.place, |(_, name)| name)
    }

    fn module(&self) -> String {
        module_of(&self.place)
    }
}

/// The folders from the root of its package to the file at `place`, versions
/// dropped.
fn module_of(place: &str) -> String {
    let folders = place.rsplit_once('/').map_or("", |(folders, _)| folders);
    let folders = folders
        .strip_prefix("bindgen/")
        .unwrap_or(folders)
        .split('/');
    let folders = folders.map(|f| f.split('@').next().unwrap_or(f));
    folders.collect::<Vec<_>>().join(".")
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

/// The stem of the file that declares what the core calls `name`.
fn file_stem(name: &str) -> String {
    kebab_case(crate::names::written(name))
}

/// What a file declares, with the bodies its laws ask for.
struct Told {
    read: Read,
    /// The declarations with those bodies, or as written where none follows.
    found: Option<Module>,
    refusal: Option<CanonError>,
}

impl Told {
    /// Whether a program, a server or a page starts here.
    fn is_entered(&self) -> bool {
        self.read.module.items.iter().any(|item| {
            let Item::Function(f) = item else {
                return false;
            };
            match f.return_ty.simple_name() {
                Some("Response") => carried_from(f) == "Request",
                gives => matches!(gives, Some("Init" | "Run")),
            }
        })
    }

    /// What the file declares, packed as `canonc` reads it.
    fn packed(&self) -> String {
        let mut module = self.found.as_ref().unwrap_or(&self.read.module).clone();
        module.imports.clear();
        if self.found.is_some() {
            // What the laws say is checked, over what it names.
            let mut stated = settled(module.clone());
            let of_file = stated.items.len();
            crate::laws::state(&mut stated, &settled(self.read.module.clone()));
            module.items.extend(stated.items.drain(of_file..));
        }
        for item in &mut module.items {
            match item {
                // An example says no more than a passage to its values.
                Item::Function(f) if f.sides().is_some() => {
                    f.name.name = "Bool".to_string();
                    f.anonymous = true;
                }
                _ => {}
            }
        }
        crate::packed::packed(&module).unwrap_or_else(|| ";".to_string())
    }
}

/// A program being loaded.
struct Loading {
    /// The project whose `wit/` its bindings import.
    root: Option<PathBuf>,
    shelf: Shelf,
    /// How `canonc` calls the files the program is entered at.
    entries: Vec<String>,
    /// Whether they are a part of a program, that names what the program's
    /// own file declares.
    is_part: bool,
    told: HashMap<u32, Result<Told>>,
    /// What each file declares, packed, by how `canonc` calls it.
    programs: HashMap<String, String>,
    /// The items that the passes read of each file, by the same name.
    settled: HashMap<String, Vec<Item>>,
    /// The spellings of the names found for each file whose laws ask for
    /// bodies. No program can write one, so they never meet another
    /// declaration.
    found: HashMap<u32, HashMap<String, String>>,
    /// Every declaration loaded, as `LoadResult::pieces` has them.
    pieces: HashMap<u32, Arc<Item>>,
    /// What the compiler makes, each with the file of the type it is of.
    made: Vec<(u32, Vec<Item>)>,
}

impl Loading {
    /// Reads `from` and the files they lead to.
    fn read(&mut self, from: &[String]) {
        let from = from.iter().filter_map(|berth| self.shelf.at(berth));
        let wanted = self.shelf.closure(from.collect(), &self.told);
        let mut packages: BTreeMap<&str, Vec<&Filed>> = BTreeMap::new();
        for file in wanted {
            packages.entry(&file.origin).or_default().push(file);
        }
        let mut read = Vec::new();
        for (origin, files) in packages {
            let theirs = !origin.is_empty() && origin != PRELUDE;
            let shelf = theirs.then(|| self.shelf.seen_from(origin));
            let shelf = shelf.as_ref().unwrap_or(&self.shelf);
            let files: Vec<&Filed> = match theirs {
                true => {
                    let is_it = |file: &&Filed| files.iter().any(|of| of.file == file.file);
                    shelf.files.iter().filter(is_it).collect()
                }
                false => files,
            };
            read.extend(shelf.read(&files, theirs));
        }
        let modules: HashMap<u32, Module> = { read.iter() }
            .filter_map(|(file, read)| Some((*file, read.as_ref().ok()?.module.clone())))
            .collect();
        for (file, read) in read {
            let told = read.map(|read| self.with_bodies(read, file, &modules));
            let filed = self.shelf.files.iter().find(|filed| filed.file == file);
            let berth = filed.map(Filed::berth).unwrap_or_default();
            if let Ok(told) = &told {
                self.programs.insert(berth, told.packed());
            }
            self.told.insert(file, told);
        }
    }

    /// What `read` declares with the bodies its laws ask for, if they ask for
    /// any, `modules` being read with it.
    fn with_bodies(&self, read: Read, file: u32, modules: &HashMap<u32, Module>) -> Told {
        let filed = self.shelf.files.iter().find(|filed| filed.file == file);
        let telling = |name: &str| {
            let filed = filed?;
            let import = read.module.imports.iter().find(|i| i.name.name == name);
            let places = match import {
                Some(import) => self.shelf.module(filed, &import.path).to_vec(),
                None => vec![(filed.origin.clone(), filed.module())],
            };
            let stem = format!("{}.can", file_stem(name));
            let near = places.iter().find_map(|(origin, module)| {
                self.shelf.files.iter().find(|near| {
                    near.origin == *origin && near.module() == *module && near.name() == stem
                })
            });
            let near = near.and_then(|near| match self.told.get(&near.file) {
                Some(told) => told.as_ref().ok().map(|told| &told.read.module),
                None => modules.get(&near.file),
            });
            let near = near.map(|near| Rc::new(settled(near.clone())));
            crate::laws::by_type(near)
                .remove(name)
                .or_else(|| prelude::telling(name))
        };
        let (mut found, mut refusal) = (None, None);
        if let Some(question) = crate::laws::question(&read.module, &telling) {
            found = Some(match solved(&read.module, question) {
                Ok(found) => crate::reading::found(found, file),
                Err(error) => {
                    refusal = Some(error);
                    read.module.clone()
                }
            });
        }
        Told {
            read,
            found,
            refusal,
        }
    }

    /// What the program loads with the files `boarders` and what declares the
    /// types `families`, every file of it read.
    fn cargo(&mut self, boarders: &[String], families: &[&str]) -> Result<Cargo> {
        let mut entries: Vec<String> = self.entries.iter().chain(boarders).cloned().collect();
        loop {
            let cargo = self.shelf.cargo(&entries, families, &self.programs);
            let is_unread = |file: &&Filed| !self.told.contains_key(&file.file);
            let cargo = match cargo {
                Ok(cargo) => cargo,
                Err(refused) => {
                    // What declares the word and is not read yet may settle it,
                    // and so may what is beside it.
                    let files = self.shelf.files.iter();
                    let files = files.filter(|file| declared(&file.text).any(|is| is == refused.1));
                    let (mut unread, read): (Vec<_>, Vec<_>) = files.partition(is_unread);
                    if unread.is_empty() {
                        let is_beside = |file: &&Filed| {
                            let beside = |of: &&Filed| {
                                of.origin == file.origin && of.module() == file.module()
                            };
                            read.iter().any(beside)
                        };
                        let files = self.shelf.files.iter().filter(is_unread);
                        unread = files.filter(is_beside).collect();
                    }
                    let unread: Vec<String> = unread.into_iter().map(Filed::berth).collect();
                    let mut others = read.into_iter().map(Filed::berth);
                    let other = others.find(|berth| self.is_part && !entries.contains(berth));
                    if unread.is_empty() && other.is_none() {
                        return Err(self.refused(refused));
                    }
                    self.read(&unread);
                    entries.extend(other);
                    continue;
                }
            };
            let unread = cargo.loaded.iter().filter_map(|berth| self.shelf.at(berth));
            let unread: Vec<String> = unread.filter(is_unread).map(Filed::berth).collect();
            if unread.is_empty() {
                let mut loaded = cargo.loaded.iter();
                return match loaded.find_map(|berth| self.fault(berth)) {
                    Some(error) => Err(error),
                    None => Ok(cargo),
                };
            }
            self.read(&unread);
        }
    }

    /// Why the file that `canonc` calls `berth` does not read.
    fn fault(&self, berth: &str) -> Option<CanonError> {
        let file = self.shelf.at(berth)?;
        self.told.get(&file.file)?.as_ref().err().cloned()
    }

    /// Where the words that a load refuses are first written.
    fn refused(&self, refused: Refused) -> CanonError {
        let Refused(message, words) = refused;
        let entries = self.entries.iter().filter_map(|berth| self.shelf.at(berth));
        let others = self.shelf.files.iter();
        let others = others.filter(|file| self.told.contains_key(&file.file));
        let mut files = entries.chain(others);
        let span =
            files.find_map(|file| Some(written_at(&file.text, &words)?.with_file(file.file)));
        let span = span.unwrap_or_default();
        CanonError::CheckError {
            message,
            span: span.with_file(span.file | SOURCE),
        }
    }

    /// The items that the passes read of the file that `canonc` calls `berth`.
    fn items(&mut self, berth: &str) -> Result<(u32, Vec<Item>)> {
        let Some(filed) = self.shelf.at(berth).cloned() else {
            let place = berth.split_once(':').map_or(berth, |(_, place)| place);
            let file = bundled_package(PRELUDE).and_then(|package| bundled_file(package, place));
            let Some(file) = file else {
                return Ok((0, Vec::new()));
            };
            let (items, written) = parsed_bundled_items(file)?;
            self.pieces.extend(written);
            return Ok((bundled_file_id(file), items));
        };
        let file = filed.file;
        if let Some(items) = self.settled.get(berth) {
            return Ok((file, items.clone()));
        }
        let Some(Ok(told)) = self.told.get(&file) else {
            return Ok((file, Vec::new()));
        };
        let written = &told.read.module;
        let module = told.found.as_ref().unwrap_or(written).clone();
        self.pieces.extend(pieces(&module));
        let mut module = settled(module);
        if told.found.is_some() {
            let written = settled(written.clone());
            let names = crate::laws::names_found(&written, &module);
            crate::laws::state(&mut module, &written);
            note_functions(&mut module, Some(&written));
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
        } else {
            note_functions(&mut module, None);
        }
        apply_bindings(&mut module.items, filed.urn.as_deref());
        resolve_new_syntax(&mut module);
        let items = module.items;
        self.settled.insert(berth.to_string(), items.clone());
        Ok((file, items))
    }

    /// The items of the files `loaded`, those of the entries last, after what
    /// the compiler makes, each with the file it is of.
    fn assembled(&mut self, loaded: &[String]) -> Result<(Vec<Item>, Vec<u32>, usize)> {
        let (mut items, mut files) = (Vec::new(), Vec::new());
        let mut extend = |(file, some): (u32, Vec<Item>)| {
            files.extend(std::iter::repeat_n(file, some.len()));
            items.extend(some);
            items.len()
        };
        let entries = self.entries.clone();
        for berth in loaded.iter().filter(|berth| !entries.contains(berth)) {
            extend(self.items(berth)?);
        }
        let mut start = 0;
        for made in std::iter::once((0, Vec::new())).chain(self.made.iter().cloned()) {
            start = extend(made);
        }
        for berth in &entries {
            extend(self.items(berth)?);
        }
        Ok((items, files, start))
    }

    /// Takes `items`, made by the compiler, as if declared beside the type of
    /// the file `file`, for it to be packed with.
    fn make(&mut self, file: u32, label: &str, items: Vec<Item>, is_in_json: bool) {
        let path = crate::error::file_path(file).unwrap_or_default();
        let text = crate::error::file_id(&format!("{path} (derived {label})"));
        let module = Module {
            imports: vec![],
            items,
            span: crate::packed::NOWHERE,
            wit: None,
        };
        let packed = crate::packed::packed(&module).unwrap_or_default();
        let module = numbered(module, text);
        self.pieces.extend(pieces(&module));
        let mut module = settled(module);
        resolve_new_syntax(&mut module);
        self.made.push((file, module.items));
        let filed = self.shelf.files.iter().find(|filed| filed.file == file);
        let Some(program) = filed.and_then(|filed| self.programs.get_mut(&filed.berth())) else {
            return;
        };
        program.pop();
        *program += &packed;
        if is_in_json {
            program.insert_str(program.len() - 1, IN_JSON);
        }
    }
}

/// What reading or writing a type in JSON takes of the library, packed.
const IN_JSON: &str = "t6:InJson;f1:7:Encoded;1:7:Reverse;;";

/// Where `words` are first written in `text`, whole.
fn written_at(text: &str, words: &str) -> Option<Span> {
    let words = words.trim();
    let is_word = |c: char| c.is_ascii_alphanumeric();
    let mut ats = text.match_indices(words).filter(|(at, _)| {
        !text[..*at].ends_with(is_word) && !text[at + words.len()..].starts_with(is_word)
    });
    let (at, _) = ats.next().filter(|_| !words.is_empty())?;
    let line = text[..at].matches('\n').count() as u32 + 1;
    let column = text[..at].chars().rev().take_while(|c| *c != '\n').count() as u32 + 1;
    Some(Span::new(at, at + words.len(), line, column))
}

impl Loading {
    fn new(shelf: Shelf, entries: Vec<String>, root: Option<PathBuf>) -> Self {
        Loading {
            root,
            shelf,
            entries,
            is_part: false,
            told: HashMap::new(),
            programs: HashMap::new(),
            settled: HashMap::new(),
            found: HashMap::new(),
            pieces: HashMap::new(),
            made: Vec::new(),
        }
    }

    /// The program, with what declares the types `families`, its errors where
    /// the source has them.
    fn load(mut self, families: &[&'static str], library: bool) -> Result<LoadResult> {
        self.read(&self.entries.clone());
        self.is_part &= !self.told.values().flatten().any(|told| told.is_entered());
        match { self.entries.iter() }.find_map(|berth| self.fault(berth)) {
            Some(error) => Err(placed(error)),
            None => loaded(self, families.to_vec(), library).map_err(placed),
        }
    }
}

/// The whole program: what it loads, what its types' shapes give, and the
/// name that each file's contested ones have inside.
fn loaded(
    mut loading: Loading,
    mut families: Vec<&'static str>,
    library: bool,
) -> Result<LoadResult> {
    let mut boarders: Vec<String> = Vec::new();
    let mut cargo = loading.cargo(&boarders, &families)?;
    let (mut items, mut files, mut start) = loading.assembled(&cargo.loaded)?;
    let mut again = |loading: &mut Loading, more: &[&str], families: &[&str]| -> Result<_> {
        boarders.extend(more.iter().map(|place| format!("{PRELUDE}:{place}.can")));
        let cargo = loading.cargo(&boarders, families)?;
        let (items, files, start) = loading.assembled(&cargo.loaded)?;
        Ok((cargo, items, files, start))
    };
    if let Some((model, update)) = crate::ast::web_message_reader(&items) {
        let is_model = |item: &Item| matches!(item, Item::TypeDef(td) if td.name.name == model);
        if let Some(index) = items.iter().position(is_model) {
            loading.make(files[index], "update", vec![update], false);
        }
        // The update reads a product message through `Field`, which
        // has to be known as `Json` before the readers are derived.
        (cargo, items, files, start) =
            again(&mut loading, &["int", "json", "reverse"], &["Encoded"])?;
        families.push("Encoded");
    }
    let derived = derive_from_shapes(&mut loading, &items, &files, &cargo)?;
    let mut more = derived.files;
    families.extend(derived.families);
    let has_json = more.contains(&"json") || items.iter().any(is_json_entries);
    let is_made = items.iter().any(counts_in_json);
    if has_json && is_made {
        more.push("json-units");
    }
    if !loading.made.is_empty() || !more.is_empty() {
        (cargo, items, files, start) = again(&mut loading, &more, &families)?;
    }
    if !items.iter().any(is_json_entries) {
        // The readers of measures are left out of a program that has no JSON.
        let is_kept: Vec<bool> = items.iter().map(|item| !counts_in_json(item)).collect();
        start = is_kept[..start].iter().filter(|is| **is).count();
        let (mut of_items, mut of_files) = (is_kept.iter(), is_kept.iter());
        items.retain(|_| *of_items.next().unwrap());
        files.retain(|_| *of_files.next().unwrap());
    }
    let spellings = qualify_names(&mut items, files, &loading, &cargo);
    carry_once(&mut items, &mut start);
    let root = loading.root.as_deref();
    let mut module = Module {
        imports: Vec::new(),
        items,
        span: Span::default(),
        wit: project_wit(root)?,
    };
    let symbols = crate::checker::symbol_table(&module);
    crate::checker::settle_fields(&mut module, &symbols);
    let (expand_errors, minted) = crate::monomorph::expand(&mut module);
    start += minted;
    let laws = take_laws(&mut module, &mut start);
    let (local_sources, refusal, examples) = loading.sources(&cargo);
    Ok(LoadResult {
        module,
        entry_items_start: start,
        local_sources,
        pieces: loading.pieces,
        examples,
        spellings,
        expand_errors,
        laws,
        refusal,
        library,
        harness: Vec::new(),
    })
}

fn is_json_entries(item: &Item) -> bool {
    matches!(item, Item::TypeDef(td) if td.name.name == "JsonEntries")
}

impl Loading {
    /// The files that the package wrote, the entries first, the first refusal
    /// of their laws, and the text of each of their examples, by its piece.
    fn sources(
        &mut self,
        cargo: &Cargo,
    ) -> (Vec<LoadedSource>, Option<CanonError>, HashMap<u32, String>) {
        let others = cargo.loaded.iter();
        let others = others.filter(|berth| !self.entries.contains(berth));
        let (mut sources, mut refusal, mut examples) = (Vec::new(), None, HashMap::new());
        for berth in self.entries.iter().chain(others) {
            let Some(file) = self.shelf.at(berth) else {
                continue;
            };
            let Some(Ok(told)) = self.told.get(&file.file) else {
                continue;
            };
            refusal = refusal.or_else(|| told.refusal.clone());
            examples.extend(told.read.examples.clone());
            let needs = cargo.needs.get(berth).into_iter().flatten();
            let written = imports_of(&file.text).into_iter();
            sources.push(LoadedSource {
                path: file.path.clone(),
                source: file.text.to_string(),
                shorter: match &told.read.shorter[..] {
                    "" => file.text.to_string(),
                    shorter => shorter.to_string(),
                },
                written_imports: written
                    .map(|(name, path)| format!("{name} from {path}"))
                    .collect(),
                imports: needs
                    .map(|(name, path)| format!("{name} from {path}"))
                    .collect(),
            });
        }
        (sources, refusal, examples)
    }
}

/// What the types that a program reads from or writes to JSON take of the
/// prelude: its files, and the names whose every passage it is.
struct Derived {
    files: Vec<&'static str>,
    families: Vec<&'static str>,
}

/// The JSON readers and writers `crate::derive` writes for the types
/// the program reads from or writes to JSON, and the `T => String` of
/// each error type it returns without one, each loaded with its type's
/// file as if declared beside it, together with the prelude
/// module they go through. All of it goes ahead of the entry file's own items, like
/// any declaration the program did not write.
fn derive_from_shapes(
    loading: &mut Loading,
    items: &[Item],
    files: &[u32],
    cargo: &Cargo,
) -> Result<Derived> {
    let written = |i: usize| !is_library(files[i]);
    // Two packages' types of one name (`mcp`'s `Fault` and `acp`'s) are
    // two shapes: told apart by their spellings, which the sources leave
    // out, a type's file resolving the names written beside it. The
    // prelude's names are the ones `derive` goes by: another's type of
    // one of them is told apart too.
    let mut spelled = items.to_vec();
    let mut spellings: BTreeSet<String> = BTreeSet::new();
    let of_prelude: HashSet<&str> = (items.iter().zip(files))
        .filter_map(|(item, file)| match item {
            Item::TypeDef(td) if is_library(*file) => Some(td.name.name.as_str()),
            _ => None,
        })
        .collect();
    let prelude = format!("{PRELUDE}.");
    let mut maps = loading.contested(cargo);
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
    for (item, file) in spelled.iter_mut().zip(files) {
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
    let mut codecs = plain(crate::derive::json_codecs(&spelled, written));
    let shown = plain(crate::derive::shown(&spelled, written));
    let equalities = plain(crate::derive::equalities(&spelled, written));
    let mut out = Derived {
        files: Vec::new(),
        families: Vec::new(),
    };
    if !equalities.is_empty() {
        out.families.push("Eq");
    }
    if !shown.is_empty() {
        out.families.push("String");
    }
    if !codecs.is_empty() {
        out.files.extend(["int", "json", "reverse"]);
        out.families.push("Encoded");
    }
    for item in codecs.iter_mut().flat_map(|d| &mut d.items) {
        crate::ast::each_name(item, &mut |name, _| {
            if name == "Required" && !out.files.contains(&"required") {
                out.files.push("required");
            }
        });
    }
    for (label, all) in [("eq ", equalities), ("shown ", shown), ("", codecs)] {
        for (k, one) in all.into_iter().enumerate() {
            let file = files[one.type_index];
            loading.make(file, &format!("{label}{k}"), one.items, label.is_empty());
        }
    }
    Ok(out)
}

type Spellings = HashMap<u32, HashMap<String, String>>;

impl Loading {
    /// By file, the spelling of each name that several declare.
    fn contested(&self, cargo: &Cargo) -> Spellings {
        let each = cargo.spellings.iter().filter_map(|(berth, names)| {
            let file = match self.shelf.at(berth) {
                Some(file) => file.file,
                None => {
                    let package = bundled_package(PRELUDE)?;
                    let file = bundled_file(package, berth.split_once(':')?.1)?;
                    bundled_file_id(file)
                }
            };
            Some((file, names.clone()))
        });
        each.collect()
    }
}

/// The spelling of each contested name and of each name found, by the text
/// that writes it.
fn qualify_names(
    items: &mut [Item],
    files: Vec<u32>,
    loading: &Loading,
    cargo: &Cargo,
) -> Spellings {
    let mut maps = loading.contested(cargo);
    for (item, file) in items.iter_mut().zip(files) {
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
    for (file, names) in &loading.found {
        maps.entry(*file).or_default().extend(names.clone());
    }
    maps
}

/// `error` in the words of the source, where it is written.
pub fn placed(error: CanonError) -> CanonError {
    let at = *error.span();
    let error = match at.file & SOURCE {
        0 => { error.reworded(crate::shown::shown) }.moved(crate::reading::located(at)),
        _ => error.moved(at.with_file(at.file & !SOURCE)),
    };
    error.reworded(crate::shown::aloud)
}

impl LoadResult {
    /// The sources whose form is their author's: not those of `.md` assets,
    /// which the compiler writes, nor of dependencies, published as they
    /// stand; bundled packages are never in `local_sources`.
    pub fn own_sources(&self) -> Vec<&LoadedSource> {
        let own = self.local_sources.iter().filter(|src| {
            src.path.extension().and_then(|e| e.to_str()) != Some("md") && !is_packaged(&src.path)
        });
        own.collect()
    }

    /// The example at `span`, as the source writes it.
    pub fn written(&self, span: &Span) -> Option<&str> {
        let piece = crate::reading::origin(span);
        self.examples.get(&piece).map(String::as_str)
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

/// Loads a single-file program held in memory rather than on disk —
/// the docs playground, where the source is a text area and there is no
/// filesystem to resolve against (`src/playground.rs`): it names what it
/// declares and the prelude. Nothing reads `path` — it is the name
/// diagnostics are reported against.
pub fn load_text(path: &Path, source: &str) -> Result<LoadResult> {
    let file = Filed {
        origin: String::new(),
        place: path.display().to_string(),
        file: file_id_of(path),
        text: source.into(),
        path: path.to_path_buf(),
        urn: None,
    };
    let entries = vec![file.berth()];
    let shelf = Shelf {
        owner: String::new(),
        files: vec![file],
    };
    Loading::new(shelf, entries, None).load(&[], false)
}

/// Loads the file at `path` as an editor holds it: `source`, saved or
/// not, a program or any other file of its package.
pub fn load_open(path: &Path, source: &str) -> Result<LoadResult> {
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    let entries = vec![(path.to_path_buf(), source.to_string())];
    let (shelf, entries) = Shelf::around(dir, &entries)?;
    let mut loading = Loading::new(shelf, entries, find_project_root(dir));
    loading.is_part = true;
    loading.load(&[], true)
}

/// What the file at `path`, open as `source`, may name, each declaration
/// with its file: its own, those of its folder, of the modules it imports
/// from, and the prelude's. A declaration that does not read yet is left
/// out, and so is what does not resolve: a file being written loses
/// nothing else to it.
pub fn in_sight(path: &Path, source: &str) -> Vec<(PathBuf, Declaration)> {
    static PRELUDES: LazyLock<Vec<Vec<Declaration>>> = LazyLock::new(|| {
        let files = bundled_package(PRELUDE).map_or(&[][..], |p| p.files);
        let texts: Vec<_> = files.iter().map(|f| (f.written, 0)).collect();
        let read = written::declarations(&texts).into_iter();
        read.map(|(all, _)| all).collect()
    });
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    let prelude = || {
        let files = bundled_package(PRELUDE).into_iter().flat_map(|p| p.files);
        files.zip(&*PRELUDES)
    };
    let imports = imports_of(source);
    let entries = [(path.to_path_buf(), source.to_string())];
    let shelf = Shelf::around(dir, &entries).ok();
    // The files of its folder, whole, then those it imports from.
    let mut near: Vec<(&Path, &str, Option<Vec<&str>>)> = vec![(path, source, None)];
    let mut out: Vec<(PathBuf, Declaration)> = Vec::new();
    let is_of = |item: &Declaration, names: &[&str]| {
        let is_it = |name: &str| names.contains(&name);
        item.defines().is_some_and(is_it) || is_it(&item.answer)
    };
    if let Some((shelf, own)) =
        { shelf.as_ref() }.and_then(|(shelf, berths)| Some((shelf, shelf.at(&berths[0])?)))
    {
        near.extend(shelf.files.iter().filter_map(|filed| {
            let is_beside = filed.origin == own.origin && filed.module() == own.module();
            let is_near = is_beside && filed.path != path && !filed.name().ends_with("_test.can");
            is_near.then_some((filed.path.as_path(), &*filed.text, None))
        }));
        let paths: BTreeSet<&str> = imports.iter().map(|(_, path)| *path).collect();
        for from in paths {
            let names = imports.iter().filter(|(_, path)| *path == from);
            let names: Vec<&str> = names.map(|(name, _)| *name).collect();
            let places = shelf.module(own, from);
            let is_it = |origin: &str, module: String| {
                let mut places = places.iter();
                places.any(|place| place.0 == origin && place.1 == module)
            };
            let of_shelf = { shelf.files.iter() }
                .filter(|filed| is_it(&filed.origin, filed.module()))
                .map(|filed| (filed.path.as_path(), &*filed.text, Some(names.clone())));
            near.extend(of_shelf);
            let of_prelude = prelude().filter(|(file, _)| is_it(PRELUDE, module_of(file.path)));
            for (file, items) in of_prelude {
                let items = items.iter().filter(|item| is_of(item, &names));
                out.extend(items.map(|item| (PathBuf::from(file.abs_path), item.clone())));
            }
        }
    }
    let texts: Vec<(&str, u32)> = near.iter().map(|(_, text, _)| (*text, 0)).collect();
    let near = near.iter().zip(written::declarations(&texts));
    out.extend(near.flat_map(|((path, _, names), (items, _))| {
        let items = items.into_iter();
        let items = items.filter(|item| names.as_ref().is_none_or(|names| is_of(item, names)));
        items.map(|item| (path.to_path_buf(), item))
    }));
    // A type of the package takes the place of the prelude's.
    let own = out.iter().filter_map(|(_, item)| item.defines());
    let own: HashSet<String> = own.map(str::to_string).collect();
    for (file, items) in prelude().filter(|(file, _)| Path::new(file.abs_path) != path) {
        // Of the host, a program names the capabilities.
        let of_host = urn_base_for_bundled_path(file.path).is_some();
        let items = items.iter().filter(|item| match item.kind {
            Kind::Type => {
                let name = item.defines().unwrap_or_default();
                let named = || names_interface(&crate::names::name(name), bundled_file_id(file));
                !own.contains(name) && (!of_host || named())
            }
            Kind::Passage => !of_host && !own.contains(&item.answer),
            Kind::Example => false,
        });
        out.extend(items.map(|item| (PathBuf::from(file.abs_path), item.clone())));
    }
    out
}

/// Whether the type `name` of `file` is named as the interface that the
/// binding file is of.
pub fn names_interface(name: &str, file: u32) -> bool {
    let path = crate::error::file_path(file).unwrap_or_default();
    let path = path.replace('\\', "/");
    let module = path.strip_suffix("/main.can").unwrap_or_default();
    let folder = module.rsplit('/').next().unwrap_or_default();
    path.contains('@') && folder.replace('-', "") == name.to_lowercase()
}

/// What each of the files at `paths`, side by side in the folder `dir`,
/// declares, however the program they are of goes.
pub fn items_of(dir: &Path, paths: &[PathBuf]) -> Result<Vec<Vec<Item>>> {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let paths: Vec<PathBuf> = paths.iter().map(|path| real(path)).collect();
    let entries = with_sources(&paths)?;
    let (shelf, berths) = Shelf::around(&real(dir), &entries)?;
    let filed: Vec<&Filed> = berths.iter().filter_map(|berth| shelf.at(berth)).collect();
    let read = shelf.read(&filed, false).into_iter().map(|(_, read)| {
        let mut module = read.map_err(placed)?.module;
        crate::ast::resolve_new_syntax(&mut module);
        Ok(module.items)
    });
    read.collect()
}

/// The files at `paths`, each with its text.
fn with_sources(paths: &[PathBuf]) -> Result<Vec<(PathBuf, String)>> {
    let read = |path: &PathBuf| {
        let source = fs::read_to_string(path).map_err(|err| CanonError::CheckError {
            message: format!("could not read `{}`: {}", path.display(), err),
            span: Span::default(),
        })?;
        Ok((path.clone(), source))
    };
    paths.iter().map(read).collect()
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
    let (shelf, entries) = Shelf::around(dir, &with_sources(&entries)?)?;
    let families: &[&str] = if is_tested { &["String"] } else { &[] };
    Loading::new(shelf, entries, find_project_root(dir)).load(families, library)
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

/// Whether `item` reads or writes in JSON a type that declares a unit: the
/// compiler makes it where the type stands.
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

/// Whether the file at `path` is one of a package fetched or generated.
pub fn is_packaged(path: &Path) -> bool {
    path.iter().any(|s| s.to_string_lossy().contains('@'))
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

/// The files of the prelude that declare each name, loaded or not.
static OF_PRELUDE: LazyLock<BTreeMap<String, Vec<&BundledFile>>> = LazyLock::new(|| {
    let mut names: BTreeMap<String, Vec<&BundledFile>> = BTreeMap::new();
    for file in bundled_package(PRELUDE).map_or(&[][..], |package| package.files) {
        for item in settled(unpacked(prelude::told(file).tree())).items {
            let name = match item {
                Item::TypeDef(td) => td.name.name,
                Item::Function(f) => f.name.name,
            };
            let files = names.entry(name).or_default();
            if !files.iter().any(|of| of.path == file.path) {
                files.push(file);
            }
        }
    }
    names
});

/// Every name the prelude declares — the vocabulary a misspelt reference is
/// measured against.
pub fn prelude_names() -> impl Iterator<Item = &'static str> {
    OF_PRELUDE.keys().map(String::as_str)
}

/// Whether the prelude declares `name` where every file sees it.
pub(crate) fn is_prelude_name(name: &str) -> bool {
    let mut files = OF_PRELUDE.get(name).into_iter().flatten();
    files.any(|file| !file.path.contains('/'))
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
/// file before its bodies were found, declares.
fn note_functions(module: &mut Module, written: Option<&Module>) {
    let declared = functions(written.unwrap_or(module));
    for item in &mut module.items {
        if let Item::TypeDef(td) = item {
            td.function |= declared.contains(&td.name.name);
        }
    }
}

/// Whether the file at `path` is one of the prelude's own, which every
/// program loads from the compiler.
pub fn is_bundled(path: &Path) -> bool {
    bundled_twin(path).is_some()
}

/// `module` with the bodies that `canonc` finds for its `question`.
fn solved(module: &Module, question: String) -> Result<Module> {
    match crate::codegen::canonc::kept("solved", question) {
        Some(answer) => crate::laws::answered(module, &answer),
        None => Err(CanonError::CheckError {
            message: "the solver stopped on these laws".to_string(),
            span: module.span,
        }),
    }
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

/// The WIT interface that the file at `path`, vendored or generated under
/// `root`, binds, its path spelling it: `<iface>/main.can` in a versioned
/// package directory. A malformed layout is an error here, with nothing left
/// for file contents to get wrong.
fn vendored_urn(path: &Path, root: &Path) -> Result<Option<String>> {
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
    Ok(match &components[2..] {
        ["bindgen", binding @ ..] => urn_base_for_bundled_path(&binding.join("/")),
        _ => interface_of(&components).map(|iface| format!("{ns}:{name}/{iface}@{version}")),
    })
}

/// Derive the binding-base URN a *bundled* file's package-relative path
/// spells, when it has the versioned shape
/// `<ns>/<name>@<version>/<iface>/main.can`. Lenient counterpart of
/// [`vendored_urn`]: the bundled tree ships with the compiler,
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

/// The WIT interface a versioned package path's file binds: each
/// interface is a module, `<ns>/<name>@<version>/<iface>/main.can`.
fn interface_of<'a>(components: &[&'a str]) -> Option<&'a str> {
    match components {
        [_, _, iface, "main.can"] if valid_pkg_seg(iface) => Some(iface),
        _ => None,
    }
}

/// The items the passes read of a file, and those it writes, by their piece.
type Parsed = (Vec<Item>, HashMap<u32, Arc<Item>>);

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
    let told = prelude::told(current);
    let key = (current.path, current.written.as_ptr() as usize);
    if let Some(parsed) = cache.lock().unwrap().get(&key) {
        return Ok(parsed.clone());
    }

    let file = bundled_file_id(current);
    let written = numbered(unpacked(told.tree()), file);
    let kept = pieces(&written);
    let mut module = settled(written);
    // A bundled file at a versioned package path
    // (`wasi/random@0.3.0/random.can`) seeds its path-derived URN,
    // exactly like a vendored file under `deps/`.
    let seed_urn = urn_base_for_bundled_path(current.path);
    apply_bindings(&mut module.items, seed_urn.as_deref());
    let laws = { told.found.as_ref() }.map(|_| settled(unpacked(&told.laws)));
    note_functions(&mut module, laws.as_ref());
    resolve_new_syntax(&mut module);

    let parsed = (module.items, kept);
    cache.lock().unwrap().insert(key, parsed.clone());
    Ok(parsed)
}

/// The id spans lexed from a bundled file carry.
pub(crate) fn bundled_file_id(file: &BundledFile) -> u32 {
    crate::error::file_id(&format!("canon/{}", file.path))
}

/// The module segment of a declaration the laws of a file ask for, before
/// the number of that file among those with laws.
pub const FOUND: &str = "found-";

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
