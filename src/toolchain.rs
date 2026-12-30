//! Toolchain management, canon-style: two concepts, nothing else.
//!
//! One installation holds both channels under `<install>/toolchains/<name>/`,
//! and the on-PATH `<install>/bin/canon` is a thin launcher that resolves the
//! active toolchain and execs it.
//!
//! 1. `canon use [stable|nightly]` — scoped by where you run it: records
//!    "this directory and below use X" in a central registry (nothing in the
//!    project). Run it at `~` and it is your global default. Using a channel
//!    that isn't installed installs it first.
//! 2. `canon stable <cmd>` / `canon nightly <cmd>` — one-shot: the first word
//!    picks the toolchain, like a dispatch arm.
//!
//! Resolution: explicit channel word → `CANON_TOOLCHAIN` env (CI escape
//! hatch) → nearest `use` ancestor → `stable`. When the fallback lands on a
//! channel that isn't installed, the sole installed toolchain (or the
//! launcher binary itself) runs instead — there is no separate "default"
//! state to configure.

use crate::command::which;
use canon::reading::sheets;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;

const INSTALL_URL: &str = "https://raw.githubusercontent.com/almaju/canon/main/install.sh";
const RELEASES_LATEST_URL: &str = "https://github.com/almaju/canon/releases/latest";
const STABLE: &str = "stable";
const NIGHTLY: &str = "nightly";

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

/// In sheets: the active toolchain, where the choice comes from, the folder a
/// choice made here is kept for, the toolchain `canon upgrade` renews, the
/// version running, then the toolchains installed.
pub fn told() -> String {
    let (active, source) = resolve(None);
    let origin = match source {
        Source::Word | Source::Fallback => String::new(),
        Source::Env => "CANON_TOOLCHAIN".to_string(),
        Source::Use(path) => format!("canon use in {path}"),
    };
    // The toolchain the launcher resolved us to (set on exec), else whatever
    // the current directory / default resolves to.
    let renewed = env::var("CANON_RESOLVED").ok();
    let renewed = renewed.filter(|name| !name.trim().is_empty());
    let renewed = renewed.unwrap_or(active.clone());
    let place = cwd_key();
    let mut told = vec![active, origin, place, renewed, crate::VERSION.to_string()];
    told.extend(installed_toolchains());
    sheets(told.iter().map(String::as_str))
}

/// Downloads a channel's toolchain and installs it, with install.sh.
pub fn equip(channel: &str) {
    let fetch = match (which("curl"), which("wget")) {
        (Some(_), _) => "curl -fsSL",
        (_, Some(_)) => "wget -qO-",
        _ => failed("installing a toolchain requires `curl` or `wget`"),
    };
    let pipeline = format!("{fetch} {INSTALL_URL} | sh");
    let mut installer = process::Command::new("sh");
    let installer = installer
        .args(["-c", &pipeline])
        .env("CANON_CHANNEL", channel);
    let status = installer.status();
    match status {
        Ok(status) if status.success() && toolchain_bin(channel).is_some() => {}
        Ok(status) if status.success() => failed(&format!(
            "install finished but toolchain '{channel}' was not found"
        )),
        Ok(status) => failed(&format!("toolchain install failed with status: {status}")),
        Err(err) => failed(&format!("failed to run installer: {err}")),
    }
}

/// Keeps `channel` as the toolchain of the current directory and below.
pub fn adopt(channel: &str) {
    let key = cwd_key();
    let mut entries = read_uses();
    entries.retain(|(path, _)| path != &key);
    entries.push((key, channel.to_string()));
    entries.sort();
    if let Err(err) = write_uses(&entries) {
        failed(&format!("could not record the selection: {err}"));
    }
}

/// Where the page of the latest release leads, as `curl` or `wget` tells it.
pub fn latest() -> String {
    let (program, flags) = match (which("curl"), which("wget")) {
        (Some(_), _) => (
            "curl",
            &["-fsSLI", "-o", "/dev/null", "-w", "%{url_effective}"][..],
        ),
        (_, Some(_)) => (
            "wget",
            &["--max-redirect=10", "--server-response", "--spider"][..],
        ),
        _ => failed("could not check for latest release: neither curl nor wget is available"),
    };
    let mut asked = process::Command::new(program);
    match asked.args(flags).arg(RELEASES_LATEST_URL).output() {
        Ok(out) => {
            String::from_utf8_lossy(&out.stdout).into_owned()
                + &String::from_utf8_lossy(&out.stderr)
        }
        Err(err) => failed(&format!("could not check for latest release: {err}")),
    }
}

fn failed(fault: &str) -> ! {
    eprintln!("error: {fault}");
    process::exit(1);
}
