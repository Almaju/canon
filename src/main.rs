use canon::ast::{is_test_constructor, is_test_newtype, resolve_new_syntax, Expr, Item};
use canon::checker;
use canon::codegen;
use canon::error::CanonError;
use canon::formatter;
use canon::lexer::Scanner;
use canon::loader::{self, LoadResult};
use canon::parser::Parser;
use std::collections::HashSet;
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
        window(&title, web, server.as_deref());
    }
    let args = toolchain::launch(env::args().collect());

    if args.len() < 2 {
        print_help();
        process::exit(1);
    }

    let cmd = args[1].as_str();
    let rest: Vec<String> = args[2..].to_vec();

    match cmd {
        "run" => cmd_run(&rest),
        "build" => cmd_build(&rest),
        "check" => cmd_check(&rest),
        "doc" => cmd_doc(&rest),
        "test" => cmd_test(&rest),
        "inspect" => cmd_inspect(&rest),
        "bindgen" => cmd_bindgen(&rest),
        "install" => cmd_install(&rest),
        "add" => cmd_add(&rest),
        "publish" => cmd_publish(&rest),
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
    println!("  test <file.can | dir>     Run tests (`X = TestResult` + `Unit => X`). A");
    println!("                            directory runs every `*_test.can` file under it");
    println!("                            in one process, sharing setup across files.");
    println!("  inspect <stage> <file.can> Print an intermediate pipeline stage");
    println!("                              stages: tokens | ast");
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

fn require_file(args: &[String]) -> &str {
    match args.first() {
        Some(f) => f.as_str(),
        None => {
            eprintln!("error: missing input file");
            process::exit(1);
        }
    }
}

fn read_source(file_path: &str) -> String {
    match fs::read_to_string(file_path) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("error: could not read '{}': {}", file_path, err);
            process::exit(1);
        }
    }
}

/// A single buildable compilation target: a package (a directory whose
/// `src/` tree holds the entry file the shape scan selected) or a loose
/// `.can` file in single-file mode.
struct BuildSpec {
    /// Entry `.can` file the loader will read.
    entry: PathBuf,
    /// Where `build/` lives for this target — always the package's own
    /// `build/` (or, for a loose file, a per-stem subdir of the file's
    /// directory).
    output_dir: PathBuf,
    /// Stem used for output artifacts (`<stem>.wasm`, `<stem>.wit`). For a
    /// package it's the directory name; for a loose file it's the file
    /// stem.
    output_stem: String,
    /// Path the user typed (or the workspace member's display path), used
    /// as the context in error messages.
    label: String,
    /// Package name — the package directory's name. Empty for file-mode
    /// targets. Used by `-p <name>` filtering.
    name: String,
}

impl BuildSpec {
    fn entry_str(&self) -> &str {
        self.entry.to_str().unwrap_or(&self.label)
    }
}

/// A fullstack package: a browser frontend (the Elm triple) and an HTTP
/// backend (`Request => Response`) declared in two entry files of one
/// `src/` tree, so the sibling files both reference are the contract
/// between them. `canon run` serves both on one address; `canon build`
/// writes both artifacts into the package's `build/`.
struct FullstackSpec {
    web: BuildSpec,
    server: BuildSpec,
    label: String,
}

/// A resolved compile target.
///
/// `canon run|build|check` accept any of:
///
/// - a **package directory** (one with a `src/` tree of `.can` files;
///   its entry files are discovered by shape, see `scan_src_entries`),
/// - a **single `.can` file** (anonymous single-file package), or
/// - a **workspace directory** (one that is not itself a package but
///   whose immediate subdirectories include packages). Structure is the
///   declaration — there is no manifest or member list.
enum Target {
    /// One package or one loose file.
    Build(BuildSpec),
    /// One fullstack package (web + server entries).
    Fullstack(FullstackSpec),
    /// A workspace and its already-resolved members (sorted
    /// alphabetically by label; never nested workspaces).
    Workspace { members: Vec<Target>, label: String },
}

impl Target {
    /// The package name `-p` matches against. Empty for file-mode
    /// targets and workspaces.
    fn name(&self) -> &str {
        match self {
            Target::Build(spec) => &spec.name,
            Target::Fullstack(fs) => &fs.web.name,
            Target::Workspace { .. } => "",
        }
    }

    /// The display label (the path the user typed, or the member's
    /// path within a workspace).
    fn label(&self) -> &str {
        match self {
            Target::Build(spec) => &spec.label,
            Target::Fullstack(fs) => &fs.label,
            Target::Workspace { label, .. } => label,
        }
    }
}

/// Parsed command-line args for the package-aware commands
/// (`build`/`check`/`run`).
struct ParsedTargetArgs {
    /// First positional argument: a target path. `None` means `.`.
    target_path: Option<String>,
    /// `-p`/`--package` value: select a single member by name within a
    /// workspace target.
    package: Option<String>,
    /// Remaining positional arguments after the target path. Only used
    /// by `canon run` (passed through to the program).
    program_args: Vec<String>,
}

/// Parse a command's args into `(target_path, -p, program_args)`. When
/// `accept_program_args` is `false`, any positional beyond the target
/// path is an error.
fn parse_target_args(args: &[String], accept_program_args: bool) -> ParsedTargetArgs {
    let mut target_path: Option<String> = None;
    let mut package: Option<String> = None;
    let mut program_args: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        match a.as_str() {
            "-p" | "--package" => {
                if i + 1 >= args.len() {
                    eprintln!("error: `{}` requires a package name", a);
                    process::exit(1);
                }
                if package.is_some() {
                    eprintln!("error: `-p` given more than once");
                    process::exit(1);
                }
                package = Some(args[i + 1].clone());
                i += 2;
            }
            other if other.starts_with('-') && other.len() > 1 => {
                eprintln!("error: unknown flag `{}`", other);
                process::exit(1);
            }
            _ => {
                if target_path.is_none() {
                    target_path = Some(a.clone());
                } else if accept_program_args {
                    program_args.push(a.clone());
                } else {
                    eprintln!("error: unexpected argument `{}`", a);
                    process::exit(1);
                }
                i += 1;
            }
        }
    }
    ParsedTargetArgs {
        target_path,
        package,
        program_args,
    }
}

/// Apply `-p <name>` to a resolved target, narrowing a workspace down
/// to a single member. Errors out if `-p` is given for a non-workspace
/// target or if no member matches.
fn apply_package_filter(target: Target, filter: Option<&str>) -> Target {
    let Some(want) = filter else {
        return target;
    };
    match target {
        Target::Build(_) | Target::Fullstack(_) => {
            eprintln!("error: `-p {}` is only valid with a workspace target", want);
            process::exit(1);
        }
        Target::Workspace { members, label } => {
            // A member's name is its directory name.
            let mut matched: Vec<Target> =
                members.into_iter().filter(|m| m.name() == want).collect();
            match matched.len() {
                0 => {
                    eprintln!("error: no member `{}` in workspace `{}`", want, label);
                    process::exit(1);
                }
                1 => matched.remove(0),
                n => {
                    eprintln!(
                        "error: package name `{}` matched {} members of workspace `{}`",
                        want, n, label
                    );
                    process::exit(1);
                }
            }
        }
    }
}

