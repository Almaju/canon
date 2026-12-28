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
