//! End-to-end tests for `canon install`.
//!
//! Each test stands up a temporary project directory whose `wit/`
//! directory holds one or more WIT sources (imports are declared by
//! file structure — there is no manifest), runs
//! `canon::install::install` against the project root, and asserts on
//! what landed under `bindgen/`.

use std::fs;
use std::path::{Path, PathBuf};

use canon::install;
use canon::loader;

/// Build a unique tmpdir under `target/install-test-tmp/<name>`. The
/// `target/` directory is already gitignored by Cargo, and using a
/// fresh subdirectory per test avoids the cross-process flakiness that
/// `std::env::temp_dir()` can produce when two test binaries collide.
fn tmpdir(name: &str) -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push("target");
    p.push("install-test-tmp");
    p.push(name);
    if p.exists() {
        fs::remove_dir_all(&p).expect("could not clean tmpdir");
    }
    fs::create_dir_all(&p).expect("could not create tmpdir");
    p
}

/// Copy a WIT fixture into the project under `wit/<dest>` — declaring
/// it as an import. `dest` may contain a subdirectory (a directory
/// source: `clocks/monotonic-clock.wit`).
fn vendor_wit(project_root: &Path, fixture_relative: &str, dest: &str) {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("wit")
        .join(fixture_relative);
    let dst = project_root.join("wit").join(dest);
    fs::create_dir_all(dst.parent().expect("dest has a parent")).expect("create wit dir");
    fs::copy(&src, &dst).expect("copy fixture");
}

#[test]
fn install_emits_one_file_per_interface() {
    let root = tmpdir("monotonic_clock");
    vendor_wit(&root, "monotonic-clock.wit", "monotonic-clock.wit");

    let outcome = install::install(&root).expect("install should succeed");

    // The fixture defines a single `monotonic-clock` interface within
    // the `wasi:clocks` package. Expect one binding file at the
    // snake-cased path.
    let expected_binding = root.join("bindgen/wasi/clocks@0.3.3/monotonic-clock/main.can");
    assert!(
        expected_binding.exists(),
        "expected `{}` to be written; got {:?}",
        expected_binding.display(),
        outcome.files,
    );
    assert_eq!(outcome.files, std::slice::from_ref(&expected_binding));

    let content = fs::read_to_string(&expected_binding).expect("read binding");
    // The binding file is pure source: bare function-type aliases, no
    // header. The versioned directory name carries the interface's
    // package and version, and the loader derives each declaration's
    // URN from that path (a binding file is recognized by shape).
    assert!(
        !content.contains("bindings \""),
        "no bindings header should be emitted, got:\n{content}",
    );
    assert!(
        !content.contains("extern Wasm"),
        "bindgen should not emit per-function `extern Wasm`, got:\n{content}",
    );
    // Each function is a string-anchored anonymous constructor over a
    // minted result newtype, its body naming the WIT fragment verbatim.
    assert!(content.contains("Now = Instant"));
    assert!(content.contains(
        r#"Nothing -> Now ! MonotonicClock
  "now""#
    ));
    assert!(content.contains("GetResolution = Duration"));
    assert!(content.contains(
        r#"Nothing -> GetResolution ! MonotonicClock
  "get-resolution""#
    ));
}

#[test]
fn install_accepts_directory_source() {
    // A subdirectory of `wit/` is a directory-of-WITs source (the shape
    // the vendored WASI tree uses). Installing the fixture from inside
    // one should produce the same binding as the flat-file form.
    let root = tmpdir("directory_source");
    vendor_wit(&root, "monotonic-clock.wit", "clocks/monotonic-clock.wit");

    let outcome = install::install(&root).expect("directory source should install");
    let expected = root.join("bindgen/wasi/clocks@0.3.3/monotonic-clock/main.can");
    assert!(
        expected.exists(),
        "expected `{}` to be written; got {:?}",
        expected.display(),
        outcome.files,
    );
}

