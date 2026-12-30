//! What `canon check`, `build`, `run` and `test` make of a command line, and
//! what they say of the packages it names (`canonc/src/command/`).

use std::fs;
use std::path::PathBuf;
use std::process::Command;

const ECHO: &str = "Run -> Nothing | Text ! Output\n  ! new Output = old Output then \"hi\"\n";
const LIBRARY: &str = "Shout = Text\n\nText -> Shout\n  Shout = \"{Text}!\"\n";

/// A folder of two packages with an entry and a library.
fn workspace(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("canon_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    for (file, text) in [
        ("one/src/main.can", ECHO),
        ("two/src/main.can", ECHO),
        ("words/src/shout.can", LIBRARY),
    ] {
        let file = root.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    root
}

/// The code, then what is printed, then what is complained of.
fn canon(root: &PathBuf, line: &str) -> (Option<i32>, String, String) {
    let mut canon = Command::new(env!("CARGO_BIN_EXE_canon"));
    let out = canon.args(line.split(' ')).current_dir(root).output();
    let out = out.expect("canon spawns");
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (out.status.code(), text(&out.stdout), text(&out.stderr))
}

#[test]
fn a_command_line_is_refused() {
    let root = workspace("refused");
    for (line, fault) in [
        ("check -p", "`-p` requires a package name"),
        ("check -p one -p two .", "`-p` given more than once"),
        ("check -p nope .", "no member `nope` in workspace `.`"),
        (
            "check -p one one",
            "`-p one` is only valid with a workspace target",
        ),
        ("check --loud", "unknown flag `--loud`"),
        ("build one two", "unexpected argument `two`"),
        ("build --fix one", "unknown flag `--fix`"),
        ("run one --addr", "`--addr` requires an `ip:port` argument"),
        ("run one --addr here", "invalid `--addr` value `here`"),
        ("run words", "`words` is a library: it has no entry to run"),
        ("test", "missing input file"),
        ("check three", "`three` is neither a file nor a directory"),
        ("check one/src", "`one/src` is not a Canon package"),
    ] {
        let (code, _, complaint) = canon(&root, line);
        assert_eq!(code, Some(1), "canon {line}");
        assert!(complaint.contains(fault), "canon {line} says:\n{complaint}");
    }
}

#[test]
fn a_workspace_is_checked_and_built_by_member() {
    let root = workspace("members");
    let (code, said, _) = canon(&root, "check .");
    assert_eq!(code, Some(0));
    assert_eq!(
        said,
        "checking workspace `.` (2 member(s))\n\n-- ./one --\nAll checks passed.\n\n\
         -- ./two --\nAll checks passed.\n\nAll 2 member(s) checked clean.\n"
    );
    let (_, _, complaint) = canon(&root, "run .");
    assert!(complaint.contains("hint: try one of:\n  canon run ./one\n  canon run ./two\n"));
    assert_eq!(canon(&root, "build -p two .").0, Some(0));
    assert!(root.join("two/build/two.wasm").is_file());
    assert!(!root.join("one/build").exists());

    fs::write(root.join("two/src/main.can"), ECHO.replace("then", " then")).unwrap();
    let (code, said, complaint) = canon(&root, "build .");
    assert_eq!(code, Some(1));
    assert!(said.contains("-- ./two --") && root.join("one/build/one.wasm").is_file());
    assert!(
        complaint.ends_with("\n1/2 member(s) failed.\n"),
        "{complaint}"
    );
}

#[test]
fn the_tests_of_a_package_are_checked_with_it() {
    let root = workspace("tested");
    fs::write(root.join("words/src/shout_test.can"), "Shout(\"a\") = 3\n").unwrap();
    assert_eq!(canon(&root, "check words").0, Some(1));
    let (code, said, _) = canon(&root, "test words");
    assert_eq!(code, Some(1));
    assert!(
        said.ends_with("\n1 test file(s): 0 clean, 1 with failures\n"),
        "{said}"
    );
    fs::write(
        root.join("words/src/shout_test.can"),
        "Shout(\"a\")    = \"a!\"\n",
    )
    .unwrap();
    assert_eq!(canon(&root, "check words").0, Some(1));
    let (code, said, _) = canon(&root, "check --fix words");
    assert_eq!(code, Some(0));
    assert!(
        said.starts_with("fixed: ") && said.ends_with("All checks passed.\n"),
        "{said}"
    );
}

#[test]
fn a_command_says_how_it_is_used() {
    let root = workspace("helped");
    for (line, code, said, complaint) in [
        ("help", 0, "\nUsage: canon <command> [args]\n", ""),
        ("check --help", 0, "\nUsage: canon <command> [args]\n", ""),
        ("add -h", 0, "Usage: canon add <package> [target]\n", ""),
        ("bindgen --help", 0, "Usage: canon bindgen ", ""),
        ("doc --help", 0, "Usage: canon doc [target]\n", ""),
        ("install --help", 0, "Usage: canon install [target]\n", ""),
        (
            "frob one",
            1,
            "\nUsage: canon <command> [args]\n",
            "error: unknown command `frob`\n\n",
        ),
    ] {
        let told = canon(&root, line);
        assert_eq!((told.0, told.2.as_str()), (Some(code), complaint), "{line}");
        assert!(told.1.contains(said), "canon {line} says:\n{}", told.1);
    }
}

#[test]
fn a_command_that_works_alone_reports() {
    let root = workspace("alone");
    for (line, fault) in [
        ("bindgen", "missing input file"),
        ("bindgen a.wit -o", "`-o` requires a folder"),
        ("doc nowhere", "`nowhere` is not a directory"),
        ("doc one two", "unexpected argument `two`"),
        ("inspect", "missing input file"),
        ("install one", "no `wit/` directory at `one`"),
        ("install one two", "unexpected argument `two`"),
        ("add", "Packages that ship with canon"),
        ("add canon", "`canon` is the prelude"),
        (
            "add canon/frob one",
            "no bundled package named `canon/frob`",
        ),
        ("add canon/sandbox nowhere", "`nowhere` is not a directory"),
        ("add canon/sandbox one two", "unexpected argument `two`"),
    ] {
        let (code, said, complaint) = canon(&root, line);
        assert_eq!((code, said.as_str()), (Some(1), ""), "canon {line}");
        assert!(complaint.contains(fault), "canon {line} says:\n{complaint}");
    }
    let (code, said, complaint) = canon(&root, "doc words");
    assert_eq!((code, complaint.as_str()), (Some(0), ""));
    assert_eq!(said, "words: 2 pages (1 types) -> words/build/doc\n");
    let (code, said, _) = canon(&root, "doc .");
    assert_eq!(code, Some(0));
    assert!(
        said.ends_with(" types\n3 packages, 7 pages -> ./build/doc\n"),
        "{said}"
    );
    fs::create_dir_all(root.join("one/wit")).unwrap();
    let (code, said, _) = canon(&root, "install one");
    assert_eq!(code, Some(0));
    assert_eq!(
        said,
        "no WIT sources under `one/wit/` - nothing to install\n"
    );
}
