//! `canon add` vendors a package into a project's `deps/` tree from one
//! of two sources the argument's shape selects: a package bundled with
//! the toolchain (`canon/sandbox`), or a git repository at a tag
//! (`<git-url>@<tag>`, where a local repository stands in for the
//! remote — git clones a path the same way it clones a URL).
//!
//! The bundled packages are invisible to name resolution until vendored
//! — that split is the whole point — so both halves are pinned: a
//! program reaching a package name fails to check until `canon add`
//! runs, and passes after.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn canon_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_canon"))
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("add-test-tmp")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

/// A fresh project holding one CLI entry with the given body.
fn project(name: &str, imports: &str, body: &str) -> PathBuf {
    let dir = scratch(name);
    fs::create_dir_all(dir.join("src")).expect("create src");
    fs::write(
        dir.join("src/main.can"),
        format!("{imports}Unit => Program {{\n{body}    Ok()\n}}\n"),
    )
    .expect("write entry");
    dir
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("create dir");
    for entry in fs::read_dir(from).expect("read dir").flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).expect("copy file");
        }
    }
}

fn canon(args: &[&str], cwd: &Path) -> Output {
    Command::new(canon_bin())
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("run canon")
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A git repository holding the `acme/greet` package, tagged `v1.2.0`.
fn upstream(dir: &Path) -> PathBuf {
    let upstream = dir.join("acme").join("greet");
    fs::create_dir_all(upstream.join("src")).unwrap();
    fs::write(
        upstream.join("src").join("shouted.can"),
        "Shouted = Uppercased\n\nString => Shouted {\n    String -> Uppercased\n}\n",
    )
    .unwrap();
    fs::create_dir_all(upstream.join("wit")).unwrap();
    fs::write(
        upstream.join("wit").join("echo.wit"),
        "package acme:echo@0.1.0;\n\ninterface echo {\n    echo: func(s: string) -> string;\n}\n",
    )
    .unwrap();
    git(&upstream, &["init", "--quiet", "--initial-branch=main"]);
    git(&upstream, &["add", "."]);
    git(&upstream, &["commit", "--quiet", "-m", "greet"]);
    git(&upstream, &["tag", "v1.2.0"]);
    upstream
}

#[test]
fn a_bundled_package_is_invisible_until_added_and_runs_after() {
    let dir = project(
        "bundled",
        "Base64 <- sandbox.canon.sandbox.command\nCompiled <- sandbox.canon.sandbox.command\n\n",
        "    Base64(\"\") -> Compiled -> (\n        * Err<String> => Unit { \"refused\" -> Print }\n        * Ok<Compiled> => Unit { \"compiled\" -> Print }\n    )\n",
    );

    let before = canon(&["check", "."], &dir);
    assert!(!before.status.success(), "checked without the package");
    let stderr = String::from_utf8_lossy(&before.stderr);
    assert!(stderr.contains("sandbox"), "stderr: {stderr}");

    let add = canon(&["add", "canon/sandbox"], &dir);
    assert!(
        add.status.success(),
        "{}",
        String::from_utf8_lossy(&add.stderr)
    );
    let vendored = dir
        .join("deps/canon")
        .join(format!("sandbox@{}", canon::add::VERSION));
    assert!(
        vendored.join("wit/sandbox.wit").is_file(),
        "no vendored WIT"
    );
    assert_eq!(
        String::from_utf8_lossy(&add.stdout).trim(),
        format!(
            "added canon/sandbox@{v} -> deps/canon/sandbox@{v} (1 file)",
            v = canon::add::VERSION
        )
    );

    let run = canon(&["run", "."], &dir);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), "refused\n");
}

/// A package that left the toolchain for canon-packages is not found
/// under its old name, and the error gives the command that adds it now.
#[test]
fn a_package_that_left_the_toolchain_names_its_new_home() {
    let dir = project("moved", "", "    Unit()\n");
    let add = canon(&["add", "canon/ui"], &dir);
    assert!(!add.status.success(), "a moved package was added");
    assert!(
        String::from_utf8_lossy(&add.stderr)
            .contains("canon add https://github.com/Almaju/canon-packages//ui@v0.1.0"),
        "stderr: {}",
        String::from_utf8_lossy(&add.stderr)
    );
    assert!(!dir.join("deps").exists(), "a refused add wrote something");
}

