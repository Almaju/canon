mod command;

use canon::error::CanonError;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    // Toolchain launcher: when this binary is the installed launcher
    // (`~/.canon/bin/canon`), resolve the active toolchain and hand off to it.
    // `launch` strips a leading `stable`/`nightly` channel word; if the
    // resolved toolchain differs from this binary it execs it and never
    // returns. `canon use` and directly-run binaries (dev builds, an exec'd
    // toolchain) fall through and run in-process.
    if let Some((title, web, server)) = bundled_app() {
        command::window(&title, web, server.as_deref());
    }
    let args = toolchain::launch(env::args().collect());

    if args.len() < 2 {
        print_help();
        process::exit(1);
    }

    let cmd = args[1].as_str();
    let rest: Vec<String> = args[2..].to_vec();

    match cmd {
        "doc" => cmd_doc(&rest),
        "inspect" => cmd_inspect(&rest),
        "bindgen" => cmd_bindgen(&rest),
        "install" => cmd_install(&rest),
        "add" => cmd_add(&rest),
        "build" | "check" | "publish" | "run" | "test" => command::conducted(&args[1..]),
        "lsp" => canon::lsp::run(),
        "upgrade" => cmd_upgrade(&rest),
        "use" => toolchain::cmd_use(&rest),
        "--version" | "-V" => {
            println!("canon {}", VERSION);
        }
        "help" | "--help" | "-h" => print_help(),
        other => {
            eprintln!("error: unknown command '{}'", other);
            eprintln!();
            print_help();
            process::exit(1);
        }
    }
}

fn print_help() {
    println!("canon {} - the Canon language compiler", VERSION);
    println!();
    println!("Usage: canon <command> [args]");
    println!();
    println!("A target is either a package directory (a `src/` tree of `.can`");
    println!("files; entry files are found by shape, no filename is special),");
    println!("a workspace directory (one whose immediate subdirectories are");
    println!("packages), or a single `.can` file. When omitted, defaults");
    println!("to the current directory.");
    println!();
    println!("Commands:");
    println!("  run [target] [-p name] [--addr <ip:port>] [args...]");
    println!("                            Compile and run a Canon program. HTTP handlers,");
    println!("                            web apps, and fullstack packages are served on");
    println!("                            `--addr` (default 127.0.0.1:8080). A built");
    println!("                            `.wasm` runs as is, or serves on `--addr`.");
    println!("  build [target] [-p name]  Compile to a WASM component (.wasm)");
    println!("  check [target] [-p name] [--fix]");
    println!("                            Check canonical form, sort order, and types.");
    println!("                            With `--fix`, rewrites what is mechanically");
    println!("                            fixable (formatting, ordering) in place first.");
    println!("  doc [package]             Render the package's API reference — every type,");
    println!("                            what constructs it, and what it pipes into — as a");
    println!("                            static site under `<package>/build/doc/`.");
    println!("  test <file.can | dir>     Run tests (`Shout(\"hi\") = \"hi!\"`). A");
    println!("                            directory runs every `*_test.can` file under it");
    println!("                            in one process, sharing setup across files.");
    println!("  inspect <file.can>        Print the tree the file is read as");
    println!("  bindgen <wit-or-wasm> [-o <dir>]");
    println!(
        "                            Generate Canon bindings from a WIT package or WASM component"
    );
    println!("  add <package> [target]    Add a dependency to `<target>/src/`: a name that");
    println!("                            ships with the toolchain (`canon/sandbox`), or a git");
    println!("                            repository at a tag (`<git-url>@<tag>`). With no");
    println!("                            package, lists what ships.");
    println!("  publish <oci-ref> [target] [-p name]");
    println!("                            Build the target and push its component to an");
    println!("                            OCI registry (shells out to `wkg`)");
    println!("  lsp                       Start the Language Server Protocol server");
    println!("  upgrade [--check]         Update the active toolchain");
    println!("  use [stable|nightly]      Show the active toolchain, or make this");
    println!("                            directory (and below) use one — installing it");
    println!("                            if needed. Run in ~ to set it for everything.");
    println!("  stable|nightly <command>  Run one command with that toolchain");
    println!("                            (e.g. `canon nightly run app.can`)");
    println!("  --version, -V             Print version");
    println!("  help                      Print this message");
}