/// Resolve the first positional argument to a `Target`. Defaults to `.`
/// (current directory) when no path is given.
fn resolve_target(path_arg: Option<&str>) -> Target {
    let arg = path_arg.unwrap_or(".");
    let path = Path::new(arg);

    if path.is_dir() {
        resolve_dir_target(path, arg)
    } else if path.is_file() {
        Target::Build(resolve_file_spec(path, arg))
    } else {
        eprintln!("error: `{}` is neither a file nor a directory", arg);
        process::exit(1);
    }
}

fn resolve_dir_target(path: &Path, arg: &str) -> Target {
    if canon::install::has_can_file(&path.join("src")) {
        return resolve_src_target(path, arg);
    }

    // Not a package itself: a directory whose immediate subdirectories
    // include packages is a workspace over them.
    let members = resolve_workspace_members(path, arg);
    if members.is_empty() {
        eprintln!(
            "error: `{}` is not a Canon package (no `src/` tree of `.can` files) \
             and none of its subdirectories is one",
            arg
        );
        eprintln!(
            "hint: a package is a directory with `.can` files under `src/`; \
             pass a `.can` file directly to compile in single-file mode"
        );
        process::exit(1);
    }
    Target::Workspace {
        members,
        label: arg.to_string(),
    }
}

/// The entry files a shape scan found under a package's `src/`, one
/// list per world. See `scan_src_entries`.
struct SrcEntries {
    /// Files declaring a CLI entry (`Unit => Run`).
    cli: Vec<PathBuf>,
    /// Files declaring an HTTP entry (a free `Request => Response`).
    http: Vec<PathBuf>,
    /// Files declaring the web-app triple (view / init / update).
    web: Vec<PathBuf>,
}

/// Discover a package's entry files by **shape** — the filesystem half
/// of the language's entry rule (docs/src/spec/functions.md): nothing is
/// named, so no filename is reserved. Each top-level `src/*.can` is
/// parsed and normalized exactly as the loader would (`resolve_new_syntax`
/// renames a world-shaped CLI entry to `main`, keeps an HTTP entry a free
/// function) and classified by the entry it declares, if any. Web-triple
/// detection unions type aliases across the scanned files first, because
/// the triple's marker newtypes (`Init`/`Update`) may alias to the model
/// through a sibling. A file that fails to parse is a hard error — entry
/// discovery cannot be trusted around it.
fn scan_src_entries(src_dir: &Path, label: &str) -> SrcEntries {
    let mut paths: Vec<PathBuf> = match fs::read_dir(src_dir) {
        Ok(read) => read
            .flatten()
            .map(|d| d.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "can"))
            .collect(),
        Err(e) => {
            eprintln!("error: could not list `{}/src`: {}", label, e);
            process::exit(1);
        }
    };
    paths.sort();

    let mut parsed: Vec<(PathBuf, Vec<Item>)> = Vec::new();
    for path in paths {
        let path_str = path.to_string_lossy().into_owned();
        let source = read_source(&path_str);
        let items = (|| -> Result<Vec<Item>, CanonError> {
            let tokens = Scanner::new(&source).scan_tokens()?;
            let mut module = Parser::new(tokens).parse()?;
            canon::ast::resolve_new_syntax(&mut module);
            Ok(module.items)
        })()
        .unwrap_or_else(|err| {
            print_error(&path_str, &err);
            process::exit(1);
        });
        parsed.push((path, items));
    }

    // Cross-file alias context for web-triple detection.
    let type_defs: Vec<Item> = parsed
        .iter()
        .flat_map(|(_, items)| items.iter().filter(|i| matches!(i, Item::TypeDef(_))))
        .cloned()
        .collect();

    let mut entries = SrcEntries {
        cli: Vec::new(),
        http: Vec::new(),
        web: Vec::new(),
    };
    for (path, items) in &parsed {
        let is_cli = items.iter().any(|item| {
            matches!(item, Item::Function(f) if f.receiver.is_none() && f.name.name == "main")
        });
        if is_cli {
            entries.cli.push(path.clone());
        }
        if has_http_entry(items) {
            entries.http.push(path.clone());
        }
        // The triple must live in one file (its members are entries, not
        // references — nothing would pull them in from a sibling), so
        // probe this file's functions against the unioned aliases.
        let mut probe = type_defs.clone();
        probe.extend(
            items
                .iter()
                .filter(|i| matches!(i, Item::Function(_)))
                .cloned(),
        );
        if canon::ast::has_web_triple(&probe) {
            entries.web.push(path.clone());
        }
    }
    entries
}

/// Resolve a package directory (a `src/` tree of `.can` files) to its
/// target by the entry shapes the scan found: one entry of any world is
/// a plain build; an HTTP entry beside the web triple is a fullstack
/// package; none is a library, entered at its `src/` folder.
fn resolve_src_target(pkg_root: &Path, arg: &str) -> Target {
    classify_src_entries(pkg_root, arg)
        .unwrap_or_else(|| Target::Build(package_spec(pkg_root, pkg_root.join("src"), arg)))
}

/// The classification half of `resolve_src_target`: `None` means the
/// scan found no entry at all — a library directory, which workspace
/// discovery skips. Anything
/// contradictory (two entries of one world, entries of clashing worlds
/// across files) errors here, loudly, with the file list.
fn classify_src_entries(pkg_root: &Path, arg: &str) -> Option<Target> {
    let entries = scan_src_entries(&pkg_root.join("src"), arg);

    // One file wearing two hats (e.g. a CLI entry next to an HTTP
    // handler) is the checker's mixed-worlds error — root the compile
    // there and let the checker say it precisely.
    for (a, b) in [
        (&entries.cli, &entries.http),
        (&entries.cli, &entries.web),
        (&entries.http, &entries.web),
    ] {
        if let Some(path) = a.iter().find(|p| b.contains(p)) {
            return Some(Target::Build(package_spec(pkg_root, path.clone(), arg)));
        }
    }

    match (&entries.cli[..], &entries.http[..], &entries.web[..]) {
        ([entry], [], []) | ([], [entry], []) | ([], [], [entry]) => {
            Some(Target::Build(package_spec(pkg_root, entry.clone(), arg)))
        }
        ([], [server], [web]) => {
            // The web bundle carries the package's name (it *is* the app
            // the browser loads); the server component is named after its
            // own entry file, beside it in `build/`.
            let pkg = package_spec(pkg_root, web.clone(), arg);
            let server_stem = server
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("server")
                .to_string();
            if server_stem == pkg.output_stem {
                eprintln!(
                    "error: the server entry `{}` is named after the package, which is \
                     the web bundle's artifact name — rename the file",
                    server.display()
                );
                process::exit(1);
            }
            let web = BuildSpec {
                label: format!("{} (web)", arg),
                ..pkg
            };
            let server = BuildSpec {
                entry: server.clone(),
                output_dir: web.output_dir.clone(),
                output_stem: server_stem,
                label: format!("{} (server)", arg),
                name: web.name.clone(),
            };
            Some(Target::Fullstack(FullstackSpec {
                web,
                server,
                label: arg.to_string(),
            }))
        }
        ([], [], []) => None,
        _ => {
            eprintln!("error: `{}` declares conflicting entries:", arg);
            for (world, files) in [
                ("CLI", &entries.cli),
                ("HTTP", &entries.http),
                ("web", &entries.web),
            ] {
                for f in files {
                    eprintln!("  {} entry in {}", world, f.display());
                }
            }
            eprintln!(
                "hint: a package declares one entry — or one HTTP entry beside one \
                 web triple for a fullstack app"
            );
            process::exit(1);
        }
    }
}

