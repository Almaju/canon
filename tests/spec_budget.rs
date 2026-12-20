//! The spec stays readable in one sitting: `docs/src/spec/*.md` holds at most
//! `CEILING` words, counted like `wc -w` (whitespace-separated, code blocks
//! included, a lone `—` or `§` not a word). Raise the ceiling only on purpose; first remove what can go.

use std::fs;
use std::path::Path;

const CEILING: usize = 15_000;

#[test]
fn spec_fits_word_budget() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/src/spec");
    let mut files: Vec<(usize, String)> = fs::read_dir(&dir)
        .expect("read docs/src/spec")
        .map(|entry| entry.expect("spec entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .map(|path| {
            let text = fs::read_to_string(&path).expect("read spec page");
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let words = text
                .split_whitespace()
                .filter(|word| word.bytes().any(|byte| byte.is_ascii_graphic()))
                .count();
            (words, name)
        })
        .collect();
    files.sort_by(|a, b| b.cmp(a));
    let total: usize = files.iter().map(|(words, _)| words).sum();
    let longest: Vec<String> = files
        .iter()
        .take(3)
        .map(|(words, name)| format!("{name} {words}"))
        .collect();
    assert!(
        total <= CEILING,
        "docs/src/spec is {total} words, over the {CEILING}-word ceiling \
         (longest: {}). Remove before adding: cut what the spec no longer \
         needs, or move what can live in the library out of it.",
        longest.join(", ")
    );
}