#[test]
fn a_git_tag_is_vendored_under_the_urls_owner_and_name() {
    let dir = scratch("git");
    let source = format!("{}@v1.2.0", upstream(&dir).display());
    let project = dir.join("app");
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(
        project.join("src/main.can"),
        "Shouted <- greet\n\nUnit => Program {\n    Shouted(\"hello\") -> Print\n    Ok()\n}\n",
    )
    .unwrap();

    let add = canon(&["add", &source], &project);
    assert!(
        add.status.success(),
        "{}",
        String::from_utf8_lossy(&add.stderr)
    );
    assert!(
        project.join("deps/acme/greet@1.2.0/shouted.can").is_file(),
        "the tag's `src/` is vendored under the URL's last two segments"
    );
    assert!(
        project.join("deps/acme/greet@1.2.0/wit/echo.wit").is_file(),
        "the tag's `wit/` is vendored beside its sources"
    );
    assert!(
        String::from_utf8_lossy(&add.stdout).starts_with("added acme/greet@1.2.0 -> "),
        "stdout: {}",
        String::from_utf8_lossy(&add.stdout)
    );

    let run = canon(&["run", "."], &project);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "HELLO");
}

#[test]
fn a_folder_of_a_repository_is_vendored_under_the_owner_and_folder() {
    let dir = scratch("git-folder");
    let repo = dir.join("Acme").join("packages");
    let greet = repo.join("greet");
    fs::create_dir_all(greet.join("src")).unwrap();
    fs::write(
        greet.join("src").join("shouted.can"),
        "Shouted = Uppercased\n\nString => Shouted {\n    String -> Uppercased\n}\n",
    )
    .unwrap();
    fs::write(
        greet.join("src").join("shouted_test.can"),
        "ShoutedUppercases = TestResult\n",
    )
    .unwrap();
    fs::create_dir_all(greet.join("wit")).unwrap();
    fs::write(
        greet.join("wit").join("echo.wit"),
        "package acme:echo@0.1.0;\n\ninterface echo {\n    echo: func(s: string) -> string;\n}\n",
    )
    .unwrap();
    fs::create_dir_all(repo.join("other").join("src")).unwrap();
    fs::write(
        repo.join("other").join("src").join("unused.can"),
        "Unused = Int\n",
    )
    .unwrap();
    git(&repo, &["init", "--quiet", "--initial-branch=main"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "packages"]);
    git(&repo, &["tag", "greet@v0.1.0"]);
    git(&repo, &["tag", "other@v0.2.0"]);
    let project = dir.join("app");
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(
        project.join("src/main.can"),
        "Shouted <- greet\n\nUnit => Program {\n    Shouted(\"hello\") -> Print\n    Ok()\n}\n",
    )
    .unwrap();

    let elsewhere = canon(
        &["add", &format!("{}//greet@v0.2.0", repo.display())],
        &project,
    );
    assert!(
        !elsewhere.status.success(),
        "another folder's tag pinned this one"
    );

    let source = format!("{}//greet@v0.1.0", repo.display());
    let add = canon(&["add", &source], &project);
    assert!(
        add.status.success(),
        "{}",
        String::from_utf8_lossy(&add.stderr)
    );
    let vendored = project.join("deps/acme/greet@0.1.0");
    assert!(
        vendored.join("shouted.can").is_file(),
        "the folder's `src/`"
    );
    assert!(
        vendored.join("wit/echo.wit").is_file(),
        "the folder's `wit/`"
    );
    assert!(
        !vendored.join("shouted_test.can").exists(),
        "the package's tests"
    );
    assert!(
        !vendored.join("unused.can").exists(),
        "another folder's sources"
    );

    let run = canon(&["run", "."], &project);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "HELLO");
}

#[test]
fn adding_replaces_another_vendored_version() {
    let dir = project("replace", "", "    Unit()\n");
    let stale = dir.join("deps/canon/sandbox@0.0.1");
    fs::create_dir_all(&stale).expect("create stale copy");
    fs::write(stale.join("stale.can"), "Stale = String\n").expect("write stale copy");

    let add = canon(&["add", "canon/sandbox", "src"], &dir);
    assert!(
        add.status.success(),
        "{}",
        String::from_utf8_lossy(&add.stderr)
    );
    assert!(!stale.exists(), "the stale version was left in place");
    assert!(
        String::from_utf8_lossy(&add.stdout).contains("replaced canon/sandbox@0.0.1"),
        "stdout: {}",
        String::from_utf8_lossy(&add.stdout)
    );
    let entries = fs::read_dir(dir.join("deps/canon"))
        .expect("read deps")
        .count();
    assert_eq!(entries, 1, "one version of a package at a time");
}