#[test]
fn install_rejects_stray_file_in_wit_dir() {
    // `wit/` is a declaration: anything in it that isn't a `.wit` file,
    // a directory, or a `.wasm` component is an error, not silently
    // ignored.
    let root = tmpdir("stray_wit_entry");
    fs::create_dir_all(root.join("wit")).unwrap();
    fs::write(root.join("wit/README.txt"), "not a wit file").unwrap();

    let err = install::install(&root).expect_err("expected stray-entry error");
    let msg = err.to_string();
    assert!(
        msg.contains("README.txt") && msg.contains(".wit"),
        "error should name the stray entry and the accepted shapes; got: {msg}",
    );
}

#[test]
fn install_defers_wasm_component_entries() {
    let root = tmpdir("wasm_deferred");
    // The file's contents don't matter — `.wasm` entries are recorded
    // as skipped without being read in this slice.
    fs::create_dir_all(root.join("wit")).unwrap();
    fs::write(root.join("wit/some-lib.wasm"), b"\0asm").unwrap();

    let outcome =
        install::install(&root).expect("install should succeed even with a deferred wasm entry");
    assert!(outcome.files.is_empty());
    assert_eq!(outcome.skipped.len(), 1);
    assert!(
        outcome.skipped[0].contains("some-lib.wasm")
            && outcome.skipped[0].contains("not yet supported"),
        "skip message should name the import and explain why; got: {}",
        outcome.skipped[0],
    );
}

#[test]
fn install_on_empty_wit_dir_is_a_no_op() {
    let root = tmpdir("no_imports");
    fs::create_dir_all(root.join("wit")).unwrap();

    let outcome = install::install(&root).expect("install should succeed");
    assert!(outcome.files.is_empty());
    assert!(outcome.skipped.is_empty());

    // And no `bindgen/` directory should be created when there's nothing
    // to install — we don't want stray empty directories appearing in
    // user projects.
    assert!(!root.join("bindgen").exists());
}

#[test]
fn loader_resolves_use_against_installed_bindgen() {
    // The end-to-end story for slices 2a+2b: a user drops a WIT source
    // under `wit/`, runs `canon install` to materialize the bindings
    // under `bindgen/`, and then their program can `use` the bound
    // interface as if it were any other Canon module.
    //
    // We stand up that exact shape on disk and assert that
    // `loader::load_module` resolves the `use` line against the
    // installed binding file.
    // A uniquely-named WIT package (not one the bundled `canon`
    // already provides) so a bare reference resolves to the project's
    // `bindgen/` without colliding with the standard library.
    let root = tmpdir("loader_uses_bindgen");
    vendor_wit(&root, "widget.wit", "widget.wit");

    install::install(&root).expect("install should succeed");

    // Write a source file in src/main.can that references a name the
    // binding declares. Imports are automatic: the loader resolves
    // `spin` against the project's `bindgen/` tree by declared name,
    // pulling the whole binding file in.
    let src_dir = root.join("src");
    fs::create_dir_all(&src_dir).expect("create src/");
    let entry = src_dir.join("main.can");
    fs::write(
        &entry,
        "Run -> Nothing ! Gadget & Output\n  ! new Output = old Output then Spin()\n",
    )
    .expect("write entry");

    let result = loader::load_module(&entry).expect("loader should resolve the bindgen import");

    // The binding file declares `spin` and `wobble`, and both are loaded.
    for name in ["Spin", "Wobble"] {
        let roster = &result.stamped.roster;
        assert!(roster.contains(name), "`{name}` is loaded; got {roster}");
    }
}

#[test]
fn loader_derives_extern_urns_from_vendored_path() {
    // The slice-8 contract: an installed binding file carries no
    // directive; the path of each binding is derived
    // from the vendored path (`bindgen/wasi/clocks@<ver>/…`), with the
    // function name camel-back-converted to kebab-case.
    let root = tmpdir("patch_bare_externs");
    vendor_wit(&root, "widget.wit", "widget.wit");

    install::install(&root).expect("install should succeed");

    let src_dir = root.join("src");
    fs::create_dir_all(&src_dir).expect("create src/");
    let entry = src_dir.join("main.can");
    fs::write(
        &entry,
        "Run -> Nothing ! Gadget & Output\n  ! new Output = old Output then Spin()\n",
    )
    .expect("write entry");

    let result = loader::load_module(&entry).expect("load");

    // The binding file declares `spin` and `wobble`, each a header with the
    // name of the WIT function under it.
    for name in ["spin", "wobble"] {
        let path = format!(" example:widget/gadget@1.0.0#{name}\n");
        assert!(
            result.stamped.roster.contains(&path),
            "the full URN is derived from the vendored path; got {}",
            result.stamped.roster,
        );
    }
}

