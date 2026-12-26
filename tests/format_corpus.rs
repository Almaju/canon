//! Every checked-in `.can` file must be canonically formatted.
//!
//! `canon check/build/run` enforce formatting for user sources, but the
//! bundled stdlib is exempt at runtime (it ships inside the binary), and
//! examples are not part of the fixture harnesses. This test closes the
//! gap: `format(src) == src` for the whole corpus, so a drifted file
//! fails `cargo test` (and CI) instead of shipping.
//!
//! `tests/checker/fail/` is deliberately excluded — those fixtures stay
//! non-canonical on purpose (unsorted arms, ordering violations) so the
//! checker errors they pin keep firing.

use std::path::{Path, PathBuf};

const CANONICAL_TREES: &[&str] = &[
    "docs/src",
    "packages",
    "examples",
    "tests/canon",
    "tests/canonc",
    "tests/runtime",
    "tests/checker/ok",
    "tests/laws",
    "canonc/src",
];

fn collect_can_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_can_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "can") {
            out.push(path);
        }
    }
}

#[test]
fn corpus_is_canonically_formatted() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for tree in CANONICAL_TREES {
        collect_can_files(&root.join(tree), &mut files);
    }
    assert!(
        files.len() > 50,
        "corpus walk looks broken: only {} .can files found",
        files.len()
    );
    files.sort();

    let mut drifted = Vec::new();
    for path in &files {
        let src = std::fs::read_to_string(path).expect("read corpus file");
        match canon::syntax::format(&src) {
            Ok(formatted) if formatted == src => {}
            Ok(_) => drifted.push(format!("{}: not canonically formatted", path.display())),
            Err(e) => drifted.push(format!("{}: does not parse: {}", path.display(), e)),
        }
    }
    assert!(
        drifted.is_empty(),
        "{} corpus file(s) drifted from canonical format (run `just fmt-can`):\n  {}",
        drifted.len(),
        drifted.join("\n  ")
    );
}

/// `canonc` reads and lays out the source itself: what it writes of every
/// checked-in file is what `canon` does, and it refuses the same ones.
#[test]
fn canonc_lays_the_corpus_out_alike() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let canon = |args: &[&std::ffi::OsStr]| {
        let mut canon = std::process::Command::new(env!("CARGO_BIN_EXE_canon"));
        canon.args(args).output().expect("canon spawns")
    };
    let built = canon(&["build".as_ref(), root.join("canonc").as_ref()]);
    assert!(built.status.success(), "{built:?}");
    let canonc = root.join("canonc/build/canonc.wasm");
    let mut files = Vec::new();
    for tree in CANONICAL_TREES.iter().chain(&["tests/checker/fail"]) {
        collect_can_files(&root.join(tree), &mut files);
    }
    // `canon` counts levels of parentheses, `canonc` has the stack for more.
    files.retain(|path| !path.ends_with("nested_too_deeply.can"));
    let mut differing = Vec::new();
    for files in files.chunks(100) {
        let run = ["run".as_ref(), canonc.as_ref(), "layout".as_ref()];
        let paths: Vec<_> = files.iter().map(|path| path.as_ref()).collect();
        let laid = canon(&[&run[..], &paths].concat());
        assert!(laid.status.success(), "{laid:?}");
        let laid = String::from_utf8(laid.stdout).expect("utf-8 layouts");
        for (path, laid) in files.iter().zip(laid.split('\0')) {
            let source = std::fs::read_to_string(path).expect("read corpus file");
            let is_alike = match canon::syntax::format(&source) {
                Ok(formatted) => laid == formatted,
                Err(_) => laid.starts_with("line "),
            };
            if !is_alike {
                differing.push(path);
            }
        }
    }
    assert!(differing.is_empty(), "laid out otherwise: {differing:#?}");
}

/// A type's file is named after it (`Nul` → `nul.can`), and Windows
/// cannot check out a file whose stem is a device name: the nightly's
/// Windows build fails at checkout, so no release publishes.
#[test]
fn corpus_checks_out_on_windows() {
    const DEVICES: &[&str] = &[
        "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
        "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
    ];
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for tree in CANONICAL_TREES {
        collect_can_files(&root.join(tree), &mut files);
    }
    let reserved: Vec<String> = files
        .iter()
        .filter(|path| {
            let name = path.file_name().unwrap().to_string_lossy().to_lowercase();
            DEVICES.contains(&name.split('.').next().unwrap())
        })
        .map(|path| path.display().to_string())
        .collect();
    assert!(
        reserved.is_empty(),
        "Windows-reserved file name(s), rename the type:\n  {}",
        reserved.join("\n  ")
    );
}
