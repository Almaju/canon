//! What the commands ask of the machine. `canonc`
//! conducts them (`canonc/src/command/`): it reads the command line, says what
//! to compile and what to print; here is what it asks of the machine.

use crate::toolchain;
use canon::codegen::Built;
use canon::error::CanonError;
use canon::loader::{self, BundledPackage, LoadResult};
use canon::reading::{sheets, unbound};
use canon::webhost::WebAssets;
use canon::{checker, codegen, score};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::{env, fs, process};

/// Runs the command that `args` write, and ends with its code.
pub fn conducted(args: &[String]) {
    let mut machine = Machine::default();
    let mut args = args.to_vec();
    if args.first().is_some_and(|verb| verb == "publish") {
        machine.reference = reference(&args);
        args.remove(1);
    }
    let line = sheets(args.iter().map(String::as_str));
    let code = conducted_piece("command", line, &mut machine);
    if code != 0 {
        process::exit(code);
    }
}

/// The code that the piece `name` ends with, handed a command line.
fn conducted_piece(name: &str, line: String, machine: &mut Machine) -> i32 {
    let code = score::conducted(name, vec![line], &mut |call, words| {
        machine.asked(call, words)
    });
    code.parse().unwrap_or_else(|_| {
        eprintln!("error: `canonc` stopped on this command");
        1
    })
}

/// What was compiled, by its entry: the letters of its worlds and its bytes.
#[derive(Default)]
struct Machine {
    built: BTreeMap<String, (String, Vec<u8>)>,
    /// Where `canon publish` pushes.
    reference: String,
}

impl Machine {
    /// Does what `call` names and says how it went: `""` once it failed.
    fn asked(&mut self, call: &str, words: &[&str]) -> String {
        let done = |is_done: bool| if is_done { "+" } else { "" }.to_string();
        match (call, words) {
            ("say", [text]) => println!("{text}"),
            ("warn", [text]) => eprintln!("{text}"),
            ("look", [path]) => return look(path),
            ("worlds", [path]) => return worlds(path),
            ("files", [folder, ending]) => {
                let files = files(Path::new(folder), ending);
                return sheets(["+"].into_iter().chain(files.iter().map(String::as_str)));
            }
            ("read", paths) => {
                let read = paths.iter().map(|path| fs::read(path).unwrap_or_default());
                let texts: Vec<_> = read
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                    .collect();
                return sheets(texts.iter().map(String::as_str));
            }
            ("clear", [path]) => clear(Path::new(path)),
            ("put", [folder, files]) => return put(Path::new(folder), &unbound(files)),
            ("root", [path]) => {
                let root = canon::install::find_project_root(Path::new(path));
                return root.map_or(path.to_string(), |root| root.display().to_string());
            }
            ("imports", [root]) => {
                let imports = canon::install::imports(Path::new(root));
                let fault = imports.as_ref().err().cloned().unwrap_or_default();
                let imports = imports.unwrap_or_default().into_iter();
                let imports = imports.map(|(package, source)| {
                    let folder = package.join("bindgen");
                    sheets([&*folder.to_string_lossy(), &source.to_string_lossy()])
                });
                let imports: Vec<String> = imports.collect();
                return sheets([&fault[..]]) + &sheets(imports.iter().map(String::as_str));
            }
            ("staples", []) => return loader::staples(),
            ("wit", [path]) => {
                let texts = canon::wit::read(Path::new(path));
                let fault = texts.as_ref().err().cloned().unwrap_or_default();
                let texts = texts.unwrap_or_default();
                return sheets([&fault[..], &sheets(texts.iter().map(String::as_str))]);
            }
            ("prelude", []) => {
                let files = canon::prelude::files().iter();
                let files = files.filter(|file| !file.path.contains('@'));
                return sheets(files.flat_map(|file| ["library", file.path, file.written]));
            }
            ("stock", []) => {
                let names = shipped().map(|package| package.name);
                let head = [env!("CARGO_PKG_VERSION"), canon::reading::CANON_PACKAGES];
                return sheets(head.into_iter().chain(names));
            }
            ("unpacked", [name]) => {
                let package = shipped().find(|package| package.name == *name);
                let package = package.expect("a package that ships");
                let sources = package.files.iter().map(|file| [file.path, file.written]);
                let others = package.assets.iter().map(|file| [file.path, file.written]);
                return sheets(sources.chain(others).flatten());
            }
            ("fetch", [url, version]) => {
                let fault = canon::deps::reached(url, version).err();
                return sheets([&fault.unwrap_or_default()[..]]);
            }
            ("check", [path, fix]) => return done(check(path, *fix == "fix")),
            ("build", [entry, folder, stem]) => {
                return done(build(entry, Path::new(folder), stem));
            }
            ("compile", [entry]) => {
                let compiled = compile(entry).map(|(worlds, built)| (worlds, built.bytes));
                return self.keep(entry, compiled);
            }
            ("open", [wasm]) => {
                let bytes =
                    fs::read(wasm).map_err(|e| eprintln!("error: cannot read `{wasm}`: {e}"));
                return self.keep(wasm, bytes.ok().map(|bytes| (String::new(), bytes)));
            }
            ("rehearse", [file]) => {
                let bytes = rehearse(file);
                return self.keep(file, bytes.map(|bytes| (String::new(), bytes)));
            }
            ("trials", files) => {
                let components: Vec<Vec<u8>> = files.iter().filter_map(|f| rehearse(f)).collect();
                let failed = match components.is_empty() {
                    true => 0,
                    false => canon::runtime::run_components(&components),
                };
                let clean = components.len() - failed;
                return format!("{clean} {}", files.len() - clean);
            }
            ("run", [entry, args @ ..]) => {
                canon::runtime::run_component(&self.built[*entry].1, args);
            }
            ("serve", [addr, parts @ ..]) => self.serve(addr, parts),
            ("window", parts) => {
                let (page, server) = self.parts(parts);
                let title = parts.get(2).copied().unwrap_or_default();
                window(title, page.expect("a page"), server.as_deref());
            }
            ("toolchains", []) => return toolchain::told(),
            ("equip", [channel]) => toolchain::equip(channel),
            ("adopt", [channel]) => toolchain::adopt(channel),
            ("latest", []) => return toolchain::latest(),
            ("inspect", [file]) => return inspect(file),
            ("push", [wasm]) => return done(push(&self.reference, wasm)),
            _ => return String::new(),
        }
        done(true)
    }