/// `canon inspect <file.can>`: the tree the file is read as.
fn cmd_inspect(args: &[String]) {
    let [file_path] = args else {
        println!("Usage: canon inspect <file.can>");
        process::exit(1);
    };
    let path = PathBuf::from(file_path);
    let dir = path.parent().unwrap_or(Path::new("")).to_path_buf();
    match canon::loader::items_of(&dir, &[path]) {
        Ok(items) => println!("{}", items.concat()),
        Err(err) => {
            print_error(file_path, &err);
            process::exit(1);
        }
    }
}

fn cmd_bindgen(args: &[String]) {
    let mut input: Option<String> = None;
    let mut out_dir: Option<String> = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-o" | "--out" => match iter.next() {
                Some(v) => out_dir = Some(v.clone()),
                None => {
                    eprintln!("error: `-o` requires a directory argument");
                    process::exit(1);
                }
            },
            "--help" | "-h" => {
                println!("Usage: canon bindgen <wit-or-wasm> [-o <dir>]");
                println!();
                println!("  <wit-or-wasm>   A `.wit` file, a directory of `.wit` files, or a");
                println!("                  WebAssembly Component `.wasm` whose embedded WIT will");
                println!("                  be extracted.");
                println!("  -o <dir>        Output root (default: current directory).");
                println!();
                println!("Bindings are written as `<dir>/<namespace>/<package>/<interface>.can`,");
                println!("e.g. `wasi/clocks@0.3.3/monotonic-clock/main.can`.");
                return;
            }
            other if other.starts_with('-') => {
                eprintln!("error: unknown bindgen flag '{}'", other);
                process::exit(1);
            }
            other => {
                if let Some(existing) = input.as_deref() {
                    eprintln!(
                        "error: multiple input paths given ('{}' and '{}')",
                        existing, other
                    );
                    process::exit(1);
                }
                input = Some(other.to_string());
            }
        }
    }

    let input = match input {
        Some(p) => p,
        None => {
            eprintln!("error: missing input path (expected a `.wit` file or `.wasm` component)");
            process::exit(1);
        }
    };
    let out_path = out_dir.as_deref().map(Path::new);
    match canon::bindgen::run(Path::new(&input), out_path) {
        Ok(outcome) => {
            if outcome.written.is_empty() {
                eprintln!("warning: no interfaces found in `{}`", input);
            } else {
                for p in &outcome.written {
                    println!("wrote: {}", p.display());
                }
            }
            for note in &outcome.skipped {
                eprintln!("skipped: {}", note);
            }
        }
        Err(err) => {
            eprintln!("error: {}", err);
            process::exit(1);
        }
    }
}

fn cmd_install(args: &[String]) {
    let mut target: Option<String> = None;
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("Usage: canon install [target]");
                println!();
                println!("  target       The project directory (containing `wit/`).");
                println!("               Defaults to the current directory.");
                println!();
                println!("For every WIT source under `<target>/wit/` (a `.wit` file or a");
                println!("directory of them), materializes the corresponding Canon bindings");
                println!("into `<target>/bindgen/` under `<ns>/<pkg>@<ver>/<iface>/main.can`.");
                println!("Wasm-component sources (`*.wasm`) are recorded as deferred.");
                return;
            }
            other if other.starts_with('-') => {
                eprintln!("error: unknown install flag '{}'", other);
                process::exit(1);
            }
            other => {
                if let Some(existing) = target.as_deref() {
                    eprintln!(
                        "error: multiple targets given ('{}' and '{}')",
                        existing, other
                    );
                    process::exit(1);
                }
                target = Some(other.to_string());
            }
        }
    }

    let target_path = target
        .as_deref()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    match canon::install::install(&target_path) {
        Ok(outcome) => {
            if outcome.written.is_empty() && outcome.skipped.is_empty() {
                println!(
                    "no WIT sources under `{}/wit/` - nothing to install",
                    target_path.display()
                );
            } else {
                for p in &outcome.written {
                    println!("wrote: {}", p.display());
                }
                for note in &outcome.skipped {
                    eprintln!("skipped: {}", note);
                }
            }
        }
        Err(err) => {
            eprintln!("error: {}", err);
            process::exit(1);
        }
    }
}