#[test]
fn unknown_names_missing_tags_and_the_prelude_are_refused() {
    let dir = project("refused", "", "    Unit()\n");
    let unknown = canon(&["add", "canon/nope"], &dir);
    assert!(!unknown.status.success());
    let stderr = String::from_utf8_lossy(&unknown.stderr);
    assert!(
        stderr.contains("no bundled package named `canon/nope`")
            && stderr.contains("canon/sandbox")
            && stderr.contains("<git-url>@<tag>"),
        "stderr: {stderr}"
    );

    let untagged = canon(&["add", "https://example.com/acme/greet"], &dir);
    assert!(
        !untagged.status.success(),
        "a URL without a tag has no version"
    );

    let prelude = canon(&["add", "canon"], &dir);
    assert!(!prelude.status.success());
    assert!(
        String::from_utf8_lossy(&prelude.stderr).contains("prelude"),
        "the prelude cannot be added"
    );
    assert!(!dir.join("deps").exists(), "a refused add wrote something");
}

#[test]
fn no_package_lists_what_ships() {
    let out = canon(&["add"], Path::new("."));
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("Usage: canon add <package>"),
        "stderr: {stderr}"
    );
    assert!(stderr.contains("  canon/sandbox"), "stderr: {stderr}");
}

/// A package may ship, beside the WIT its bindings import, a component
/// that provides it: the `sqlite` package (a copy of canon-packages'
/// under `tests/fixtures/packages/`) carries a SQLite build exporting
/// `spin:sqlite`, and `canon run` links it in, so the program reaches a
/// real database file with no host support for the interface. Two runs
/// see one table.
#[test]
fn a_package_component_is_linked_into_the_program() {
    let dir = scratch("component");
    fs::create_dir_all(dir.join("src")).expect("create src");
    fs::write(dir.join("src/main.can"), NOTES).expect("write entry");
    copy_tree(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/packages/sqlite"),
        &dir.join("deps/acme/sqlite@0.1.0"),
    );
    for count in ["1", "2"] {
        let run = canon(&["run", "."], &dir);
        assert!(
            run.status.success(),
            "run failed:\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&run.stdout),
            format!("{count};hello;\n")
        );
    }
    assert!(dir.join("notes.db").is_file());
}

const NOTES: &str = r#"Blob <- sqlite.spin.sqlite.sqlite.value
Error <- sqlite.spin.sqlite.sqlite.error
Execute <- sqlite.spin.sqlite.sqlite
Integer <- sqlite.spin.sqlite.sqlite.value
Null <- sqlite.spin.sqlite.sqlite.value
Open <- sqlite.spin.sqlite.sqlite
Real <- sqlite.spin.sqlite.sqlite.value
RowResult <- sqlite.spin.sqlite.sqlite.row-result
Text <- sqlite.spin.sqlite.sqlite.value
Value <- sqlite.spin.sqlite.sqlite.value

Line = String

Notes = String

Value => Line {
    Value -> (
        * Blob { "blob" }
        * Integer { `{Integer}` }
        * Null { "null" }
        * Real { "real" }
        * Text { Text }
    )
}

Unit => Notes {
    Open("notes") -> (
        * Err<Error> { "no database" }
        * Ok<Open> {
            Open -> Execute(List() * "CREATE TABLE IF NOT EXISTS notes (body TEXT)") -> (
                * Err<Error> { "create failed" }
                * Ok<Execute> {
                    Open
                        -> Execute(
                            List(Text("hello") -> Value)
                            * "INSERT INTO notes (body) VALUES (?)"
                        ) -> (
                        * Err<Error> { "insert failed" }
                        * Ok<Execute> {
                            Open -> Execute(List() * "SELECT count(*), max(body) FROM notes") -> (
                                * Err<Error> { "select failed" }
                                * Ok<Execute> {
                                    Execute.QueryResult.Rows
                                        -> Folded(
                                            Line("")
                                            * (Line * RowResult) => Line {
                                                RowResult
                                                    -> Folded(
                                                        Line
                                                        * (Line * Value) => Line {
                                                            `{Line}{Value -> Line};`
                                                        }
                                                    )
                                            }
                                        )
                                }
                            )
                        }
                    )
                }
            )
        }
    )
}

Unit => Program {
    Notes() -> Print
    Ok()
}
"#;
