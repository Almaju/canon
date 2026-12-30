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
        match canon::written::format(&src) {
            Ok(formatted) if formatted == src => {}
            Ok(_) => drifted.push(format!("{}: not canonically formatted", path.display())),
            Err(e) => drifted.push(format!("{}: does not parse: {}", path.display(), e.message)),
        }
    }
    assert!(
        drifted.is_empty(),
        "{} corpus file(s) drifted from canonical format (run `just fmt-can`):\n  {}",
        drifted.len(),
        drifted.join("\n  ")
    );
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