/// `canon add <package> [target]` — write a dependency into the target's
/// `src/` (`canon::add`). The target is the project root when the
/// directory is inside one, else the directory itself.
fn cmd_add(args: &[String]) {
    let mut positional: Vec<&str> = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("Usage: canon add <package> [target]");
                println!();
                println!("  package      `<ns>/<name>` of a package bundled with this toolchain,");
                println!("               or `<git-url>@<tag>` of a repository holding one,");
                println!("               or `<git-url>//<folder>@<tag>` of a folder in one,");
                println!("               pinned by the repository's tag `<folder>@<tag>`.");
                println!("  target       A directory inside the project. Defaults to the");
                println!("               current directory.");
                println!();
                println!("Writes `src/<name>@<version>` at the project root — the entry is the");
                println!("whole declaration, and its name is the version pin: a copy of a");
                println!("bundled package at the toolchain's version, or a pin (a file holding");
                println!("the repository's URL) fetched at the tag on first use. An entry at");
                println!("another version is replaced.");
                return;
            }
            other if other.starts_with('-') => {
                eprintln!("error: unknown add flag '{}'", other);
                process::exit(1);
            }
            other => positional.push(other),
        }
    }
    let Some(spec) = positional.first().copied() else {
        eprintln!("Usage: canon add <package> [target]");
        eprintln!();
        eprintln!("Packages that ship with canon {}:", VERSION);
        for pkg in canon::add::addable() {
            eprintln!("  {}", pkg.name);
        }
        eprintln!();
        eprintln!(
            "Any other package is `<git-url>@<tag>`, e.g. https://github.com/acme/greet@v1.2.0"
        );
        process::exit(1);
    };
    if positional.len() > 2 {
        eprintln!("error: unexpected argument '{}'", positional[2]);
        process::exit(1);
    }
    let target = PathBuf::from(positional.get(1).copied().unwrap_or("."));
    if !target.is_dir() {
        eprintln!("error: `{}` is not a directory", target.display());
        process::exit(1);
    }
    let root = canon::install::find_project_root(&target).unwrap_or(target);
    match canon::add::add(&root, spec) {
        Ok(outcome) => {
            println!(
                "added {}@{} -> {} ({} file{})",
                outcome.package,
                outcome.version,
                outcome
                    .dir
                    .strip_prefix(".")
                    .unwrap_or(&outcome.dir)
                    .display(),
                outcome.files,
                if outcome.files == 1 { "" } else { "s" }
            );
            if let Some(old) = outcome.replaced {
                println!("replaced {}@{}", outcome.package, old);
            }
        }
        Err(msg) => {
            eprintln!("error: {}", msg);
            process::exit(1);
        }
    }
}

