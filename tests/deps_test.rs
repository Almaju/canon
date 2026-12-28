//! Dependency resolution tests.
//!
//! Each subdirectory of `tests/deps/` is a committed miniature project:
//! a `main.can` entry beside its dependencies, each an entry named
//! `<name>@<version>` (here a directory holding the package in place).
//! The `ok_*` projects must load, check, and run; the `fail_*` projects
//! must be rejected with a message naming the specific rule they break.
//! Messages are asserted by substring (not goldens) because the full
//! text contains machine-specific absolute paths for some errors.
//!
//! Binding files are recognized by shape: string-anchored constructors
//! in an interface module's `<iface>/main.can` under a versioned
//! `bindgen/` path bind to the WIT interface the path spells
//! (`ok_bindings` pins that end-to-end).

mod common;

use canon::{checker, loader};
use common::*;
use std::path::PathBuf;

fn entry(project: &str) -> PathBuf {
    PathBuf::from("tests/deps").join(project).join("main.can")
}

/// Load a fail-project and return the loader's error message.
fn load_error(project: &str) -> String {
    match loader::load_module(&entry(project)) {
        Ok(_) => panic!(
            "`tests/deps/{}` loaded successfully, expected a loader error",
            project
        ),
        Err(err) => err.message().to_string(),
    }
}

#[test]
fn vendored_package_loads_checks_and_runs() {
    let loaded = loader::load_module(&entry("ok_basic")).expect("ok_basic should load");
    let errors = checker::check(&loaded.module, loaded.entry_items_start);
    assert!(
        errors.is_empty(),
        "ok_basic should check cleanly, got: {:?}",
        errors
    );

    let out = run_canon_subcommand("run", &entry("ok_basic"), &[]);
    assert_eq!(
        out.exit_code,
        Some(0),
        "canon run failed.\nstdout:\n{}\nstderr:\n{}",
        out.stdout,
        out.stderr
    );
    assert_eq!(out.stdout, "hello!\n");
}

#[test]
fn path_derived_bindings_load_and_run() {
    // `bindgen/wasi/random@0.3.3/random/main.can` holds a
    // string-anchored constructor and nothing else — no `bindings`
    // directive. The loader derives the
    // `wasi:random/random@0.3.3` URN from the path alone
    // and reads the `get-random-u64` fragment from the constructor's
    // string body.
    //
    // The target is a real WASI interface rather than a bespoke host
    // shim, so this pins the whole path end to end: derived URN, lowered
    // import, and a live call through the embedded runtime. `main.can`
    // multiplies the draw by zero, which keeps stdout deterministic
    // while still requiring the import to resolve — a missing one is an
    // instantiation failure, not a wrong number.
    let loaded = loader::load_module(&entry("ok_bindings")).expect("ok_bindings should load");
    let seed = loaded
        .module
        .items
        .iter()
        .find_map(|item| match item {
            canon::ast::Item::Function(f)
                if f.receiver.as_ref().is_some_and(|r| r.name == "Seed") =>
            {
                f.extern_wasm.as_ref()
            }
            _ => None,
        })
        .expect("`Seed` should load as an extern binding");
    assert_eq!(
        seed.path, "wasi:random/random@0.3.3#get-random-u64",
        "the binding URN must be derived from the vendored path"
    );

    let out = run_canon_subcommand("run", &entry("ok_bindings"), &[]);
    assert_eq!(
        out.exit_code,
        Some(0),
        "canon run failed.\nstdout:\n{}\nstderr:\n{}",
        out.stdout,
        out.stderr
    );
    assert_eq!(out.stdout, "0\n");
}

#[test]
fn malformed_version_is_rejected() {
    let msg = load_error("fail_malformed");
    assert!(
        msg.contains("malformed dependency"),
        "unexpected message: {msg}"
    );
    assert!(
        msg.contains("greet@1.0_beta"),
        "message should name the offending directory: {msg}"
    );
}

