mod command;

use std::env;
use std::fs;
use std::path::PathBuf;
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

    match args.get(1).map_or("", String::as_str) {
        "lsp" => canon::lsp::run(),
        "upgrade" => cmd_upgrade(&args[2..]),
        "use" => toolchain::cmd_use(&args[2..]),
        "--version" | "-V" => println!("canon {VERSION}"),
        _ => command::conducted(&args[1..]),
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
