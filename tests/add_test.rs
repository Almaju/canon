//! `canon add` puts a dependency in a project's `src/` from one of two
//! sources the argument's shape selects: a package bundled with the
//! toolchain (`canon/sandbox`), copied in place, or a git repository at
//! a tag (`<git-url>@<tag>`, where a local repository stands in for the
//! remote — git clones a path the same way it clones a URL), pinned.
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

/// A fresh project holding the one file `main`.
fn project(name: &str, main: &str) -> PathBuf {
    let dir = scratch(name);
    fs::create_dir_all(dir.join("src")).expect("create src");
    fs::write(dir.join("src/main.can"), main).expect("write entry");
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

/// Run `canon` in `cwd`, fetching into a store of the test's own: the
/// scratch directory `cwd` sits in.
fn canon(args: &[&str], cwd: &Path) -> Output {
    let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("add-test-tmp");
    let test = cwd
        .ancestors()
        .find(|a| a.parent() == Some(tmp.as_path()))
        .unwrap_or(&tmp);
    Command::new(canon_bin())
        .args(args)
        .env("CANON_INSTALL", test.join(".canon"))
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
        r"Shouted = Uppercased

Text -> Shouted
  Shouted = Uppercased(Text)
",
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
        r#"Base64 & Compiled from sandbox.canon.sandbox.command
Output from canon.wasi.cli.stdout

Run -> Nothing ! Output
  ! new Output = old Output then "compiled" when Compiled(Base64("")) = Compiled
  ! new Output = old Output then "refused" when Compiled(Base64("")) = Text
"#,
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
        .join("src")
        .join(format!("sandbox@{}", env!("CARGO_PKG_VERSION")));
    assert!(
        vendored.join("wit/sandbox.wit").is_file(),
        "no vendored WIT"
    );
    assert_eq!(
        String::from_utf8_lossy(&add.stdout).trim(),
        format!(
            "added canon/sandbox@{v} -> src/sandbox@{v} (1 file)",
            v = env!("CARGO_PKG_VERSION")
        )
    );

    let run = canon(&["run", "."], &dir);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), "refused\n");

    // A project holds one version of a package.
    fs::rename(&vendored, dir.join("src/sandbox@0.0.1")).unwrap();
    let again = canon(&["add", "canon/sandbox", "."], &dir);
    let said = String::from_utf8_lossy(&again.stdout);
    assert!(said.ends_with("\nreplaced canon/sandbox@0.0.1\n"), "{said}");
    assert!(vendored.is_dir() && !dir.join("src/sandbox@0.0.1").exists());
}

/// A package that left the toolchain for canon-packages is not found
/// under its old name, and the error gives the command that adds it now.
#[test]
fn a_package_that_left_the_toolchain_names_its_new_home() {
    let dir = project("moved", "Run -> Nothing\n");
    let add = canon(&["add", "canon/ui"], &dir);
    assert!(!add.status.success(), "a moved package was added");
    assert!(
        String::from_utf8_lossy(&add.stderr)
            .contains("canon add https://github.com/Almaju/canon-packages//ui@v"),
        "stderr: {}",
        String::from_utf8_lossy(&add.stderr)
    );
    assert!(
        fs::read_dir(dir.join("src")).unwrap().count() == 1,
        "a refused add wrote something"
    );
}

