//! What the commands ask of the machine. `canonc`
//! conducts them (`canonc/src/command/`): it reads the command line, says what
//! to compile and what to print; here is what it asks of the machine.

use crate::toolchain;
use canon::error::CanonError;
use canon::library::Library;
use canon::loader::{self, LoadResult};
use canon::reading::sheets;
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
    let slots = vec![sheets(args.iter().map(String::as_str))];
    let code = score::conducted("command", slots, &mut |call, words| {
        machine.asked(call, words)
    });
    let code = code.parse().unwrap_or_else(|_| {
        eprintln!("error: `canonc` stopped on this command");
        1
    });
    if code != 0 {
        process::exit(code);
    }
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
            ("tests", [folder]) => {
                let files = test_files(Path::new(folder));
                return sheets(["+"].into_iter().chain(files.iter().map(String::as_str)));
            }
            ("check", [path, fix]) => return done(check(path, *fix == "fix")),
            ("build", [entry, folder, stem]) => {
                return done(build(entry, Path::new(folder), stem));
            }
            ("compile", [entry]) => return self.keep(entry, compile(entry)),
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
            ("add", [spec, target]) => return report(add(spec, target)),
            ("bindgen", [input, folder]) => return report(bindgen(input, folder)),
            ("doc", [target]) => return report(doc(target)),
            ("inspect", [file]) => return report(inspect(file)),
            ("install", [target]) => return report(install(target)),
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

/// What a command that works alone says: in sheets, a mark, what it prints and
/// what it warns of, or no mark and what went wrong.
fn report(told: Result<(String, String), String>) -> String {
    match told {
        Ok((said, warned)) => sheets(["+", &said, &warned]),
        Err(fault) => sheets(["", &fault]),
    }
}

/// The tree a file is read as.
fn inspect(file: &str) -> Result<(String, String), String> {
    let path = PathBuf::from(file);
    let dir = path.parent().unwrap_or(Path::new("")).to_path_buf();
    let items = loader::items_of(&dir, &[path]).map_err(|err| told(file, &err))?;
    Ok((items.concat(), String::new()))
}

fn lines(mark: &str, lines: impl Iterator<Item = String>) -> String {
    let lines: Vec<String> = lines.map(|line| format!("{mark}: {line}")).collect();
    lines.join("\n")
}

/// The files written, then what was left aside.
fn bindings(written: &[PathBuf], skipped: &[String]) -> (String, String) {
    let written = written.iter().map(|path| path.display().to_string());
    (
        lines("wrote", written),
        lines("skipped", skipped.iter().cloned()),
    )
}

fn bindgen(input: &str, folder: &str) -> Result<(String, String), String> {
    let made = canon::bindgen::write(Path::new(input), Path::new(folder));
    let made = made.map_err(|e| format!("error: {e}"))?;
    match made.files.is_empty() {
        true => {
            let warned = format!("warning: no interfaces found in `{input}`");
            Ok((String::new(), warned))
        }
        false => Ok(bindings(&made.files, &made.skipped)),
    }
}

fn install(target: &str) -> Result<(String, String), String> {
    let root = Path::new(target);
    let made = canon::install::install(root).map_err(|e| format!("error: {e}"))?;
    if !made.files.is_empty() || !made.skipped.is_empty() {
        return Ok(bindings(&made.files, &made.skipped));
    }
    match root.join("wit").is_dir() {
        true => {
            let said = format!("no WIT sources under `{target}/wit/` - nothing to install");
            Ok((said, String::new()))
        }
        false => Err(format!(
            "error: no `wit/` directory at `{target}` — external imports are declared by putting \
             WIT sources under `wit/`"
        )),
    }
}

/// Adds the dependency `spec` to the project that `target` is in, or `target`
/// itself outside of one; with no `spec`, says what there is to add.
fn add(spec: &str, target: &str) -> Result<(String, String), String> {
    if spec.is_empty() {
        let shipped = canon::add::addable().map(|package| format!("  {}\n", package.name));
        return Err(format!(
            "Usage: canon add <package> [target]\n\nPackages that ship with canon {}:\n{}\n\
             Any other package is `<git-url>@<tag>`, e.g. https://github.com/acme/greet@v1.2.0",
            canon::add::VERSION,
            shipped.collect::<String>()
        ));
    }
    let target = Path::new(if target.is_empty() { "." } else { target });
    if !target.is_dir() {
        return Err(format!("error: `{}` is not a directory", target.display()));
    }
    let root = canon::install::find_project_root(target).unwrap_or(target.to_path_buf());
    let added = canon::add::add(&root, spec).map_err(|e| format!("error: {e}"))?;
    let (package, dir) = (&added.package, &added.dir);
    let mut said = format!(
        "added {package}@{} -> {} ({} file{})",
        added.version,
        dir.strip_prefix(".").unwrap_or(dir).display(),
        added.files,
        if added.files == 1 { "" } else { "s" }
    );
    if let Some(old) = added.replaced {
        said += &format!("\nreplaced {package}@{old}");
    }
    Ok((said, String::new()))
}