/// `canon doc [target]` — the generated API reference.
///
/// Documentation is per *package*, so this resolves the target by
/// package shape alone (a `src/` tree of `.can` files) instead of
/// through the entry scan `build`/`run` use: a library has no entry,
/// and a library is the main thing anyone documents. A package renders
/// into its own `build/doc/`; any other directory renders every package
/// under it — found the way `build.rs` finds the bundled ones, a
/// directory with `src/` named by its path — as one site with an index,
/// into `<target>/build/doc/`.
fn cmd_doc(args: &[String]) {
    let mut target: Option<&str> = None;
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("Usage: canon doc [target]");
                println!();
                println!("Renders every type in a package — its definition, the");
                println!("constructors that produce it, and the constructors that accept");
                println!("it — as a cross-linked static site in `<package>/build/doc/`.");
                println!("A directory of packages renders them all as one site, with an");
                println!("index, into `<target>/build/doc/`.");
                return;
            }
            other if other.starts_with('-') => {
                eprintln!("error: unknown doc flag '{}'", other);
                process::exit(1);
            }
            other if target.is_none() => target = Some(other),
            other => {
                eprintln!("error: unexpected argument '{}'", other);
                process::exit(1);
            }
        }
    }

    let arg = target.unwrap_or(".");
    let path = Path::new(arg);
    if !path.is_dir() {
        eprintln!("error: `{}` is not a directory", arg);
        eprintln!(
            "hint: `canon doc` documents a package — a directory with `.can` files under `src/`"
        );
        process::exit(1);
    }

    let in_site = !canon::install::has_can_file(&path.join("src"));
    let build = |name: &str, pkg: &Path| match canon::doc::build(name, &pkg.join("src"), in_site) {
        Ok(api) => api,
        Err(message) => {
            eprintln!("error: {message}");
            process::exit(1);
        }
    };
    let report = |api: &canon::doc::Api, pages: usize, out: &Path| {
        println!(
            "{}: {} pages ({} types) -> {}",
            api.package,
            pages,
            api.names.len(),
            out.display()
        )
    };
    let out_dir = path.join("build").join("doc");

    if !in_site {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| arg.to_string());
        let api = build(&name, path);
        match canon::doc::render(&api, &out_dir) {
            Ok(pages) => report(&api, pages, &out_dir),
            Err(e) => {
                eprintln!("error: could not write `{}`: {}", out_dir.display(), e);
                process::exit(1);
            }
        }
        return;
    }

    let mut packages: Vec<(String, PathBuf)> = Vec::new();
    collect_packages(path, path, &mut packages);
    packages.sort();
    if packages.is_empty() {
        eprintln!(
            "error: `{}` is not a Canon package (no `src/` tree of `.can` files) \
             and holds none",
            arg
        );
        process::exit(1);
    }
    let apis: Vec<canon::doc::Api> = packages
        .iter()
        .map(|(name, pkg)| build(name, pkg))
        .collect();
    match canon::doc::render_site(&apis, &out_dir) {
        Ok(pages) => {
            for api in &apis {
                println!("{}: {} types", api.package, api.names.len());
            }
            println!(
                "{} packages, {} pages -> {}",
                apis.len(),
                pages,
                out_dir.display()
            );
        }
        Err(e) => {
            eprintln!("error: could not write `{}`: {}", out_dir.display(), e);
            process::exit(1);
        }
    }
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

/// The desktop app `canon build` wrote, when this binary is one: a copy
/// of `canon` named after its package, beside the bundle it shows and,
/// for a fullstack package, the server component (the `.wasm` with a
/// `.wit` beside it).
fn bundled_app() -> Option<(String, canon::webhost::WebAssets, Option<Vec<u8>>)> {
    let exe = env::current_exe().ok()?;
    let stem = exe.file_stem()?.to_str()?.to_string();
    let dir = exe.parent()?;
    if stem == "canon" || !dir.join("index.html").is_file() {
        return None;
    }
    let wasm = fs::read(dir.join(format!("{stem}.wasm"))).ok()?;
    let server = fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        let wit = path.with_extension("wit");
        (path.extension()? == "wasm" && wit.is_file()).then(|| fs::read(&path).ok())?
    });
    let web = canon::webhost::WebAssets::new(&stem, wasm).with_dir(dir);
    Some((stem, web, server))
}