    fn keep(&mut self, entry: &str, built: Option<(String, Vec<u8>)>) -> String {
        let Some(built) = built else {
            return String::new();
        };
        let worlds = format!("+{}", built.0);
        self.built.insert(entry.to_string(), built);
        worlds
    }

    /// The page and the server among `parts`, each an entry, the folder of its
    /// artifacts and their stem.
    fn parts(&self, parts: &[&str]) -> (Option<WebAssets>, Option<Vec<u8>>) {
        let (mut page, mut server) = (None, None);
        for [entry, folder, stem] in parts.as_chunks::<3>().0 {
            let (worlds, bytes) = &self.built[*entry];
            if worlds.contains('p') {
                page = Some(WebAssets::new(stem, bytes.clone()).with_dir(Path::new(folder)));
            } else {
                server = Some(bytes.clone());
            }
        }
        (page, server)
    }

    fn serve(&self, addr: &str, parts: &[&str]) {
        let bind: std::net::SocketAddr = addr.parse().unwrap_or_else(|e| {
            eprintln!("error: invalid `--addr` value `{addr}`: {e}");
            process::exit(1);
        });
        match self.parts(parts) {
            (Some(page), None) => canon::webhost::serve_bundle(bind, page),
            (page, server) => {
                canon::runtime::serve_component(&server.unwrap_or_default(), bind, page);
            }
        }
    }
}

/// The tree a file is read as, in sheets: a mark, then what it is, or no mark
/// and what went wrong.
fn inspect(file: &str) -> String {
    let path = PathBuf::from(file);
    let dir = path.parent().unwrap_or(Path::new("")).to_path_buf();
    match loader::items_of(&dir, &[path]) {
        Ok(items) => sheets(["+", &items.concat()]),
        Err(err) => sheets(["", &told(file, &err)]),
    }
}