/// Build a `BuildSpec` for a package directory and the entry file the
/// shape scan selected. The package's name is its directory name and
/// its artifacts land in its own `build/`.
fn package_spec(pkg_root: &Path, entry: PathBuf, label: &str) -> BuildSpec {
    // `.` and `..` have no usable `file_name`; canonicalize to recover
    // the real directory name.
    let name = pkg_root
        .file_name()
        .map(|s| s.to_os_string())
        .or_else(|| {
            pkg_root
                .canonicalize()
                .ok()
                .and_then(|p| p.file_name().map(|s| s.to_os_string()))
        })
        .and_then(|s| s.to_str().map(str::to_string))
        .unwrap_or_else(|| "out".to_string());
    BuildSpec {
        entry,
        output_dir: pkg_root.join("build"),
        output_stem: name.clone(),
        label: label.to_string(),
        name,
    }
}

fn resolve_file_spec(path: &Path, arg: &str) -> BuildSpec {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("canon")
        .to_string();
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    // File mode keeps a per-stem subdir so a directory full of `.can`
    // files (e.g. `tests/runtime/`) doesn't have its artifacts collide.
    let output_dir = dir.join("build").join(&stem);
    BuildSpec {
        entry: path.to_path_buf(),
        output_dir,
        output_stem: stem,
        label: arg.to_string(),
        name: String::new(),
    }
}

/// Discover a workspace's members: every immediate subdirectory of
/// `ws_root` that is a package (has a `src/` tree of `.can` files),
/// resolved to its entry-shaped target. There is no member list to
/// declare — the directory structure is the workspace. Members are
/// returned sorted alphabetically by path; each builds into its own
/// `build/`.
fn resolve_workspace_members(ws_root: &Path, ws_label: &str) -> Vec<Target> {
    let read = match fs::read_dir(ws_root) {
        Ok(r) => r,
        Err(e) => {
            eprintln!(
                "error: could not list `{}` ({}): {}",
                ws_label,
                ws_root.display(),
                e
            );
            process::exit(1);
        }
    };
    let mut paths: Vec<PathBuf> = read
        .flatten()
        .map(|d| d.path())
        .filter(|p| canon::install::has_can_file(&p.join("src")))
        .collect();
    paths.sort();

    paths
        .into_iter()
        .filter_map(|p| {
            let label = p.to_string_lossy().into_owned();
            // `None` is a library directory (a `src/` tree with no
            // entry) — not a workspace member, same as before entry
            // discovery went shape-based.
            classify_src_entries(&p, &label)
        })
        .collect()
}

/// `canon inspect <stage> <file.can>` — print one intermediate pipeline
/// stage to stdout. Replaces the old `tokens` / `ast` / `emit` triple:
/// each command was the same shape (load file, run pipeline up to a
/// point, dump it) so they collapse cleanly into a single verb with a
/// `stage` selector.
fn cmd_inspect(args: &[String]) {
    let mut stage: Option<&str> = None;
    let mut file_path: Option<&str> = None;
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => {
                print_inspect_help();
                return;
            }
            other if other.starts_with('-') => {
                eprintln!("error: unknown inspect flag '{}'", other);
                process::exit(1);
            }
            other if stage.is_none() => stage = Some(other),
            other if file_path.is_none() => file_path = Some(other),
            other => {
                eprintln!("error: unexpected argument '{}'", other);
                process::exit(1);
            }
        }
    }

    let stage = match stage {
        Some(s) => s,
        None => {
            print_inspect_help();
            process::exit(1);
        }
    };
    let file_path = match file_path {
        Some(p) => p,
        None => {
            eprintln!("error: missing <file.can>");
            print_inspect_help();
            process::exit(1);
        }
    };

    match stage {
        "tokens" => inspect_tokens(file_path),
        "ast" => inspect_ast(file_path),
        other => {
            eprintln!(
                "error: unknown stage '{}' (expected `tokens` or `ast`)",
                other
            );
            process::exit(1);
        }
    }
}

fn print_inspect_help() {
    println!("Usage: canon inspect <stage> <file.can>");
    println!();
    println!("  <stage>     One of:");
    println!("                tokens    Lexer output");
    println!("                ast       Parser output (Module debug dump)");
    println!("  <file.can>   Source file to inspect.");
}

fn inspect_tokens(file_path: &str) {
    let source = read_source(file_path);
    let mut scanner = Scanner::new(&source);
    let tokens = match scanner.scan_tokens() {
        Ok(t) => t,
        Err(err) => {
            print_error(file_path, &err);
            process::exit(1);
        }
    };
    for token in &tokens {
        println!(
            "{:>4}:{:<4} {:<20} {:?}",
            token.span.line, token.span.column, token.kind, token.lexeme
        );
    }
}