#[test]
fn a_git_tag_is_vendored_under_the_urls_owner_and_name() {
    let dir = scratch("git");
    let source = format!("{}@v1.2.0", upstream(&dir).display());
    let project = dir.join("app");
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(
        project.join("src/main.can"),
        r#"Shouted from greet

Run -> Nothing ! Output
  ! new Output = old Output then Shouted("hello")
"#,
    )
    .unwrap();

    let add = canon(&["add", &source], &project);
    assert!(
        add.status.success(),
        "{}",
        String::from_utf8_lossy(&add.stderr)
    );
    assert_eq!(
        fs::read_to_string(project.join("src/greet@1.2.0")).unwrap(),
        format!("{}\n", source.trim_end_matches("@v1.2.0")),
        "the pin holds the repository, its name the URL's last segment and the tag's version"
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

/// A checkout set to write CRLF (Git for Windows' default) still fetches
/// the sources as committed, so they read as canonically formatted.
#[test]
fn a_dependency_keeps_its_line_endings_where_git_writes_crlf() {
    let dir = scratch("crlf");
    let source = format!("{}@v1.2.0", upstream(&dir).display());
    let project = dir.join("app");
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(
        project.join("src/main.can"),
        r#"Shouted from greet

Run -> Nothing ! Output
  ! new Output = old Output then Shouted("hello")
"#,
    )
    .unwrap();
    let config = dir.join("gitconfig");
    fs::write(&config, "[core]\n\tautocrlf = true\n").unwrap();
    let crlf = |args: &[&str]| {
        let mut command = Command::new(canon_bin());
        command
            .args(args)
            .env("CANON_INSTALL", dir.join(".canon"))
            .env("GIT_CONFIG_GLOBAL", &config)
            .current_dir(&project);
        command.output().expect("run canon")
    };
    let add = crlf(&["add", &source]);
    assert!(
        add.status.success(),
        "{}",
        String::from_utf8_lossy(&add.stderr)
    );
    let run = crlf(&["run", "."]);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "HELLO");
}

/// A package's own dependencies are pins in its `src/` like any
/// project's, so adding it reaches them: the program reads `greet`, which
/// reads `shout`, and only `greet`'s pin is written.
#[test]
fn a_package_brings_its_own_dependencies() {
    let dir = scratch("git-deps");
    let shout = dir.join("acme").join("shout");
    fs::create_dir_all(shout.join("src")).unwrap();
    fs::write(
        shout.join("src").join("loud.can"),
        r"Loud = Uppercased

Text -> Loud
  Loud = Uppercased(Text)
",
    )
    .unwrap();
    git(&shout, &["init", "--quiet", "--initial-branch=main"]);
    git(&shout, &["add", "."]);
    git(&shout, &["commit", "--quiet", "-m", "shout"]);
    git(&shout, &["tag", "v0.3.0"]);
    let greet = dir.join("acme").join("greet");
    fs::create_dir_all(greet.join("src")).unwrap();
    fs::write(
        greet.join("src").join("greeting.can"),
        r"Loud from shout

Greeting = Loud

Text -> Greeting
  Greeting = Loud(Text)
",
    )
    .unwrap();
    fs::write(
        greet.join("src").join("shout@0.3.0"),
        format!("{}\n", shout.display()),
    )
    .unwrap();
    git(&greet, &["init", "--quiet", "--initial-branch=main"]);
    git(&greet, &["add", "."]);
    git(&greet, &["commit", "--quiet", "-m", "greet"]);
    git(&greet, &["tag", "v1.0.0"]);
    let project = dir.join("app");
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(
        project.join("src/main.can"),
        r#"Greeting from greet

Run -> Nothing ! Output
  ! new Output = old Output then Greeting("hello")
"#,
    )
    .unwrap();

    let add = canon(&["add", &format!("{}@v1.0.0", greet.display())], &project);
    assert!(
        add.status.success(),
        "{}",
        String::from_utf8_lossy(&add.stderr)
    );
    assert!(
        !project.join("src/shout@0.3.0").exists(),
        "a dependency's dependency stays its own"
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
        r"Shouted = Uppercased

Text -> Shouted
  Shouted = Uppercased(Text)
",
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
        r#"Shouted from greet

Run -> Nothing ! Output
  ! new Output = old Output then Shouted("hello")
"#,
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
    assert!(
        project.join("src/greet@0.1.0").is_file(),
        "the folder is pinned under its own name"
    );
    let fetched = dir.join(".canon/deps/acme/greet@0.1.0");
    assert!(fetched.join("shouted.can").is_file(), "the folder's `src/`");
    assert!(
        fetched.join("wit/echo.wit").is_file(),
        "the folder's `wit/`"
    );
    assert!(
        !fetched.join("shouted_test.can").exists(),
        "the package's tests"
    );
    assert!(
        !fetched.join("unused.can").exists(),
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
    let dir = project("replace", "Run -> Nothing\n");
    let stale = dir.join("src/sandbox@0.0.1");
    fs::create_dir_all(&stale).expect("create stale copy");
    fs::write(stale.join("stale.can"), "Stale = Text\n").expect("write stale copy");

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
    let versions = fs::read_dir(dir.join("src"))
        .expect("read src")
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("sandbox@")
        })
        .count();
    assert_eq!(versions, 1, "one version of a package at a time");
}

#[test]
fn unknown_names_missing_tags_and_the_prelude_are_refused() {
    let dir = project("refused", "Run -> Nothing\n");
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

    for (source, message) in [
        ("greet@1.0.0", "`greet` names no `<owner>/<name>`"),
        (
            "https://example.com/acme/Say_Hi@1.0.0",
            "malformed dependency",
        ),
    ] {
        let refused = canon(&["add", source], &dir);
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(
            !refused.status.success() && stderr.contains(message),
            "stderr: {stderr}"
        );
    }

    let prelude = canon(&["add", "canon"], &dir);
    assert!(!prelude.status.success());
    assert!(
        String::from_utf8_lossy(&prelude.stderr).contains("prelude"),
        "the prelude cannot be added"
    );
    assert!(
        fs::read_dir(dir.join("src")).unwrap().count() == 1,
        "a refused add wrote something"
    );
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
        &dir.join("src/sqlite@0.1.0"),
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

const NOTES: &str = r#"Blob & Integer & Real & String & Value from sqlite.spin.sqlite.sqlite.value
Error & Io from sqlite.spin.sqlite.sqlite.error
Execute & Open from sqlite.spin.sqlite.sqlite
RowResult from sqlite.spin.sqlite.sqlite.row-result

Error -> Text
  Text = "access denied" when Error = AccessDenied
  Text = "database full" when Error = DatabaseFull
  Text = "invalid connection" when Error = InvalidConnection
  Text = "io: {Io}" when Error = Io
  Text = "no such database" when Error = NoSuchDatabase

Execute -> Notes
  Notes = Folded(
    Rows(QueryResult(Execute))
    & Line("")
    & (Line & RowResult -> Line
        = Folded(RowResult & Line & (Line & Value -> Line = "{Line}{Line(Value)};"))
      )
  )

Kept = Open
Line = Text
Notes = Text

Open -> Kept | Error
  ! Execute(Open & List() & "PRAGMA user_version")
  Kept = Open

Open -> Notes | Error
  ! Execute(Open & List() & "CREATE TABLE IF NOT EXISTS notes (body TEXT)")
  ! Execute(Open & List(Value(String("hello"))) & "INSERT INTO notes (body) VALUES (?)")
  Notes = Notes(Execute(Open & List() & "SELECT count(*), max(body) FROM notes"))

Run -> Nothing ! Output
  ! new Output = old Output then Notes(Kept(Open("notes")))

Value -> Line
  Line = "blob" when Value = Blob
  Line = "null" when Value = Null
  Line = "real" when Value = Real
  Line = "{Integer}" when Value = Integer
  Line = String when Value = String
"#;