const INSTALL_URL: &str = "https://raw.githubusercontent.com/almaju/canon/main/install.sh";
const RELEASES_LATEST_URL: &str = "https://github.com/almaju/canon/releases/latest";

fn cmd_upgrade(args: &[String]) {
    let mut check_only = false;
    for a in args {
        match a.as_str() {
            "--check" | "-c" => check_only = true,
            "--help" | "-h" => {
                println!("Usage: canon upgrade [--check]");
                println!();
                println!("  Updates the active toolchain to the latest build on its channel.");
                println!("  --check   Only check whether a newer stable release is available.");
                println!();
                println!("  To switch toolchains, see `canon use` or run a single command");
                println!("  with `canon stable <cmd>` / `canon nightly <cmd>`.");
                return;
            }
            other => {
                eprintln!("error: unknown upgrade flag '{}'", other);
                process::exit(1);
            }
        }
    }

    // The toolchain the launcher resolved us to (set on exec), else whatever the
    // current directory / default resolves to.
    let channel = env::var("CANON_RESOLVED")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(toolchain::active_channel);

    if check_only {
        if channel == toolchain::NIGHTLY {
            println!(
                "The nightly toolchain is published continuously (current: {}).\n\
                 Run `canon upgrade` to pull the latest nightly.",
                VERSION
            );
            return;
        }
        let latest = match fetch_latest_tag() {
            Ok(v) => v,
            Err(err) => {
                eprintln!("error: could not check for latest release: {}", err);
                process::exit(1);
            }
        };
        let current = format!("v{}", VERSION);
        if normalize_tag(&latest) == normalize_tag(&current) {
            println!("canon is up to date ({})", current);
        } else {
            println!(
                "A new version is available: {} (current: {})\nRun `canon upgrade` to update.",
                latest, current
            );
        }
        return;
    }

    println!("Updating the '{}' toolchain…", channel);
    toolchain::install(&channel);
}

/// Toolchain management, canon-style: two concepts, nothing else.
///
/// One installation holds both channels under `<install>/toolchains/<name>/`,
/// and the on-PATH `<install>/bin/canon` is a thin launcher that resolves the
/// active toolchain and execs it.
///
/// 1. `canon use [stable|nightly]` — scoped by where you run it: records
///    "this directory and below use X" in a central registry (nothing in the
///    project). Run it at `~` and it is your global default. Using a channel
///    that isn't installed installs it first.
/// 2. `canon stable <cmd>` / `canon nightly <cmd>` — one-shot: the first word
///    picks the toolchain, like a dispatch arm.
///
/// Resolution: explicit channel word → `CANON_TOOLCHAIN` env (CI escape
/// hatch) → nearest `use` ancestor → `stable`. When the fallback lands on a
/// channel that isn't installed, the sole installed toolchain (or the
/// launcher binary itself) runs instead — there is no separate "default"
/// state to configure.
mod toolchain {
    use super::{shell_escape, which, INSTALL_URL};
    use std::env;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process;

    pub const STABLE: &str = "stable";
    pub const NIGHTLY: &str = "nightly";

    /// Install prefix, matching install.sh: `$CANON_INSTALL` or `$HOME/.canon`.
    fn install_dir() -> Option<PathBuf> {
        if let Some(dir) = env::var_os("CANON_INSTALL") {
            return Some(PathBuf::from(dir));
        }
        env::var_os("HOME").map(|home| PathBuf::from(home).join(".canon"))
    }

    fn toolchains_dir() -> Option<PathBuf> {
        install_dir().map(|d| d.join("toolchains"))
    }
    fn uses_file() -> Option<PathBuf> {
        install_dir().map(|d| d.join("uses"))
    }