/// What is at `path`, in sheets: its kind (`file`, `folder`, `package`, or
/// `""` for nothing), its name, and the packages it holds, itself for one.
fn look(path: &str) -> String {
    let at = Path::new(path);
    let is_package = |at: &Path| canon::install::has_can_file(&at.join("src"));
    let named = at.canonicalize().unwrap_or_default();
    let name = at.file_name().or(named.file_name());
    let name = name.map(|name| name.to_string_lossy().into_owned());
    let mut packages: Vec<String> = Vec::new();
    let kind = match () {
        _ if at.is_file() => "file",
        _ if !at.is_dir() => "",
        _ if is_package(at) => {
            packages.push(path.to_string());
            "package"
        }
        _ => {
            let inner = fs::read_dir(at).into_iter().flatten().flatten();
            let inner = inner.map(|entry| entry.path()).filter(|at| is_package(at));
            packages.extend(inner.map(|at| at.to_string_lossy().into_owned()));
            packages.sort();
            "folder"
        }
    };
    let name = name.unwrap_or_else(|| "out".to_string());
    let head = [kind, &name].into_iter();
    sheets(head.chain(packages.iter().map(String::as_str)))
}

/// The files at the top of the `src/` of the package at `path`, a line each,
/// behind the letters of the worlds they start in. A file that does not read
/// ends the command: nothing can be said of a package around it.
fn worlds(path: &str) -> String {
    let src = Path::new(path).join("src");
    let files = fs::read_dir(&src).into_iter().flatten().flatten();
    let mut files: Vec<PathBuf> = files
        .map(|file| file.path())
        .filter(|file| file.is_file() && file.extension().is_some_and(|e| e == "can"))
        .collect();
    files.sort();
    if !auto_install(&src.to_string_lossy()) {
        process::exit(1);
    }
    let worlds = loader::worlds_of(&src, &files).unwrap_or_else(|err| {
        eprintln!("{}", told(path, &err));
        process::exit(1);
    });
    let lines = worlds.iter().zip(&files);
    let lines = lines.map(|(worlds, file)| format!("{worlds} {}\n", file.display()));
    lines.collect()
}

/// Where `canon publish` pushes, once `wkg` is there to do it.
fn reference(args: &[String]) -> String {
    let Some(reference) = args.get(1).filter(|a| !a.starts_with('-')).cloned() else {
        eprintln!("Usage: canon publish <oci-ref> [target] [-p name]");
        eprintln!("       e.g. canon publish ghcr.io/you/my-lib:1.0.0 my-lib");
        process::exit(1);
    };
    if which("wkg").is_none() {
        eprintln!(
            "error: `canon publish` shells out to `wkg` (wasm-pkg-tools), which is not on PATH."
        );
        eprintln!("       Install it with `cargo install wkg`, or download a release binary:");
        eprintln!("       https://github.com/bytecodealliance/wasm-pkg-tools/releases");
        process::exit(1);
    }
    reference
}

fn push(reference: &str, wasm: &str) -> bool {
    let mut wkg = process::Command::new("wkg");
    match wkg.args(["oci", "push", reference, wasm]).status() {
        Ok(status) if status.success() => {
            println!("Published {wasm} to {reference}");
            true
        }
        Ok(status) => process::exit(status.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("error: failed to run `wkg`: {e}");
            false
        }
    }
}

/// Load one `.can` entry, repair it in place if `fix`, and check it.
/// Prints any diagnostics; returns `true` when clean.
fn check(path: &str, fix: bool) -> bool {
    let loaded = match load(path, loader::load_module) {
        Some(loaded) if fix && apply_fixes(&loaded) => load(path, loader::load_module),
        loaded => loaded,
    };
    loaded.is_some_and(|loaded| is_right(path, &loaded))
}

/// Whether the checker finds nothing in `loaded`; prints what it finds.
fn is_right(path: &str, loaded: &LoadResult) -> bool {
    let errors = checker::check_loaded(loaded);
    for err in &errors {
        eprintln!("{}", told(path, err));
    }
    if !errors.is_empty() {
        eprintln!("{} error(s) found.", errors.len());
    }
    errors.is_empty()
}

/// Every file under `folder` whose name ends in `ending`, sorted, hidden ones
/// aside.
fn files(folder: &Path, ending: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            } else if path.is_dir() {
                folders.push(path);
            } else if name.ends_with(ending) {
                out.push(path);
            }
        }
    }
    out.sort();
    let shown = out.iter().map(|path| path.to_string_lossy().into_owned());
    shown.collect()
}