fn inspect_ast(file_path: &str) {
    let source = read_source(file_path);
    let mut scanner = Scanner::new(&source);
    let tokens = match scanner.scan_tokens() {
        Ok(t) => t,
        Err(err) => {
            print_error(file_path, &err);
            process::exit(1);
        }
    };
    let mut parser = Parser::new(tokens);
    match parser.parse() {
        Ok(module) => println!("{:#?}", module),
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

fn cmd_check(args: &[String]) {
    let mut fix = false;
    let filtered: Vec<String> = args
        .iter()
        .filter(|a| {
            if a.as_str() == "--fix" {
                fix = true;
                false
            } else {
                true
            }
        })
        .cloned()
        .collect();
    let parsed = parse_target_args(&filtered, false);
    let target = resolve_target(parsed.target_path.as_deref());
    let target = apply_package_filter(target, parsed.package.as_deref());
    match target {
        Target::Workspace { members, label } => {
            println!(
                "checking workspace `{}` ({} member(s))",
                label,
                members.len()
            );
            let mut failures = 0usize;
            for member in &members {
                println!("\n-- {} --", member.label());
                if !check_target(member, fix) {
                    failures += 1;
                }
            }
            if failures > 0 {
                eprintln!("\n{}/{} member(s) failed.", failures, members.len());
                process::exit(1);
            }
            println!("\nAll {} member(s) checked clean.", members.len());
        }
        target => {
            if !check_target(&target, fix) {
                process::exit(1);
            }
        }
    }
}

/// Run the checker on one non-workspace target. Returns `true` on
/// success, `false` if any errors were printed.
fn check_target(target: &Target, fix: bool) -> bool {
    match target {
        Target::Build(spec) => check_spec(spec, fix),
        Target::Fullstack(fs) => {
            let web_ok = load_fullstack_entry(&fs.web, true, fix).is_some();
            let server_ok = load_fullstack_entry(&fs.server, false, fix).is_some();
            if web_ok && server_ok {
                println!("All checks passed.");
                true
            } else {
                false
            }
        }
        Target::Workspace { .. } => unreachable!("workspace members are never workspaces"),
    }
}

/// Run the checker on one buildable target. Returns `true` on success,
/// `false` if any errors were printed.
///
/// With `fix`, every mechanically fixable error is repaired in place
/// before checking: the loaded sources are rewritten to canonical form
/// (which also resolves sort-order violations — the formatter sorts),
/// and the target is re-loaded so the checker sees what's now on disk.
/// Whatever the fixer can't repair is then reported as usual.
fn check_spec(spec: &BuildSpec, fix: bool) -> bool {
    // A package's `*_test.can` files are unreachable from its entry, so
    // the entry pass never sees them. They get their own — `canon test`
    // enforces canonical form on exactly these files, and `--fix` is the
    // command that is supposed to produce it.
    let mut ok = check_file(spec.entry_str(), fix);
    for test in package_test_files(spec) {
        ok &= check_file(&test, fix);
    }
    if ok {
        println!("All checks passed.");
    }
    ok
}

/// Load one `.can` entry, repair it in place if `fix`, and check it.
/// Prints any diagnostics; returns `true` when clean.
fn check_file(path: &str, fix: bool) -> bool {
    let Some(mut loaded) = load_or_print(path) else {
        return false;
    };
    if fix && apply_fixes(&loaded) {
        let Some(reloaded) = load_or_print(path) else {
            return false;
        };
        loaded = reloaded;
    }
    let errors = checker::check_loaded(&loaded);
    if errors.is_empty() {
        return true;
    }
    for err in &errors {
        print_error(path, err);
    }
    eprintln!("{} error(s) found.", errors.len());
    false
}

/// Every `*_test.can` beside a package's entry file. Empty for a loose
/// file target: `canon check foo.can` checks the file it was handed.
fn package_test_files(spec: &BuildSpec) -> Vec<String> {
    if spec.name.is_empty() {
        return Vec::new();
    }
    let Some(dir) = spec.entry.parent() else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<String> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.ends_with("_test.can"))
        })
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

/// Load + check one fullstack entry, then confirm the *loaded* module
/// still declares the world the shape scan saw in the file — the full
/// load pulls in references and the stdlib, and codegen dispatches on
/// the loaded module's shape, so this re-check is what guarantees the
/// two artifacts really are one web bundle and one HTTP component.
fn load_fullstack_entry(spec: &BuildSpec, want_web: bool, fix: bool) -> Option<LoadResult> {
    let mut loaded = load_or_print(spec.entry_str())?;
    if fix && apply_fixes(&loaded) {
        loaded = load_or_print(spec.entry_str())?;
    }
    let errors = checker::check_loaded(&loaded);
    if !errors.is_empty() {
        for err in &errors {
            print_error(spec.entry_str(), err);
        }
        eprintln!("{} error(s) found.", errors.len());
        return None;
    }
    let ok = if want_web {
        canon::ast::find_web_entry(&loaded.module.items).is_some()
    } else {
        has_http_entry(&loaded.module.items)
    };
    if !ok {
        let want = if want_web {
            "the web-app triple (a `Model => Html` view with its `Unit => Init` and \
             `Model * Msg => Model` constructors)"
        } else {
            "the HTTP entry (`Request => Response`)"
        };
        eprintln!(
            "error: `{}` must define {} — the fullstack pair is one of each",
            spec.entry_str(),
            want
        );
        return None;
    }
    Some(loaded)
}

/// Whether the items declare an HTTP entry (a free function returning
/// `Response`, per the entry-point rule in docs/src/spec/functions.md).
fn has_http_entry(items: &[Item]) -> bool {
    items.iter().any(|item| match item {
        Item::Function(func) => {
            func.receiver.is_none()
                && canon::ast::entry_world_of(&func.return_ty) == Some(canon::ast::EntryWorld::Http)
        }
        _ => false,
    })
}