/// Load a fail-project whose function-only name collision passes the
/// loader (constructor/shape families may co-declare a function name —
/// DESIGN.md § Types and Functions, resolution rule 4) and return the
/// checker's error messages. The conflict is caught by the checker's
/// duplicate-definition guard because the colliding implementations
/// share a receiver and first input, which no family may.
fn check_errors(project: &str) -> Vec<String> {
    let loaded = loader::load_module(&entry(project))
        .unwrap_or_else(|err| panic!("`tests/deps/{}` should load: {}", project, err.message()));
    checker::check(&loaded.module, loaded.entry_items_start)
        .iter()
        .map(|e| e.message().to_string())
        .collect()
}

#[test]
fn two_versions_of_a_package_are_rejected() {
    let msg = load_error("fail_two_versions");
    assert!(
        msg.contains("`greet` is needed at two versions, 1.0.0 and 1.1.0"),
        "unexpected message: {msg}"
    );
}

#[test]
fn a_binding_hiding_a_wit_stream_is_rejected() {
    // A binding to `wasi:cli/stdout`'s `func(data: stream<u8>) ->
    // future<…>` spelled `Text -> Piped | IoError` reads as an
    // ordinary string function; codegen pumps a `Stream(Text)` into
    // that import, so a string where the stage belongs would build and
    // then read garbage — after passing both check and build. The
    // vendored WIT is the only place the shape is visible, so the gap
    // is caught there.
    let msgs = check_errors("fail_stream_binding");
    assert!(
        msgs.iter()
            .any(|m| m.contains("takes a `stream`, which Canon spells `Stream<String>`")),
        "expected the stream-shape gap error, got: {msgs:?}"
    );
}

#[test]
fn a_local_type_and_a_vendored_one_share_a_name() {
    // A local folder and a vendored dep both declare `Shouted`. Each
    // file names the one it means: the entry imports the local one
    // (`Shouted from acme.greet`), `echo/echoed.can` the dep's
    // (`Shouted from greet`).
    let out = run_canon_subcommand("run", &entry("ok_shadowed"), &[]);
    assert_eq!(
        out.exit_code,
        Some(0),
        "canon run failed.\nstdout:\n{}\nstderr:\n{}",
        out.stdout,
        out.stderr
    );
    assert_eq!(out.stdout, "hello?\nhello!\n");
}

#[test]
fn two_vendored_packages_declaring_a_type_need_an_import() {
    // Two dependencies declare `Shouted`: there is no precedence
    // between packages, so the unimported name is ambiguous and the
    // error names both imports…
    let msg = load_error("fail_two_packages");
    assert!(
        msg.contains("`Shouted` is ambiguous")
            && msg.contains("`Shouted from greet`")
            && msg.contains("`Shouted from loud`"),
        "expected the two imports, got: {msg}"
    );
    // …and each file's import reaches its own package.
    let out = run_canon_subcommand("run", &entry("ok_two_packages"), &[]);
    assert_eq!(
        out.exit_code,
        Some(0),
        "canon run failed.\nstdout:\n{}\nstderr:\n{}",
        out.stdout,
        out.stderr
    );
    assert_eq!(out.stdout, "hello!\nhello!!\n");
}

#[test]
fn a_package_s_own_folder_wins_over_another_package() {
    // `rust` declares `Remark` as a variant in `lexeme.can`, beside its
    // union; `github` declares a `Remark` of its own in `remark.can`.
    // Inside `rust`, `Remark` is its own: the own folder comes before
    // any other package, and its arms sort by the name as written.
    let out = run_canon_subcommand("run", &entry("ok_own_folder_wins"), &[]);
    assert_eq!(
        out.exit_code,
        Some(0),
        "canon run failed.\nstdout:\n{}\nstderr:\n{}",
        out.stdout,
        out.stderr
    );
    assert_eq!(out.stdout, "hi!\nremark\n");
}

