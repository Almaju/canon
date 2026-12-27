//! What `canonc` makes of a whole file is what `canon` does, for the prelude,
//! the programs of `tests/` and the tests: the same program, or a refusal of
//! the same files.

use canon::{packed::packed, syntax};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Files, `beside`, then the ones each of them is read beside.
const MAIN: &str = r#"Manuscripts & Transcript from core
Unread from written

Asked = List(Text)
Beside = List(Text)

Beside & Paths -> Transcripts | IoError | Unread
  Itself = Text when First(Paths) = Text
  Others = Filtered(Beside & Test = (Text -> Bool = Text != Itself)) when First(Paths) = Text
  Transcripts = "" when First(Paths) = Nothing
  Transcripts = "{Transcript(Manuscripts = Manuscripts(Paths = (Itself then Others)))}\u0000{
    Transcripts(Beside & Paths = Skipped(Paths & 1))
  }"
    when First(Paths) = Text

Itself = Text
Others = List(Text)
Paths = List(Text)

Paths -> Asked
  Asked = List() when First(Paths) = Nothing
  Asked = List() when First(Paths) = Text & Text = "beside"
  Asked = Text then Asked(Paths = Skipped(Paths & 1)) when First(Paths) = Text & Text != "beside"

Paths -> Manuscripts | IoError
  Manuscripts = List() when First(Paths) = Nothing
  Manuscripts = Text(Read(File = Text)) then Manuscripts(Paths = Skipped(Paths & 1))
    when First(Paths) = Text

Paths -> Told | IoError | Unread
  Asked = Asked(Paths)
  Told = Transcripts(Beside = Skipped(Paths & Length(Asked) + 1) & Paths = Asked)

Run -> 0 | 1 ! Environment & Output
  ! new Output = old Output then Told(Paths = Args(Environment))

Told = Text
Transcripts = Text
"#;

fn can_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("a directory").flatten() {
        let path = entry.path();
        if path.is_dir() {
            can_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "can") {
            out.push(path);
        }
    }
}

/// `canonc` with an entry that writes what a file says, read beside others.
fn built(root: &Path) -> PathBuf {
    let package = Path::new(env!("CARGO_TARGET_TMPDIR")).join("core_corpus/canonc");
    let _ = std::fs::remove_dir_all(&package);
    let from = root.join("canonc/src");
    let mut files = Vec::new();
    can_files(&from, &mut files);
    files.retain(|path| !path.to_string_lossy().ends_with("_test.can"));
    for path in files {
        let to = package.join("src").join(path.strip_prefix(&from).unwrap());
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(&path, to).unwrap();
    }
    std::fs::write(package.join("src/main.can"), MAIN).unwrap();
    let mut canon = Command::new(env!("CARGO_BIN_EXE_canon"));
    let built = canon.arg("build").arg(&package).output().unwrap();
    assert!(built.status.success(), "{built:?}");
    package.join("build/canonc.wasm")
}

/// `program` without what tells apart, in `canonc`, two values a passage
/// gives one name: `9:Half@Side` is `4:Half`.
fn bare(program: &str) -> String {
    let (mut out, mut rest) = (String::new(), program);
    while let Some(at) = rest.find('@') {
        let (before, name) = rest[..at].rsplit_once(':').unwrap_or_default();
        let start = before.trim_end_matches(|c: char| c.is_ascii_digit());
        let size = before[start.len()..].parse().unwrap_or(0);
        let end = before.len() + 1 + size;
        match rest.get(end..) {
            Some(after) if end > at => {
                out += &format!("{start}{}:{name}", name.len());
                rest = after;
            }
            _ => {
                out += &rest[..=at];
                rest = &rest[at + 1..];
            }
        }
    }
    out + rest
}

#[test]
fn canonc_makes_the_same_program() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let canonc = built(&root);
    let is_test = |path: &PathBuf| path.to_string_lossy().ends_with("_test.can");
    let mut beside = Vec::new();
    can_files(&root.join("packages/canon/src"), &mut beside);
    let mut files = beside.clone();
    beside.retain(|path| !is_test(path));
    // What draws an id.
    can_files(
        &root.join("packages/canon/bindgen/wasi/random@0.3.3/random"),
        &mut beside,
    );
    beside.sort();
    for tree in ["addresses", "canon", "checker/ok", "laws", "runtime"] {
        can_files(&root.join("tests").join(tree), &mut files);
    }
    let mut refused = Vec::new();
    can_files(&root.join("tests/checker/fail"), &mut refused);
    refused.retain(|path| {
        path.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("address_")
    });
    files.extend(refused);
    // The library says what a unit is of, which no other file may.
    let units = ["json-units.can", "json.can", "units.can"];
    files.retain(|path| {
        !units
            .iter()
            .any(|name| path.ends_with(format!("canon/src/{name}")))
    });
    let trees: Vec<_> = beside
        .iter()
        .map(|path| {
            let text = std::fs::read_to_string(path).unwrap();
            let file = canon::error::file_id(&path.to_string_lossy());
            (path, syntax::read(&text, file).unwrap())
        })
        .collect();
    let program = |path: &PathBuf| {
        let text = std::fs::read_to_string(path).unwrap();
        let find = |name: &str| {
            let others = trees.iter().filter(|(other, _)| *other != path);
            others
                .flat_map(|(_, tree)| syntax::declaring(tree, name))
                .collect()
        };
        syntax::module(&text, 0, &find).map(|mut module| {
            module.imports.clear();
            packed(&module).expect("a program that packs")
        })
    };
    let servers = root.join("tests/addresses");
    let mut differing = Vec::new();
    for files in files.chunks(100) {
        let mut canon = Command::new(env!("CARGO_BIN_EXE_canon"));
        canon.arg("run").arg(&canonc).args(files);
        let ran = canon.arg("beside").args(&beside).output().unwrap();
        assert!(
            ran.status.success(),
            "{}",
            String::from_utf8_lossy(&ran.stderr)
        );
        let said = String::from_utf8(ran.stdout).expect("utf-8");
        let said: Vec<&str> = said.split('\0').collect();
        assert_eq!(said.len(), files.len() + 1, "one program for each file");
        for (path, said) in files.iter().zip(said) {
            let is_alike = match program(path) {
                Ok(program) => bare(&program) == bare(said),
                Err(error) if path.starts_with(&servers) => panic!("{path:?}: {error}"),
                Err(error) => {
                    let error = error.to_string();
                    let mut faults = said.strip_prefix('!').unwrap_or_default().lines();
                    faults.any(|why| error.ends_with(why))
                }
            };
            if !is_alike {
                differing.push(path);
            }
        }
    }
    assert!(files.len() > 300, "only {} files", files.len());
    assert!(
        differing.is_empty(),
        "{} told otherwise: {differing:#?}",
        differing.len()
    );
}