fn cmd_build(args: &[String]) {
    let parsed = parse_target_args(args, false);
    let target = resolve_target(parsed.target_path.as_deref());
    let target = apply_package_filter(target, parsed.package.as_deref());
    match target {
        Target::Workspace { members, label } => {
            println!(
                "building workspace `{}` ({} member(s))",
                label,
                members.len()
            );
            let mut failures = 0usize;
            for member in &members {
                println!("\n-- {} --", member.label());
                if !build_target(member) {
                    failures += 1;
                }
            }
            if failures > 0 {
                eprintln!("\n{}/{} member(s) failed.", failures, members.len());
                process::exit(1);
            }
            println!("\nAll {} member(s) built successfully.", members.len());
        }
        target => {
            if !build_target(&target) {
                process::exit(1);
            }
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

    let build = |name: &str, pkg: &Path| match canon::doc::build(name, &pkg.join("src")) {
        Ok(api) => api,
        Err((file, err)) => {
            print_error(&file.to_string_lossy(), &err);
            process::exit(1);
        }
    };
    let report = |api: &canon::doc::Api, pages: usize, out: &Path| {
        println!(
            "{}: {} pages ({} types, {} modules) -> {}",
            api.package,
            pages,
            api.type_names().count(),
            api.modules.len(),
            out.display()
        )
    };
    let out_dir = path.join("build").join("doc");

    if canon::install::has_can_file(&path.join("src")) {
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
                println!(
                    "{}: {} types, {} modules",
                    api.package,
                    api.type_names().count(),
                    api.modules.len()
                );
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

/// `canon publish <oci-ref> [target] [-p name]` — build the target, then
/// hand its component to `wkg oci push`. The compiler owns no registry
/// client: wkg (wasm-pkg-tools) is the ecosystem's publisher, and the
/// shell-out keeps it that way.
fn cmd_publish(args: &[String]) {
    let Some(reference) = args.first().filter(|a| !a.starts_with('-')).cloned() else {
        eprintln!("Usage: canon publish <oci-ref> [target] [-p name]");
        eprintln!("       e.g. canon publish ghcr.io/you/my-lib:1.0.0 my-lib");
        process::exit(1);
    };
    let Some(wkg) = which("wkg") else {
        eprintln!(
            "error: `canon publish` shells out to `wkg` (wasm-pkg-tools), which is not on PATH."
        );
        eprintln!("       Install it with `cargo install wkg`, or download a release binary:");
        eprintln!("       https://github.com/bytecodealliance/wasm-pkg-tools/releases");
        process::exit(1);
    };
    let parsed = parse_target_args(&args[1..], false);
    let target = resolve_target(parsed.target_path.as_deref());
    let target = apply_package_filter(target, parsed.package.as_deref());
    let spec = match &target {
        Target::Build(spec) => spec,
        Target::Workspace { .. } => {
            eprintln!("error: publish one package at a time — pass its directory, or `-p <name>`");
            process::exit(1);
        }
        Target::Fullstack(_) => {
            eprintln!(
                "error: a fullstack package builds two components; publish is one component \
                 per reference — build and push each entry separately"
            );
            process::exit(1);
        }
    };
    if !build_target(&target) {
        process::exit(1);
    }
    let wasm_path = spec.output_dir.join(format!("{}.wasm", spec.output_stem));
    if !wasm_path.is_file() {
        eprintln!(
            "error: `{}` builds a browser bundle, not a lone component — nothing to publish",
            spec.label
        );
        process::exit(1);
    }
    match process::Command::new(&wkg)
        .args(["oci", "push", &reference])
        .arg(&wasm_path)
        .status()
    {
        Ok(status) if status.success() => {
            println!("Published {} to {}", wasm_path.display(), reference);
        }
        Ok(status) => process::exit(status.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("error: failed to run `wkg`: {}", e);
            process::exit(1);
        }
    }
}

/// Compile one non-workspace target to its artifacts. Returns `true` on
/// success, `false` if the checker or filesystem errored.
fn build_target(target: &Target) -> bool {
    match target {
        Target::Build(spec) => build_spec(spec),
        Target::Fullstack(fs) => {
            load_fullstack_entry(&fs.web, true, false)
                .is_some_and(|web| build_loaded(&fs.web, &web))
                && load_fullstack_entry(&fs.server, false, false)
                    .is_some_and(|server| build_loaded(&fs.server, &server))
        }
        Target::Workspace { .. } => unreachable!("workspace members are never workspaces"),
    }
}

/// Compile one buildable target to `<output_dir>/<stem>.{wasm,wit}`.
/// Returns `true` on success, `false` if the checker or filesystem errored.
fn build_spec(spec: &BuildSpec) -> bool {
    let Some(loaded) = load_or_print(spec.entry_str()) else {
        return false;
    };
    let errors = checker::check_loaded(&loaded);
    if !errors.is_empty() {
        for err in &errors {
            print_error(spec.entry_str(), err);
        }
        eprintln!("{} error(s) found.", errors.len());
        return false;
    }
    build_loaded(spec, &loaded)
}

/// The module codegen compiles: the loaded program narrowed to what the
/// entry can reach, so the import block is the program's real
/// dependencies rather than every binding its files happened to declare.
fn codegen_module(loaded: &LoadResult) -> canon::ast::Module {
    checker::prune_to_reachable(&loaded.module, loaded.entry_items_start)
}

/// What `loaded`, entered at `entry`, compiles to — by `canonc`, or the
/// reference generator where `canonc` refuses it: a component with the
/// components its project ships linked in (`compose::plug`), or a web
/// app's core module. `None` once a link failure is reported.
fn compile(entry: &str, loaded: &LoadResult) -> Option<Vec<u8>> {
    let module = codegen_module(loaded);
    let bytes = if loaded.library {
        let package = Path::new(entry)
            .canonicalize()
            .ok()
            .and_then(|src| Some(src.parent()?.file_name()?.to_str()?.to_string()))
            .unwrap_or_default();
        // Pruning keeps every item of the library's own files, which
        // close the module.
        let roots = module.items.len() - (loaded.module.items.len() - loaded.entry_items_start);
        match codegen::generate_library(&module, roots, &package) {
            Ok((bytes, skipped)) => {
                for why in skipped {
                    eprintln!("note: not exported: {why}");
                }
                bytes
            }
            Err(e) => {
                eprintln!("error: {e}");
                return None;
            }
        }
    } else {
        codegen::canonc::generate(loaded).unwrap_or_else(|| codegen::generate(&module))
    };
    let root = canon::install::find_project_root(Path::new(entry));
    match root {
        Some(root) if canon::ast::find_web_entry(&loaded.module.items).is_none() => {
            canon::compose::plug(bytes, &root)
                .map_err(|e| eprintln!("error: {e}"))
                .ok()
        }
        _ => Some(bytes),
    }
}

/// Writes an already-checked target's artifacts — the tail of
/// `build_spec`, shared with the fullstack build (which checks entry
/// shapes itself before writing).
fn build_loaded(spec: &BuildSpec, loaded: &LoadResult) -> bool {
    let Some(component_bytes) = compile(spec.entry_str(), loaded) else {
        return false;
    };

    // Web apps get the three-file bundle instead of a `.wasm` + `.wit`
    // pair — the output is a directory you can serve as-is (or open
    // via `canon run`, which serves it for you).
    if canon::ast::find_web_entry(&loaded.module.items).is_some() {
        if let Err(e) =
            canon::webhost::write_bundle(&spec.output_dir, &spec.output_stem, &component_bytes)
        {
            eprintln!("error: {e}");
            return false;
        }
        println!(
            "Compiled to: {}",
            spec.output_dir
                .join(format!("{}.wasm", spec.output_stem))
                .display()
        );
        println!(
            "Web bundle : {} (index.html + canon-web.js; serve the directory, or `canon run`)",
            spec.output_dir.display()
        );
        // The desktop app: a copy of `canon` named after the package,
        // which shows the bundle beside it through the `canon-window`
        // beside it (absent where this toolchain ships none).
        let Ok(canon) = env::current_exe() else {
            return true;
        };
        let window = format!("canon-window{}", env::consts::EXE_SUFFIX);
        let app = format!("{}{}", spec.output_stem, env::consts::EXE_SUFFIX);
        for (from, to) in [
            (canon.clone(), app.as_str()),
            (canon.with_file_name(&window), &window),
        ] {
            if !from.is_file() {
                continue;
            }
            if let Err(e) = fs::copy(&from, spec.output_dir.join(to)) {
                eprintln!("error: {}: {e}", spec.output_dir.join(to).display());
                return false;
            }
        }
        println!("Desktop app: {}", spec.output_dir.join(app).display());
        return true;
    }

    let wit_text = codegen::generate_wit(&component_bytes);
    let wasm_path = spec.output_dir.join(format!("{}.wasm", spec.output_stem));
    let wit_path = spec.output_dir.join(format!("{}.wit", spec.output_stem));
    if let Err(e) = fs::create_dir_all(&spec.output_dir) {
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

/// `canon test <file.can>` — discover and run every test declared in the
/// entry file.
///
/// Test files look like normal Canon modules. A test is a **result
/// newtype of `TestResult`** together with its nullary constructor — the
/// name is a type name (checked, sorted, resolvable) and the arrow stays
/// anonymous, like every other constructor in the language:
///
/// ```text
/// SumAddsOperands = TestResult
///
/// Unit => SumAddsOperands {
///     1 -> Sum(2) -> Eq(3) -> TestResult
/// }
/// ```
///
/// We load the module via the regular loader (referencing `TestResult`
/// pulls in the `TestResult` constructor), collect
/// every entry-file newtype `X = TestResult` that has a nullary `Unit => X`
/// constructor, then synthesise a `main` that dispatches each test result
/// to a pass/fail line. The synthesised `main` is parsed from a generated
/// source string and appended to the module before checking, so it travels
/// through the existing checker / codegen / runtime pipeline unchanged.
fn cmd_test(args: &[String]) {
    let target = require_file(args);

    // A directory argument runs every `*_test.can` file underneath it in
    // one process, sharing the stdlib parse, the wasmtime engine, and the
    // tokio runtime across files. A file argument keeps the original
    // single-file behaviour.
    if Path::new(target).is_dir() {
        cmd_test_dir(target);
        return;
    }

    let Some((count, component_bytes)) = compile_test_file(target) else {
        process::exit(1);
    };
    println!("running {} test(s) from {}", count, target);
    canon::runtime::run_component(&component_bytes, &[]);
}

/// Discover every `*_test.can` file under `dir`, compile each to a
/// component, then run them all on one shared engine + runtime. The
/// stdlib is parsed once per file (loader-level memoisation) instead of
/// once per process, and the runtime/engine/linker are built once
/// instead of once per file — the two costs that dominated the old
/// process-per-file harness. Exits 1 if any file fails to compile or
/// reports a failing test.
fn cmd_test_dir(dir: &str) {
    let mut files: Vec<PathBuf> = match fs::read_dir(dir) {
        Ok(entries) => entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.ends_with("_test.can"))
            })
            .collect(),
        Err(err) => {
            eprintln!("error: could not read `{}`: {}", dir, err);
            process::exit(1);
        }
    };
    files.sort();

    if files.is_empty() {
        eprintln!(
            "error: no `*_test.can` files found under `{}`: a test file ends in `_test.can`",
            dir
        );
        process::exit(1);
    }

    let mut components: Vec<(String, Vec<u8>)> = Vec::new();
    let mut compile_failures = 0usize;
    for file in &files {
        let path = file.to_string_lossy();
        match compile_test_file(&path) {
            Some((count, bytes)) => {
                components.push((format!("running {} test(s) from {}", count, path), bytes));
            }
            None => compile_failures += 1,
        }
    }

    let run_failures = if components.is_empty() {
        0
    } else {
        canon::runtime::run_components(&components)
    };

    let clean = components.len() - run_failures;
    println!(
        "\n{} test file(s): {} clean, {} with failures",
        files.len(),
        clean,
        run_failures + compile_failures
    );
    if compile_failures > 0 || run_failures > 0 {
        process::exit(1);
    }
}

/// Load, check, and codegen one `*_test.can` file into a runnable
/// component, returning `(test count, component bytes)` — or `None`
/// after printing diagnostics. Shared by single-file `canon test <file>`
/// and the `canon test <dir>` batch runner, which is why load failures
/// print and return rather than exiting: one bad file in a directory
/// shouldn't abort the rest.
fn compile_test_file(file_path: &str) -> Option<(usize, Vec<u8>)> {
    let mut loaded = load_or_print(file_path)?;

    // Reject test files that try to define their own `main` — we synthesise it.
    if let Some(idx) = loaded.module.items[loaded.entry_items_start..]
        .iter()
        .position(|item| matches!(item, Item::Function(f) if f.name.name == "main"))
    {
        let item = &loaded.module.items[loaded.entry_items_start + idx];
        if let Item::Function(f) = item {
            eprintln!(
                "error[{}:{}:{}]: test files must not define `main`: `canon test` synthesises one",
                file_path, f.span.line, f.span.column
            );
        }
        return None;
    }

    let test_types: HashSet<String> = loaded.module.items[loaded.entry_items_start..]
        .iter()
        .filter_map(|item| match item {
            Item::TypeDef(t) if is_test_newtype(t) => Some(t.name.name.clone()),
            _ => None,
        })
        .collect();
    let capabilities = checker::capabilities(&loaded.module.items);
    let tests: Vec<(String, Vec<String>)> = loaded.module.items[loaded.entry_items_start..]
        .iter()
        .filter_map(|item| match item {
            Item::Function(f) if is_test_constructor(f, &test_types, &capabilities) => Some((
                f.receiver
                    .as_ref()
                    .expect("Self ctor has receiver")
                    .name
                    .clone(),
                f.params
                    .iter()
                    .filter_map(|p| p.ty.simple_name())
                    .map(str::to_string)
                    .collect(),
            )),
            _ => None,
        })
        .collect();

    // Each equation is numbered (`=1`, `=2`, …) so the harness can call
    // it, and labelled with what it says.
    let mut equations: Vec<String> = Vec::new();
    for item in &mut loaded.module.items[loaded.entry_items_start..] {
        let Item::Function(f) = item else { continue };
        if f.sides().is_none() {
            continue;
        }
        let Some(text) = loaded.texts.get(&f.span.file) else {
            continue;
        };
        equations.push(format!(
            "{} = {}",
            text[f.span.start..f.name.span.start].trim(),
            text[f.name.span.end..f.span.end].trim()
        ));
        f.name.name = format!("{}{}", canon::ast::EQUATION, equations.len());
    }

    if tests.is_empty() && equations.is_empty() {
        eprintln!(
            "error: no tests found in `{}`: write an equation (`Uppercase(\"GoodBye\") = \"GOODBYE\"`)",
            file_path
        );
        return None;
    }

    // Synthesise a `main` that runs each test, parse it, and splice the
    // resulting items into the loaded module. Parsing the synthesised
    // source (rather than building AST by hand) keeps this code small
    // and means the runtime sees ordinary Canon expressions.
    //
    // The harness also needs `wasi:cli/exit#exit-with-code` so a
    // failing run terminates the process with exit code 1. The binding
    // is synthesised as source too and inserted into the *import
    // region* of the module (before `entry_items_start`), where the
    // alphabetical-ordering rule doesn't apply to it.
    let exit_binding = "ExitWithCode = Unit\n\nInt => ExitWithCode {\n    \"exit-with-code\"\n}\n";
    let mut exit_items = match parse_binding(exit_binding) {
        Ok(items) => items,
        Err(err) => {
            eprintln!(
                "internal error: synthesised exit binding failed to parse: {}",
                err.message()
            );
            return None;
        }
    };
    canon::loader::apply_bindings(&mut exit_items, Some("wasi:cli/exit@0.3.3"));
    for item in exit_items.into_iter().rev() {
        loaded.module.items.insert(0, item);
        loaded.entry_items_start += 1;
    }

    let synthesised = synthesise_test_main(&tests, &equations);
    let mut synth_items = match parse_synthesised(&synthesised) {
        Ok(items) => items,
        Err(err) => {
            eprintln!(
                "internal error: synthesised test harness failed to parse: {}",
                err.message()
            );
            eprintln!("---\n{}\n---", synthesised);
            return None;
        }
    };
    // The harness main is the compiler's own, not user source — mark it
    // anonymous so the checker's "entries are anonymous" rule sees it
    // exactly like a user-written `Unit => Run { … }`.
    for item in &mut synth_items {
        if let Item::Function(f) = item {
            if f.name.name == "main" {
                f.anonymous = true;
                f.body.exprs.iter_mut().for_each(call_equations);
            }
        }
    }
    loaded.module.items.extend(synth_items);

    let errors = checker::check_loaded(&loaded);
    if !errors.is_empty() {
        for err in &errors {
            print_error(file_path, err);
        }
        eprintln!("\n{} error(s) found.", errors.len());
        return None;
    }

    Some((tests.len() + equations.len(), compile(file_path, &loaded)?))
}

fn synthesise_test_main(tests: &[(String, Vec<String>)], equations: &[String]) -> String {
    // ASCII markers keep the generated source clean of multi-byte escapes.
    //
    // The harness receives every capability a test takes, like any entry
    // (`MonotonicClock => Unit`), and hands each test its own. Each test's
    // result is dispatched on: the `Err` arm prints a
    // `[FAIL] testName: message` line (the assertion message is the
    // `String` payload of `TestResult = Result<Unit, String>`) and
    // yields 1; the `Ok` arm prints `[ ok ] testName` and yields 0. The per-test values are
    // summed with `.add` and the total failure count drives
    // `exit-with-code`: any failure exits 1, all-pass exits 0.
    let probes = tests.iter().map(|(name, caps)| {
        format!(
            "{name}({}) -> (\n        * Err<String> => Int {{ \"[FAIL] {name}: \".concat(String).print(Unit) 1 }}\n        * Ok<Unit> => Int {{ \"[ ok ] {name}\".print(Unit) 0 }}\n    )",
            caps.join(" * ")
        )
    });
    //
    // An equation is dispatched on its comparison: `Equation1()` is
    // where the harness calls the equation numbered `=1`.
    let checks = equations.iter().enumerate().map(|(i, label)| {
        let label: String = label
            .chars()
            .flat_map(|c| match c {
                '"' => vec!['\\', '"'],
                '\\' => vec!['\\', '\\'],
                '\n' => vec!['\\', 'n'],
                c => vec![c],
            })
            .collect();
        format!(
            "Equation{}() -> (\n        * False => Int {{ \"[FAIL] {label}\".print(Unit) 1 }}\n        * True => Int {{ \"[ ok ] {label}\".print(Unit) 0 }}\n    )",
            i + 1
        )
    });
    let received: std::collections::BTreeSet<&str> = tests
        .iter()
        .flat_map(|(_, caps)| caps.iter().map(String::as_str))
        .collect();
    let mut src = if received.is_empty() {
        String::from("main = () => Unit {\n    ")
    } else {
        format!(
            "({}) => Unit {{\n    ",
            received.into_iter().collect::<Vec<_>>().join(" * ")
        )
    };
    for (i, probe) in probes.chain(checks).enumerate() {
        if i > 0 {
            src.push_str(".add(");
        }
        src.push_str(&probe);
        if i > 0 {
            src.push(')');
        }
    }
    src.push_str(".eq(0) -> (\n");
    src.push_str("        * False => Unit { ExitWithCode(1) }\n");
    src.push_str("        * True => Unit { ExitWithCode(0) }\n");
    src.push_str("    )\n");
    src.push_str("}\n");
    src
}

/// Points each `EquationN()` of the harness at the equation numbered
/// `=N`, a name no source can spell.
fn call_equations(expr: &mut Expr) {
    match expr {
        Expr::Constructor { name, .. } => {
            if let Some(n) = name.name.strip_prefix("Equation") {
                name.name = format!("{}{n}", canon::ast::EQUATION);
            }
        }
        Expr::MethodCall { receiver, args, .. } => {
            call_equations(receiver);
            args.iter_mut().for_each(call_equations);
        }
        Expr::Match { scrutinee, .. } => call_equations(scrutinee),
        _ => {}
    }
}

fn parse_synthesised(source: &str) -> Result<Vec<Item>, CanonError> {
    let mut scanner = Scanner::new(source);
    let tokens = scanner.scan_tokens()?;
    let mut parser = Parser::new(tokens);
    let mut module = parser.parse()?;
    resolve_new_syntax(&mut module);
    Ok(module.items)
}

/// Parse a synthesised *binding* source without `resolve_new_syntax`:
/// as in the loader pipeline, `apply_bindings` must see the raw
/// anonymous constructor to lift its string-anchored WIT fragment (and
/// leaves it fully normalised, so no later resolution pass is needed).
fn parse_binding(source: &str) -> Result<Vec<Item>, CanonError> {
    let mut scanner = Scanner::new(source);
    let tokens = scanner.scan_tokens()?;
    let mut parser = Parser::new(tokens);
    Ok(parser.parse()?.items)
}

/// `canon run [target] [-p name] [--addr <ip:port>] [args...]`
///
/// Compiles the target Canon package or file (a `.wasm` is already
/// compiled, see `run_built`), then either:
///
///   * runs it as a `wasi:cli/command` (the default), forwarding any
///     trailing arguments as program arguments;
///   * serves it over HTTP when the entry is served rather than run —
///     a `wasi:http/service` handler, a web-app bundle, or a fullstack
///     package (both at once, on one address). `--addr` overrides the
///     default `127.0.0.1:8080`.
fn cmd_run(args: &[String]) {
    // Peel off `--addr <ip:port>` (or `--addr=<ip:port>`) before the
    // rest of the arg parser, which expects `-p name`, a target path,
    // and then program args after `--`. `--addr` is a *runner* flag,
    // not a program arg, so it has to come out first.
    let mut addr: Option<String> = None;
    let mut filtered: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--addr" => {
                if i + 1 >= args.len() {
                    eprintln!("error: `--addr` requires an `ip:port` argument");
                    process::exit(1);
                }
                addr = Some(args[i + 1].clone());
                i += 2;
            }
            other if other.starts_with("--addr=") => {
                addr = Some(other["--addr=".len()..].to_string());
                i += 1;
            }
            _ => {
                filtered.push(args[i].clone());
                i += 1;
            }
        }
    }

    // Program args are only meaningful for command-style runs. In HTTP
    // mode there's no `argv` to thread — the guest is invoked per
    // request, not once at startup.
    let allow_program_args = addr.is_none();
    let parsed = parse_target_args(&filtered, allow_program_args);
    if let Some(wasm) = parsed
        .target_path
        .as_deref()
        .filter(|t| t.ends_with(".wasm"))
    {
        run_built(wasm, addr.as_deref(), &parsed.program_args);
    }
    let target = resolve_target(parsed.target_path.as_deref());
    let target = apply_package_filter(target, parsed.package.as_deref());
    let program_args: Vec<&str> = parsed.program_args.iter().map(|s| s.as_str()).collect();
    let spec = match target {
        Target::Build(spec) => spec,
        Target::Fullstack(fs) => run_fullstack(&fs, addr.as_deref(), &parsed.program_args),
        Target::Workspace { label, members, .. } => {
            eprintln!(
                "error: `canon run` on workspace `{}` is ambiguous: pick a member",
                label
            );
            if !members.is_empty() {
                eprintln!("hint: try one of:");
                for m in &members {
                    eprintln!("  canon run {}", m.label());
                }
            }
            process::exit(1);
        }
    };
    if spec.entry.is_dir() {
        eprintln!(
            "error: `{}` is a library: it has no entry to run. `canon build` makes it a \
             component exporting its constructors",
            spec.label
        );
        process::exit(1);
    }
    let loaded = load_or_exit(spec.entry_str());
    let errors = checker::check_loaded(&loaded);
    if !errors.is_empty() {
        for err in &errors {
            print_error(spec.entry_str(), err);
        }
        eprintln!("\n{} error(s) found.", errors.len());
        process::exit(1);
    }
    let Some(component_bytes) = compile(spec.entry_str(), &loaded) else {
        process::exit(1);
    };

    // Web-app programs (the `init`/`update`/`view` triple, see
    // the web target, docs/src/reference/web-target.md) compile to a browser-run core module — nothing
    // for the embedded wasmtime to execute. Serve the three-file
    // bundle over HTTP instead so the browser can load it.
    if canon::ast::find_web_entry(&loaded.module.items).is_some() {
        let Some(raw) = &addr else {
            let assets = canon::webhost::WebAssets::new(&spec.output_stem, component_bytes)
                .with_dir(&spec.output_dir);
            window(&spec.output_stem, assets, None);
        };
        let bind_addr: std::net::SocketAddr = raw.parse().unwrap_or_else(|e| {
            eprintln!("error: invalid `--addr` value `{}`: {}", raw, e);
            process::exit(1);
        });
        canon::webhost::serve_bundle(
            bind_addr,
            &spec.output_stem,
            component_bytes,
            &spec.output_dir,
        );
    }

    // HTTP-entry programs (a free `(Request) -> Response` function)
    // compile to a `wasi:http/service` component — there is no
    // `wasi:cli/run` to invoke. Serve them instead: on `--addr` when
    // given, else on a default local address so plain `canon run`
    // does the obvious thing.
    let is_http = has_http_entry(&loaded.module.items);

    match addr {
        Some(raw) => {
            let bind_addr: std::net::SocketAddr = raw.parse().unwrap_or_else(|e| {
                eprintln!("error: invalid `--addr` value `{}`: {}", raw, e);
                process::exit(1);
            });
            canon::runtime::serve_component(&component_bytes, bind_addr, None);
        }
        None if is_http => {
            let bind_addr: std::net::SocketAddr = "127.0.0.1:8080".parse().expect("static addr");
            eprintln!("HTTP handler detected: serving on http://{bind_addr} (override with `canon run … --addr <ip:port>`)");
            canon::runtime::serve_component(&component_bytes, bind_addr, None);
        }
        None => {
            canon::runtime::run_component(&component_bytes, &program_args);
        }
    }
}