/// Writes `files`, a path in `folder` then a text for each, those that are not
/// there yet, and says their paths. A file that does not write ends the command.
fn put(folder: &Path, files: &[&str]) -> String {
    let mut said = Vec::new();
    for [path, text] in files.as_chunks::<2>().0 {
        let to = folder.join(path);
        if fs::read(&to).is_ok_and(|held| held == text.as_bytes()) {
            continue;
        }
        let written = fs::create_dir_all(to.parent().unwrap_or(folder));
        if let Err(e) = written.and_then(|()| fs::write(&to, text)) {
            eprintln!("error: could not write `{}`: {e}", to.display());
            process::exit(1);
        }
        said.push(*path);
    }
    said.join("\n")
}

/// Removes what is at `path`, or ends the command.
fn clear(path: &Path) {
    let removed = match path.is_dir() {
        true => fs::remove_dir_all(path),
        false if path.exists() => fs::remove_file(path),
        false => Ok(()),
    };
    if let Err(e) = removed {
        eprintln!("error: could not remove `{}`: {e}", path.display());
        process::exit(1);
    }
}

/// The packages that ship with the toolchain, beside the prelude.
fn shipped() -> impl Iterator<Item = &'static BundledPackage> {
    let packages = loader::BUNDLED_PACKAGES.iter();
    packages.filter(|package| package.name != loader::PRELUDE)
}

/// What the program entered at `entry` compiles to, with the letters of the
/// worlds it starts in: a component, or a web app's core module. `None` once a
/// failure is reported.
fn compile(entry: &str) -> Option<(String, Built)> {
    let loaded = load(entry, loader::load_module)?;
    if !is_right(entry, &loaded) {
        return None;
    }
    let built = generate(entry, &loaded)
        .map_err(|e| eprintln!("error: {e}"))
        .ok()?;
    Some((loaded.stamped.worlds, built))
}

fn generate(entry: &str, loaded: &LoadResult) -> Result<Built, String> {
    if !loaded.library {
        return codegen::generate(loaded, "");
    }
    let package = Path::new(entry)
        .canonicalize()
        .ok()
        .and_then(|src| Some(src.parent()?.file_name()?.to_str()?.to_string()))
        .unwrap_or_default();
    for why in canon::library::skipped(loaded, &package)?.lines() {
        eprintln!("note: not exported: {why}");
    }
    codegen::generate(loaded, &package)
}

/// Writes the artifacts of the program entered at `entry` into `folder`.
fn build(entry: &str, folder: &Path, stem: &str) -> bool {
    let Some((worlds, built)) = compile(entry) else {
        return false;
    };

    // Web apps get the three-file bundle instead of a `.wasm` + `.wit`
    // pair — the output is a directory you can serve as-is (or open
    // via `canon run`, which serves it for you).
    if worlds.contains('p') {
        if let Err(e) = canon::webhost::write_bundle(folder, stem, &built.bytes) {
            eprintln!("error: {e}");
            return false;
        }
        println!(
            "Compiled to: {}",
            folder.join(format!("{}.wasm", stem)).display()
        );
        println!(
            "Web bundle : {} (index.html + canon-web.js; serve the directory, or `canon run`)",
            folder.display()
        );
        // The desktop app: a copy of `canon` named after the package,
        // which shows the bundle beside it through the `canon-window`
        // beside it (absent where this toolchain ships none).
        let Ok(canon) = env::current_exe() else {
            return true;
        };
        let window = format!("canon-window{}", env::consts::EXE_SUFFIX);
        let app = format!("{}{}", stem, env::consts::EXE_SUFFIX);
        for (from, to) in [
            (canon.clone(), app.as_str()),
            (canon.with_file_name(&window), &window),
        ] {
            if !from.is_file() {
                continue;
            }
            if let Err(e) = fs::copy(&from, folder.join(to)) {
                eprintln!("error: {}: {e}", folder.join(to).display());
                return false;
            }
        }
        println!("Desktop app: {}", folder.join(app).display());
        return true;
    }

    let wasm_path = folder.join(format!("{}.wasm", stem));
    let wit_path = folder.join(format!("{}.wit", stem));
    if let Err(e) = fs::create_dir_all(folder) {
        eprintln!("error: {e}");
        return false;
    }
    if let Err(e) = fs::write(&wasm_path, &built.bytes) {
        eprintln!("error: {e}");
        return false;
    }
    if let Err(e) = fs::write(&wit_path, &built.wit) {
        eprintln!("error: {e}");
        return false;
    }
    println!("Compiled to: {}", wasm_path.display());
    println!("WIT world : {}", wit_path.display());
    true
}