/// Writes the guide of the package at `target`, or of every package under it as
/// one site with an index, into its `build/doc/`.
fn doc(target: &str) -> Result<(String, String), String> {
    let path = Path::new(target);
    if !path.is_dir() {
        return Err(format!(
            "error: `{target}` is not a directory\nhint: `canon doc` documents a package — a \
             directory with `.can` files under `src/`"
        ));
    }
    let out = path.join("build").join("doc");
    let unwritten = |e| format!("error: could not write `{}`: {e}", out.display());
    let build = |name: &str, package: &Path, in_site| {
        canon::doc::build(name, &package.join("src"), in_site).map_err(|e| format!("error: {e}"))
    };
    if canon::install::has_can_file(&path.join("src")) {
        let name = path.file_name().map(|name| name.to_string_lossy());
        let api = build(&name.unwrap_or(target.into()), path, false)?;
        let pages = canon::doc::render(&api, &out).map_err(unwritten)?;
        let (package, types, out) = (&api.package, api.names.len(), out.display());
        let said = format!("{package}: {pages} pages ({types} types) -> {out}");
        return Ok((said, String::new()));
    }
    let mut packages: Vec<(String, PathBuf)> = Vec::new();
    collect_packages(path, path, &mut packages);
    packages.sort();
    if packages.is_empty() {
        return Err(format!(
            "error: `{target}` is not a Canon package (no `src/` tree of `.can` files) and holds none"
        ));
    }
    let apis = packages.iter().map(|(name, at)| build(name, at, true));
    let apis = apis.collect::<Result<Vec<_>, _>>()?;
    let pages = canon::doc::render_site(&apis, &out).map_err(unwritten)?;
    let types = apis.iter();
    let types = types.map(|api| format!("{}: {} types\n", api.package, api.names.len()));
    let said = format!(
        "{}{} packages, {pages} pages -> {}",
        types.collect::<String>(),
        apis.len(),
        out.display()
    );
    Ok((said, String::new()))
}

/// Every package under `dir`, named by its path from `root`: a
/// directory with `.can` files under `src/` is one, and the walk
/// continues into everything but a package's own trees.
fn collect_packages(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    if dir != root && canon::install::has_can_file(&dir.join("src")) {
        let name = dir
            .strip_prefix(root)
            .unwrap_or(dir)
            .to_string_lossy()
            .replace('\\', "/");
        out.push((name, dir.to_path_buf()));
    }
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !path.is_dir()
            || name.starts_with('.')
            || ["src", "bindgen", "wit", "build"].contains(&name.as_ref())
        {
            continue;
        }
        collect_packages(root, &path, out);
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

/// Every `*_test.can` under `dir`, sorted. A dependency (`<name>@<version>`)
/// keeps its tests to itself.
fn test_files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() && !name.contains('@') {
                dirs.push(path);
            } else if name.ends_with("_test.can") {
                out.push(path.to_string_lossy().into_owned());
            }
        }
    }
    out.sort();
    out
}

/// What the program entered at `entry` compiles to, with the letters of the
/// worlds it starts in: a component with the components its project ships
/// linked in (`compose::plug`), or a web app's core module. `None` once a
/// failure is reported.
fn compile(entry: &str) -> Option<(String, Vec<u8>)> {
    let loaded = load(entry, loader::load_module)?;
    if !is_right(entry, &loaded) {
        return None;
    }
    let bytes = generate(entry, &loaded)
        .map_err(|e| eprintln!("error: {e}"))
        .ok()?;
    let bytes = match loaded.is_page() {
        true => bytes,
        false => plugged(entry, bytes)?,
    };
    Some((loaded.stamped.worlds, bytes))
}

/// `bytes`, entered at `entry`, with the components its project ships.
fn plugged(entry: &str, bytes: Vec<u8>) -> Option<Vec<u8>> {
    let Some(root) = canon::install::find_project_root(Path::new(entry)) else {
        return Some(bytes);
    };
    canon::compose::plug(bytes, &root)
        .map_err(|e| eprintln!("error: {e}"))
        .ok()
}

fn generate(entry: &str, loaded: &LoadResult) -> Result<Vec<u8>, String> {
    if !loaded.library {
        return codegen::generate(loaded, None);
    }
    let package = Path::new(entry)
        .canonicalize()
        .ok()
        .and_then(|src| Some(src.parent()?.file_name()?.to_str()?.to_string()))
        .unwrap_or_default();
    let library = Library::new(loaded, &package)?;
    for why in &library.skipped {
        eprintln!("note: not exported: {why}");
    }
    codegen::generate(loaded, Some(&library))
}

/// Writes the artifacts of the program entered at `entry` into `folder`.
fn build(entry: &str, folder: &Path, stem: &str) -> bool {
    let Some((worlds, component_bytes)) = compile(entry) else {
        return false;
    };

    // Web apps get the three-file bundle instead of a `.wasm` + `.wit`
    // pair — the output is a directory you can serve as-is (or open
    // via `canon run`, which serves it for you).
    if worlds.contains('p') {
        if let Err(e) = canon::webhost::write_bundle(folder, stem, &component_bytes) {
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

    let wit_text = codegen::generate_wit(&component_bytes);
    let wasm_path = folder.join(format!("{}.wasm", stem));
    let wit_path = folder.join(format!("{}.wit", stem));
    if let Err(e) = fs::create_dir_all(folder) {
        eprintln!("error: {e}");
        return false;
    }
    if let Err(e) = fs::write(&wasm_path, &component_bytes) {
        eprintln!("error: {e}");
        return false;
    }
    if let Err(e) = fs::write(&wit_path, wit_text.as_bytes()) {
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
    plugged(file_path, tests?)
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
    match canon::install::install(&root) {
        Ok(made) if made.changed == 0 => true,
        Ok(made) => {
            eprintln!("installed {} binding file(s)", made.changed);
            for note in &made.skipped {
                eprintln!("skipped: {note}");
            }
            true
        }
        Err(err) => {
            eprintln!("error: install failed: {err}");
            false
        }
    }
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