/// `canon run` on a component already built (`canon build`'s `.wasm`):
/// nothing to compile, so a program run many times compiles once. It
/// runs as a command, or serves on `--addr`.
fn run_built(wasm: &str, addr: Option<&str>, program_args: &[String]) -> ! {
    let bytes = fs::read(wasm).unwrap_or_else(|e| {
        eprintln!("error: cannot read `{wasm}`: {e}");
        process::exit(1);
    });
    match addr {
        Some(raw) => {
            let bind_addr: std::net::SocketAddr = raw.parse().unwrap_or_else(|e| {
                eprintln!("error: invalid `--addr` value `{}`: {}", raw, e);
                process::exit(1);
            });
            canon::runtime::serve_component(&bytes, bind_addr, None);
        }
        None => {
            let args: Vec<&str> = program_args.iter().map(|s| s.as_str()).collect();
            canon::runtime::run_component(&bytes, &args);
        }
    }
    process::exit(0)
}

/// `canon run` on a fullstack package: compile both entries, then serve
/// them from one process on one address. The web bundle answers its own
/// four paths from memory; every other request dispatches to the server
/// component — frontend and backend share an origin, so the frontend's
/// `data-fetch` URLs are relative and no CORS headers are needed.
fn run_fullstack(fs: &FullstackSpec, addr: Option<&str>, program_args: &[String]) -> ! {
    if let Some(arg) = program_args.first() {
        eprintln!(
            "error: unexpected argument `{}`: a fullstack app takes no program arguments",
            arg
        );
        process::exit(1);
    }
    let Some(web) = load_fullstack_entry(&fs.web, true, false) else {
        process::exit(1);
    };
    let Some(server) = load_fullstack_entry(&fs.server, false, false) else {
        process::exit(1);
    };
    let web_bytes =
        codegen::canonc::generate(&web).unwrap_or_else(|| codegen::generate(&codegen_module(&web)));
    let Some(server_bytes) = compile(fs.server.entry_str(), &server) else {
        process::exit(1);
    };
    let assets = canon::webhost::WebAssets::new(&fs.web.output_stem, web_bytes);
    let Some(raw) = addr else {
        window(&fs.label, assets, Some(&server_bytes));
    };
    let bind_addr: std::net::SocketAddr = raw.parse().unwrap_or_else(|e| {
        eprintln!("error: invalid `--addr` value `{}`: {}", raw, e);
        process::exit(1);
    });
    canon::runtime::serve_component(&server_bytes, bind_addr, Some(assets));
    process::exit(0);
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

/// Run a web or fullstack package as a desktop app, in its own window.
fn window(title: &str, web: canon::webhost::WebAssets, server: Option<&[u8]>) -> ! {
    let app = canon::runtime::App::new(web, server).unwrap_or_else(|e| {
        eprintln!("error: {e:?}");
        process::exit(1);
    });
    canon::window::open(title, app)
}

fn load_or_exit(file_path: &str) -> LoadResult {
    match load_or_print(file_path) {
        Some(r) => r,
        None => process::exit(1),
    }
}

/// Like `load_or_exit`, but prints the error and returns `None` rather
/// than exiting. Used by workspace iteration so one member's load failure
/// doesn't terminate the whole run.
fn load_or_print(file_path: &str) -> Option<LoadResult> {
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
    match loader::load_module(Path::new(file_path)) {
        Ok(r) => Some(r),
        Err(err) => {
            print_error(file_path, &err);
            None
        }
    }
}

/// Run `install::ensure_installed` for the project the given path lives
/// in. Returns `true` on success (including the no-project and
/// up-to-date cases); `false` if install was needed and failed. When an
/// install was actually run we print a brief note to stderr so the user
/// knows what happened.
fn auto_install(file_path: &str) -> bool {
    match canon::install::ensure_installed(Path::new(file_path)) {
        Ok(canon::install::EnsureOutcome::NoProject) => true,
        Ok(canon::install::EnsureOutcome::UpToDate) => true,
        Ok(canon::install::EnsureOutcome::Installed(outcome)) => {
            if !outcome.written.is_empty() {
                eprintln!("installed {} binding file(s)", outcome.written.len());
            }
            for note in &outcome.skipped {
                eprintln!("skipped: {}", note);
            }
            true
        }
        Err(err) => {
            eprintln!("error: install failed: {}", err);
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
    for src in &loaded.local_sources {
        if src.path.extension().and_then(|e| e.to_str()) == Some("md") {
            continue;
        }
        let Ok(canonical) = formatter::format_with_imports(&src.source, &src.imports) else {
            continue;
        };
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