#[test]
fn loader_falls_back_to_local_when_bindgen_does_not_exist() {
    // Project with no `wit/` and no `bindgen/`. The loader must NOT
    // short-circuit on the bindgen lookup; it must continue to
    // local-relative resolution exactly as it did before slice 2b.
    let root = tmpdir("loader_falls_back");
    let src_dir = root.join("src");
    fs::create_dir_all(&src_dir).expect("create src/");
    // A local sibling file, resolved by the name → file convention.
    fs::write(src_dir.join("marker.can"), "Marker = Int\n").expect("write sibling");
    let entry = src_dir.join("main.can");
    fs::write(&entry, "Wrapped = Marker\n").expect("write entry");

    let result =
        loader::load_module(&entry).expect("loader should fall through to local resolution");
    let roster = &result.stamped.roster;
    assert!(
        roster.contains("t6:Marker;"),
        "expected `Marker` from marker.can to be loaded; got {roster}",
    );
}

/// An empty `wit/` gives no bindings, and no stray `bindgen/`.
#[test]
fn an_empty_wit_installs_nothing() {
    let root = tmpdir("no_imports");
    fs::create_dir_all(root.join("wit")).unwrap();

    let outcome = install::install(&root).expect("install should not fail");
    assert_eq!((outcome.files.len(), outcome.changed), (0, 0));
    assert!(!root.join("bindgen").exists());
}

/// Only what is missing or says something else is written: a binding in step
/// with its WIT is left alone.
#[test]
fn install_writes_what_is_not_there_yet() {
    let root = tmpdir("not_there_yet");
    vendor_wit(&root, "monotonic-clock.wit", "monotonic-clock.wit");

    let first = install::install(&root).expect("first install");
    assert_eq!((first.files.len(), first.changed), (1, 1));
    let content = fs::read_to_string(&first.files[0]).expect("read after first install");

    let second = install::install(&root).expect("second install");
    assert_eq!((&second.files, second.changed), (&first.files, 0));

    fs::write(&first.files[0], "Stale = Int\n").unwrap();
    let third = install::install(&root).expect("third install");
    assert_eq!(third.changed, 1);
    let repaired = fs::read_to_string(&first.files[0]).expect("read after third install");
    assert_eq!(repaired, content);

    let wit = root.join("wit/monotonic-clock.wit");
    let source = fs::read_to_string(&wit).unwrap();
    fs::write(&wit, source.replace("get-resolution", "get-grain")).unwrap();
    assert_eq!(install::install(&root).expect("fourth install").changed, 1);
    let renamed = fs::read_to_string(&first.files[0]).expect("read after fourth install");
    assert!(renamed.contains("get-grain"), "{renamed}");
}

/// The bindings the library ships are those its `wit/` gives, and every
/// file of it passes the check its programs do.
#[test]
fn the_library_is_what_install_writes_and_check_accepts() {
    let library = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("packages/canon");
    let root = tmpdir("library_bindings");
    copy_tree(&library.join("wit"), &root.join("wit"));
    let outcome = install::install(&root).expect("install should succeed");
    for path in &outcome.files {
        let shipped = library.join(path.strip_prefix(&root).unwrap());
        let read = |path: &Path| fs::read_to_string(path).unwrap_or_default();
        assert_eq!(read(path), read(&shipped), "{}", shipped.display());
    }
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_canon"))
        .arg("check")
        .arg(&library)
        .output()
        .expect("canon check spawns");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("create a folder");
    for entry in fs::read_dir(from).expect("read a folder").flatten() {
        match entry.path().is_dir() {
            true => copy_tree(&entry.path(), &to.join(entry.file_name())),
            false => {
                fs::copy(entry.path(), to.join(entry.file_name())).expect("copy a file");
            }
        }
    }
}