#[test]
fn a_vendored_type_named_like_a_prelude_one_needs_an_import() {
    // A dependency declares `Key`, as the prelude does: the unimported
    // name is ambiguous rather than silently the prelude's…
    let msg = load_error("fail_prelude_name");
    assert!(
        msg.contains("`Key` is ambiguous")
            && msg.contains("`Key from canon`")
            && msg.contains("`Key from store`"),
        "expected the two imports, got: {msg}"
    );
    // …and each file's import names the one it means.
    let out = run_canon_subcommand("run", &entry("ok_prelude_name"), &[]);
    assert_eq!(
        out.exit_code,
        Some(0),
        "canon run failed.\nstdout:\n{}\nstderr:\n{}",
        out.stdout,
        out.stderr
    );
    assert_eq!(out.stdout, "k=q\np\n");
}

// A name that a dependency's file does not write, the one its call gives, is
// the dependency's before the library's.
#[test]
fn a_name_unsaid_is_the_packages_own() {
    let out = run_canon_subcommand("run", &entry("ok_unsaid"), &[]);
    assert_eq!(out.stdout, "a\n", "{}", out.stderr);
}

// The program's own `Thread` is only a name for a text, and a dependency has a
// passage to a `Thread` of its own.
#[test]
fn a_name_is_not_given_by_a_dependency_s_passage() {
    let out = run_canon_subcommand("run", &entry("ok_name_of_its_own"), &[]);
    assert_eq!(out.stdout, "<a>\n", "{}", out.stderr);
}

// Both the package and the program say how their own name reads as Html.
#[test]
fn a_passage_from_two_modules_is_kept_once() {
    let out = run_canon_subcommand("run", &entry("ok_named_twice"), &[]);
    assert_eq!(out.stdout, "<b>x</b><i>b</i>\n", "{}", out.stderr);
}

// Moving a file changes no file's date, only its folder's.
#[test]
fn a_file_moved_in_a_dependency_is_seen() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("moved_dependency");
    let _ = std::fs::remove_dir_all(&dir);
    let package = dir.join("src/shout@0.1.0");
    std::fs::create_dir_all(&package).unwrap();
    let main = dir.join("src/main.can");
    std::fs::write(
        &main,
        r#"Loud from shout

Run -> Nothing ! Output
  ! new Output = old Output then Loud("hi")
"#,
    )
    .unwrap();
    let kept = dir.join("loud.can");
    std::fs::write(
        &kept,
        r#"Loud = Text

Text -> Loud
  Loud = "{Text}!"
"#,
    )
    .unwrap();
    std::fs::write(package.join("quiet.can"), "Quiet = Text\n").unwrap();
    let before = run_canon_subcommand("run", &main, &[]);
    assert_ne!(before.exit_code, Some(0));
    std::fs::rename(&kept, package.join("loud.can")).unwrap();
    let out = run_canon_subcommand("run", &main, &[]);
    assert_eq!(out.stdout, "hi!\n", "{}", out.stderr);
}

#[test]
fn a_dependency_is_not_laid_out_again() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("dependency_as_published");
    let package = dir.join("src/shout@0.1.0");
    std::fs::create_dir_all(&package).unwrap();
    let main = dir.join("src/main.can");
    let source = "Loud from shout\n\nRun -> Nothing ! Output\n  ! new Output = old Output then Loud(\"hi\")\n";
    std::fs::write(&main, source).unwrap();
    let published = "Loud  =  Text\n\nText -> Loud\n  Loud = \"{Text}!\"\n";
    std::fs::write(package.join("loud.can"), published).unwrap();
    let out = run_canon_subcommand("check", &main, &["--fix"]);
    assert_eq!(out.exit_code, Some(0), "{}", out.stderr);
    let left = std::fs::read_to_string(package.join("loud.can")).unwrap();
    assert_eq!(left, published);
}
