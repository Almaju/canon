//! Modules: a module is a folder, and two modules may declare the same
//! name. A file names its own folder's declarations and the prelude's
//! as they are; every other name comes through an import, one line per
//! module at the top of the file (`Id * Name <- user`), which `canon
//! check --fix` writes. `tests/runtime/modules_share_a_name.can` runs the
//! accepted case.

use std::path::PathBuf;
use std::process::Command;

fn canon_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_canon"))
}

/// Writes `files` into a fresh package `src/`, returning its root.
fn package(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("canon_modules_{}_{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (file, body) in files {
        let path = root.join("src").join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }
    root
}

/// Runs `canon check` (plus `extra` flags) on the package at `root`,
/// returning (exit code, stderr).
fn check(root: &PathBuf, extra: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(canon_bin())
        .arg("check")
        .arg(root)
        .args(extra)
        .output()
        .expect("canon check spawns");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

const TWO_IDS: [(&str, &str); 2] = [
    ("billing/id.can", "Id = Int\n"),
    ("user/id.can", "Id = Text\n"),
];

#[test]
fn a_name_two_modules_declare_needs_an_import() {
    let main = r"Run -> 0 ! Output
  ! new Output = old Output then Id(42)
";
    let root = package("ambiguous", &[TWO_IDS[0], TWO_IDS[1], ("main.can", main)]);
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    assert!(
        stderr.contains(
            "`Id` is ambiguous: more than one module declares it — import the one meant \
             (`Id from billing` or `Id from user`)"
        ),
        "stderr:\n{stderr}"
    );
}

#[test]
fn an_import_names_a_folder_from_the_package_root() {
    let files = [
        ("north/user/id.can", "Id = Text\n"),
        ("south/user/id.can", "Id = Int\n"),
    ];
    let main = r#"Id from north.user

Run -> 0 ! Output
  ! new Output = old Output then Id("ada")
"#;
    let root = package("from_root", &[files[0], files[1], ("main.can", main)]);
    assert_eq!(check(&root, &[]).0, Some(0));

    let main = r#"Id from user

Run -> 0 ! Output
  ! new Output = old Output then Id("ada")
"#;
    let root = package("not_a_suffix", &[files[0], files[1], ("main.can", main)]);
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    assert!(
        stderr.contains("`Id from user`: no module `user` declares `Id`"),
        "stderr:\n{stderr}"
    );
}

#[test]
fn fix_writes_the_imports_a_file_needs_and_drops_the_rest() {
    let main = r#"Key from canon

Run -> 0 ! Output
  ! new Output = old Output then Id("ada")
"#;
    let root = package("fix", &[TWO_IDS[1], ("main.can", main)]);
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    assert!(
        stderr.contains("imports: add `Id from user`, remove `Key from canon`"),
        "stderr:\n{stderr}"
    );

    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    let fixed = std::fs::read_to_string(root.join("src/main.can")).unwrap();
    assert!(
        fixed.starts_with("Id from user\n\nRun -> 0 ! Output\n"),
        "{fixed}"
    );
}

#[test]
fn the_own_package_comes_before_the_prelude() {
    let main = r#"Run -> 0 ! Output
  ! new Output = old Output then Text(Prefixed(True)) then "{Number("12")}{Digits("34")}"
"#;
    let root = package(
        "prelude_last",
        &[
            ("lex/digits.can", "Digits = Text\n"),
            ("lex/number.can", "Number = Text\n"),
            ("rules/prefixed.can", "Prefixed = Bool\n"),
            ("main.can", main),
        ],
    );
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    assert!(
        stderr.contains(
            "imports: add `Digits from lex`, add `Number from lex`, add `Prefixed from rules`"
        ),
        "stderr:\n{stderr}"
    );
    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    let fixed = std::fs::read_to_string(root.join("src/main.can")).unwrap();
    assert!(
        fixed.starts_with("Digits & Number from lex\nPrefixed from rules\n\n"),
        "{fixed}"
    );
}

#[test]
fn a_module_gives_its_names_on_one_line() {
    let main = r#"Number from lex
Digits from lex

Run -> 0 ! Output
  ! new Output = old Output then "{Number("12")}{Digits("34")}"
"#;
    let files = [
        ("lex/digits.can", "Digits = Text\n"),
        ("lex/number.can", "Number = Text\n"),
        ("main.can", main),
    ];
    let root = package("one_line", &files);
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    assert!(
        stderr.contains("not canonically formatted"),
        "stderr:\n{stderr}"
    );
    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    let fixed = std::fs::read_to_string(root.join("src/main.can")).unwrap();
    assert!(fixed.starts_with("Digits & Number from lex\n\n"), "{fixed}");
}