    fn exe_name() -> &'static str {
        if cfg!(windows) {
            "canon.exe"
        } else {
            "canon"
        }
    }

    /// The toolchain binary path, if that toolchain is installed.
    fn toolchain_bin(name: &str) -> Option<PathBuf> {
        let p = toolchains_dir()?.join(name).join(exe_name());
        p.is_file().then_some(p)
    }

    /// True when the running binary is the installed launcher (`<install>/bin`).
    fn is_launcher() -> bool {
        let exe = match env::current_exe() {
            Ok(e) => e,
            Err(_) => return false,
        };
        let parent = match exe.parent() {
            Some(p) => p,
            None => return false,
        };
        // `current_exe` is canonical (via /proc/self/exe on Linux); canonicalize
        // the bin dir too so a symlinked HOME (or /tmp) still matches.
        let bindir = match install_dir() {
            Some(d) => d.join("bin"),
            None => return false,
        };
        let bindir = bindir.canonicalize().unwrap_or(bindir);
        parent == bindir
    }

    fn env_toolchain() -> Option<String> {
        env::var("CANON_TOOLCHAIN")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    /// The nearest `canon use` ancestor covering the current directory:
    /// longest-prefix match wins, so a deeper `use` shadows one above it.
    fn nearest_use() -> Option<(String, String)> {
        let cwd = env::current_dir().ok()?;
        let cwd = cwd.canonicalize().unwrap_or(cwd);
        let mut best: Option<(usize, String, String)> = None;
        for (path, tc) in read_uses() {
            if cwd.starts_with(&path) {
                let len = Path::new(&path).components().count();
                if best.as_ref().map(|(l, _, _)| len > *l).unwrap_or(true) {
                    best = Some((len, path, tc));
                }
            }
        }
        best.map(|(_, path, tc)| (path, tc))
    }

    /// Where the active toolchain choice came from.
    enum Source {
        Word,
        Env,
        Use(String),
        Fallback,
    }

    fn resolve(word: Option<&str>) -> (String, Source) {
        if let Some(w) = word {
            return (w.to_string(), Source::Word);
        }
        if let Some(e) = env_toolchain() {
            return (e, Source::Env);
        }
        if let Some((path, tc)) = nearest_use() {
            return (tc, Source::Use(path));
        }
        (STABLE.to_string(), Source::Fallback)
    }

    /// The channel a bare `canon` would use here (no channel word).
    pub fn active_channel() -> String {
        resolve(None).0
    }

    /// Front door from `main`: when we are the launcher, hand off to the
    /// resolved toolchain. Returns args with any leading channel word removed.
    pub fn launch(mut args: Vec<String>) -> Vec<String> {
        // A toolchain we exec sets CANON_RESOLVED; never re-dispatch then.
        if env::var_os("CANON_RESOLVED").is_some() {
            take_channel_word(&mut args);
            return args;
        }
        let word = take_channel_word(&mut args);
        // `canon use` manages the launcher's own state; run it in-process.
        let is_mgmt = matches!(args.get(1).map(String::as_str), Some("use"));
        if !is_launcher() || is_mgmt {
            return args;
        }
        let (requested, source) = resolve(word.as_deref());
        match toolchain_bin(&requested) {
            Some(bin) => {
                if env::current_exe().ok().as_ref() != Some(&bin) {
                    exec_toolchain(&bin, &requested, &args);
                }
                args
            }
            None => {
                if matches!(source, Source::Fallback) {
                    // Nothing was chosen and stable isn't on disk. If exactly
                    // one toolchain is installed there is no ambiguity — run
                    // it; otherwise the launcher binary itself is a full
                    // toolchain, so run in-process.
                    let installed = installed_toolchains();
                    if let [only] = installed.as_slice() {
                        if let Some(bin) = toolchain_bin(only) {
                            exec_toolchain(&bin, only, &args);
                        }
                    }
                    return args;
                }
                eprintln!(
                    "error: toolchain '{}' is not installed.\n       \
                     Install and select it with: canon use {}",
                    requested, requested
                );
                process::exit(1);
            }
        }
    }

    /// Remove and return a leading `stable`/`nightly` channel word, if present.
    fn take_channel_word(args: &mut Vec<String>) -> Option<String> {
        if args.len() >= 2 && is_channel(&args[1]) {
            return Some(args.remove(1));
        }
        None
    }

    fn exec_toolchain(bin: &Path, name: &str, args: &[String]) -> ! {
        let mut cmd = process::Command::new(bin);
        cmd.args(&args[1..]);
        cmd.env("CANON_RESOLVED", name);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let err = cmd.exec();
            eprintln!("error: failed to launch toolchain '{}': {}", name, err);
            process::exit(1);
        }
        #[cfg(not(unix))]
        {
            match cmd.status() {
                Ok(s) => process::exit(s.code().unwrap_or(1)),
                Err(e) => {
                    eprintln!("error: failed to launch toolchain '{}': {}", name, e);
                    process::exit(1);
                }
            }
        }
    }

    fn is_channel(name: &str) -> bool {
        name == STABLE || name == NIGHTLY
    }

    /// Download and install a channel's toolchain via install.sh.
    pub fn install(channel: &str) {
        let curl = which("curl");
        let wget = which("wget");
        if curl.is_none() && wget.is_none() {
            eprintln!("error: installing a toolchain requires `curl` or `wget`");
            process::exit(1);
        }
        let fetch = if curl.is_some() {
            format!("curl -fsSL {}", INSTALL_URL)
        } else {
            format!("wget -qO- {}", INSTALL_URL)
        };
        let pipeline = format!("{} | CANON_CHANNEL={} sh", fetch, shell_escape(channel));
        let status = process::Command::new("sh")
            .arg("-c")
            .arg(&pipeline)
            .status();
        match status {
            Ok(s) if s.success() => {}
            Ok(s) => {
                eprintln!("error: toolchain install failed with status: {}", s);
                process::exit(s.code().unwrap_or(1));
            }
            Err(err) => {
                eprintln!("error: failed to run installer: {}", err);
                process::exit(1);
            }
        }
    }

    fn installed_toolchains() -> Vec<String> {
        let mut names = Vec::new();
        if let Some(dir) = toolchains_dir() {
            if let Ok(rd) = fs::read_dir(&dir) {
                for entry in rd.flatten() {
                    if entry.path().is_dir() {
                        if let Some(n) = entry.file_name().to_str() {
                            names.push(n.to_string());
                        }
                    }
                }
            }
        }
        names.sort();
        names
    }

    fn read_uses() -> Vec<(String, String)> {
        uses_file()
            .and_then(|p| fs::read_to_string(p).ok())
            .map(|c| {
                c.lines()
                    .filter_map(|l| {
                        l.trim()
                            .rsplit_once('\t')
                            .map(|(a, b)| (a.to_string(), b.to_string()))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn write_uses(entries: &[(String, String)]) -> Result<(), String> {
        let path = uses_file().ok_or("could not determine install directory")?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let body: String = entries
            .iter()
            .map(|(p, tc)| format!("{}\t{}\n", p, tc))
            .collect();
        fs::write(&path, body).map_err(|e| e.to_string())
    }

    fn cwd_key() -> String {
        let cwd = env::current_dir().unwrap_or_default();
        cwd.canonicalize()
            .unwrap_or(cwd)
            .to_string_lossy()
            .into_owned()
    }

    /// `canon use` — show the active toolchain, or select one for this
    /// directory tree (installing it first when it isn't on disk).
    pub fn cmd_use(args: &[String]) {
        match args.first().map(String::as_str) {
            None => {
                let (active, source) = resolve(None);
                match source {
                    Source::Word => unreachable!("no channel word reaches cmd_use"),
                    Source::Env => println!("{} (CANON_TOOLCHAIN)", active),
                    Source::Use(path) => println!("{} (canon use in {})", active, path),
                    Source::Fallback => println!("{}", active),
                }
                let installed = installed_toolchains();
                if !installed.is_empty() {
                    println!();
                    println!("installed:");
                    for n in installed {
                        println!("  {}", n);
                    }
                }
            }
            Some("--help") | Some("-h") => {
                println!("Usage: canon use [stable|nightly]");
                println!();
                println!("  With no argument, shows the active toolchain and where the");
                println!("  choice comes from.");
                println!("  With a channel, this directory (and everything below it) uses");
                println!("  that toolchain — installing it first if needed. Run it in your");
                println!("  home directory to set the toolchain for everything.");
            }
            Some(ch) if is_channel(ch) => {
                if toolchain_bin(ch).is_none() {
                    println!("Toolchain '{}' is not installed — installing…", ch);
                    install(ch);
                    if toolchain_bin(ch).is_none() {
                        eprintln!(
                            "error: install finished but toolchain '{}' was not found",
                            ch
                        );
                        process::exit(1);
                    }
                }
                let key = cwd_key();
                let mut entries = read_uses();
                entries.retain(|(p, _)| p != &key);
                entries.push((key.clone(), ch.to_string()));
                entries.sort();
                if let Err(e) = write_uses(&entries) {
                    eprintln!("error: could not record the selection: {}", e);
                    process::exit(1);
                }
                println!("Using {} in {} (and below).", ch, key);
            }
            Some(other) => {
                eprintln!(
                    "error: unknown toolchain '{}' (expected 'stable' or 'nightly')",
                    other
                );
                process::exit(1);
            }
        }
    }
}

fn fetch_latest_tag() -> Result<String, String> {
    if which("curl").is_some() {
        let out = std::process::Command::new("curl")
            .args([
                "-fsSLI",
                "-o",
                "/dev/null",
                "-w",
                "%{url_effective}",
                RELEASES_LATEST_URL,
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!("curl exited with {}", out.status));
        }
        let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let tag = url.rsplit('/').next().unwrap_or("").to_string();
        if !looks_like_version_tag(&tag) {
            return Err("no published releases found".to_string());
        }
        return Ok(tag);
    }
    if which("wget").is_some() {
        let out = std::process::Command::new("wget")
            .args([
                "--max-redirect=10",
                "--server-response",
                "--spider",
                RELEASES_LATEST_URL,
            ])
            .output()
            .map_err(|e| e.to_string())?;
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let mut location: Option<String> = None;
        for line in combined.lines() {
            let l = line.trim();
            if let Some(rest) = l.strip_prefix("Location: ") {
                location = Some(rest.split_whitespace().next().unwrap_or("").to_string());
            }
        }
        if let Some(url) = location {
            let tag = url.rsplit('/').next().unwrap_or("").to_string();
            if looks_like_version_tag(&tag) {
                return Ok(tag);
            }
        }
        return Err("no published releases found".to_string());
    }
    Err("neither curl nor wget is available".to_string())
}

fn normalize_tag(tag: &str) -> &str {
    tag.strip_prefix('v').unwrap_or(tag)
}

fn looks_like_version_tag(tag: &str) -> bool {
    let rest = tag.strip_prefix('v').unwrap_or(tag);
    let mut chars = rest.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_digit() || c == '.' || c == '-' || c.is_ascii_alphanumeric())
}

fn which(cmd: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(cmd);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn shell_escape(s: &str) -> String {
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
    {
        s.to_string()
    } else {
        let escaped = s.replace('\'', "'\\''");
        format!("'{}'", escaped)
    }
}

fn print_error(file_path: &str, err: &CanonError) {
    let span = err.span();
    // The span names the file it points into — in a multi-file load
    // that is whichever file was lexed, not the entry. `file_path` is
    // the fallback for a span from no file.
    let path = canon::error::file_path(span.file);
    eprintln!(
        "error[{}:{}:{}]: {}",
        path.as_deref().unwrap_or(file_path),
        span.line,
        span.column,
        err.message()
    );
}
