//! `canon run` on a component `canon build` wrote runs it as is: the
//! sources may be gone, nothing is compiled again.

use std::path::PathBuf;
use std::process::Command;

#[test]
fn canon_run_runs_a_built_component_without_its_sources() {
    let canon = PathBuf::from(env!("CARGO_BIN_EXE_canon"));
    let package = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("run-built/greet");
    let _ = std::fs::remove_dir_all(&package);
    std::fs::create_dir_all(package.join("src")).expect("create package");
    std::fs::write(
        package.join("src/main.can"),
        r#"Run -> Nothing ! Output
  ! new Output = old Output then "built once"
"#,
    )
    .expect("write source");
    let built = Command::new(&canon)
        .arg("build")
        .arg(&package)
        .output()
        .expect("canon build");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    std::fs::remove_dir_all(package.join("src")).expect("remove sources");

    let out = Command::new(&canon)
        .arg("run")
        .arg(package.join("build/greet.wasm"))
        .output()
        .expect("canon run");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "built once\n");
}

/// A handler that reads no body asks the host for none, though the file of
/// `Request` binds what reads one.
#[test]
fn a_component_imports_only_what_its_entry_reaches() {
    let package = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("run-built/hello");
    let _ = std::fs::remove_dir_all(&package);
    std::fs::create_dir_all(package.join("src")).expect("create package");
    std::fs::write(
        package.join("src/main.can"),
        r#"Request -> Response
  Response = Response(Body = "hello" & Headers() & Status = 200)
"#,
    )
    .expect("write source");
    let built = Command::new(env!("CARGO_BIN_EXE_canon"))
        .arg("build")
        .arg(&package)
        .output()
        .expect("canon build");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let component = std::fs::read(package.join("build/hello.wasm")).expect("the component");
    assert!(!String::from_utf8_lossy(&component).contains("consume-body"));
}
