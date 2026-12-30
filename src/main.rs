mod command;
mod toolchain;

use std::env;
use std::fs;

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
