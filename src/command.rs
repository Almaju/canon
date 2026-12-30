//! What the commands ask of the machine. `canonc`
//! conducts them (`canonc/src/command/`): it reads the command line, says what
//! to compile and what to print; here is what it asks of the machine.

use crate::toolchain;
use canon::host::{Built, Host};
use canon::loader::{self, BundledPackage};
use canon::reading::{sheets, unbound};
use canon::score;
use canon::webhost::WebAssets;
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
    let code = score::conducted("command", vec![line], &mut |call, words| {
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

#[derive(Default)]
struct Machine {
    host: Host,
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
            ("open", [wasm]) => match fs::read(wasm) {
                Ok(bytes) => {
                    let (worlds, wit) = (String::new(), String::new());
                    let built = Built { worlds, bytes, wit };
                    self.host.built.insert(wasm.to_string(), built);
                }
                Err(e) => {
                    eprintln!("error: cannot read `{wasm}`: {e}");
                    return String::new();
                }
            },
            ("store", [entry, folder, stem]) => {
                let stored = store(&self.host.built[*entry], Path::new(folder), stem);
                return done(stored.map_err(|e| eprintln!("error: {e}")).is_ok());
            }
            ("dock", [folder, stem]) => {
                let docked = dock(Path::new(folder), stem);
                return done(docked.map_err(|e| eprintln!("error: {e}")).is_ok());
            }
            ("trials", [count]) => {
                let built = std::mem::take(&mut self.host.built).into_values();
                let components: Vec<Vec<u8>> = built.map(|built| built.bytes).collect();
                let failed = match components.is_empty() {
                    true => 0,
                    false => canon::runtime::run_components(&components),
                };
                let clean = components.len() - failed;
                let count: usize = count.parse().expect("a number of files");
                return format!("{clean} {}", count - clean);
            }
            ("run", [entry, args @ ..]) => {
                canon::runtime::run_component(&self.host.built[*entry].bytes, args);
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
            ("push", [wasm]) => return done(push(&self.reference, wasm)),
            _ => return self.host.asked(call, words),
        }
        done(true)
    }

    /// The page and the server among `parts`, each an entry, the folder of its
    /// artifacts and their stem.
    fn parts(&self, parts: &[&str]) -> (Option<WebAssets>, Option<Vec<u8>>) {
        let (mut page, mut server) = (None, None);
        for [entry, folder, stem] in parts.as_chunks::<3>().0 {
            let Built { worlds, bytes, .. } = &self.host.built[*entry];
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
        let (page, server) = self.parts(parts);
        canon::runtime::serve(server.as_deref(), bind, page);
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

/// Writes `built` into `folder`: a page is a directory to serve as it is, the
/// rest a component and the world it has.
fn store(built: &Built, folder: &Path, stem: &str) -> std::io::Result<()> {
    if built.worlds.contains('p') {
        return canon::webhost::write_bundle(folder, stem, &built.bytes);
    }
    fs::create_dir_all(folder)?;
    fs::write(folder.join(format!("{stem}.wasm")), &built.bytes)?;
    fs::write(folder.join(format!("{stem}.wit")), &built.wit)
}

/// The desktop app of the bundle in `folder`: a copy of `canon` named after
/// the package, which shows that bundle through the `canon-window` beside it
/// (absent where this toolchain ships none).
fn dock(folder: &Path, stem: &str) -> Result<(), String> {
    let Ok(canon) = env::current_exe() else {
        return Ok(());
    };
    let window = format!("canon-window{}", env::consts::EXE_SUFFIX);
    let app = folder.join(format!("{stem}{}", env::consts::EXE_SUFFIX));
    for (from, to) in [
        (canon.clone(), &app),
        (canon.with_file_name(&window), &folder.join(&window)),
    ] {
        if from.is_file() {
            fs::copy(&from, to).map_err(|e| format!("{}: {e}", to.display()))?;
        }
    }
    println!("Desktop app: {}", app.display());
    Ok(())
}

/// Run a web or fullstack package as a desktop app, in its own window.
pub fn window(title: &str, web: canon::webhost::WebAssets, server: Option<&[u8]>) -> ! {
    let app = canon::runtime::App::new(web, server).unwrap_or_else(|e| {
        eprintln!("error: {e:?}");
        process::exit(1);
    });
    canon::window::open(title, app)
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