/// The component that runs the tests of a file, or `None` once a failure is
/// printed.
fn rehearse(file_path: &str) -> Option<Vec<u8>> {
    let mut loaded = load(file_path, loader::load_tests)?;

    // Reject test files that try to define their own `Run`: we write it.
    let entry = loaded.stamped.own('e').into_iter().next();
    if let Some(at) = entry.filter(|_| loaded.stamped.worlds.contains('r')) {
        let message = "test files must not declare a `Run`: `canon test` writes one";
        loaded.refusal = loaded.stamped.refusal(at, message);
    }

    if !is_right(file_path, &loaded) {
        return None;
    }

    let tests = codegen::tests(&loaded, file_path)
        .map_err(|e| eprintln!("error: {e}"))
        .ok()?;
    if tests.is_none() {
        eprintln!(
            "error: no tests found in `{}`: write an example (`Uppercase(\"GoodBye\") = \"GOODBYE\"`)",
            file_path
        );
    }
    tests
}

/// Run a web or fullstack package as a desktop app, in its own window.
pub fn window(title: &str, web: canon::webhost::WebAssets, server: Option<&[u8]>) -> ! {
    let app = canon::runtime::App::new(web, server).unwrap_or_else(|e| {
        eprintln!("error: {e:?}");
        process::exit(1);
    });
    canon::window::open(title, app)
}

fn load(
    file_path: &str,
    load: fn(&Path) -> canon::error::Result<LoadResult>,
) -> Option<LoadResult> {
    // Auto-install: if the file lives inside a Canon project whose
    // `[imports]` are out-of-date with what's materialized under
    // `bindgen/`, run `canon install` first so the binding files exist
    // before the loader looks for them. This is what makes `canon run`
    // / `canon check` / `canon build` work without a separate
    // `canon install` step in normal use. Errors during the auto-step
    // are printed to stderr and treated as load failures.
    if !auto_install(file_path) {
        return None;
    }
    match load(Path::new(file_path)) {
        Ok(r) => Some(r),
        Err(err) => {
            eprintln!("{}", told(file_path, &err));
            None
        }
    }
}

/// Writes the bindings that the project of the file at `path` misses, and says
/// so. Returns whether it has them all.
fn auto_install(path: &str) -> bool {
    let Some(root) = canon::install::find_project_root(Path::new(path)) else {
        return true;
    };
    let line = sheets(["renew", &root.to_string_lossy()]);
    conducted_piece("binding", line, &mut Machine::default()) == 0
}

/// `canon check --fix`: rewrite every user-authored source that has
/// drifted from canonical form back into it — the write-side mirror of
/// the compiler's format phase (`checker::check_loaded`), repairing
/// exactly the errors that phase reports (formatting, including
/// sort-order violations, and the import lines the file needs). Returns whether anything was written, so
/// the caller knows to re-load. Same skips as the phase: `.md` assets
/// (synthesized Canon the author never edits), bundled packages, and
/// files that don't parse (the checker owns that diagnostic).
fn apply_fixes(loaded: &LoadResult) -> bool {
    let mut wrote = false;
    for (src, laid) in loaded.laid() {
        let Ok(canonical) = laid.text else { continue };
        if canonical == src.source {
            continue;
        }
        if let Err(err) = fs::write(&src.path, &canonical) {
            eprintln!("error: could not write '{}': {}", src.path.display(), err);
            process::exit(1);
        }
        println!("fixed: {}", src.path.display());
        wrote = true;
    }
    wrote
}

fn told(file_path: &str, err: &CanonError) -> String {
    let span = err.span();
    // The span names the file it points into — in a multi-file load
    // that is whichever file was lexed, not the entry. `file_path` is
    // the fallback for a span from no file.
    let path = canon::error::file_path(span.file);
    format!(
        "error[{}:{}:{}]: {}",
        path.as_deref().unwrap_or(file_path),
        span.line,
        span.column,
        err.message()
    )
}

pub fn which(cmd: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(cmd);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}
