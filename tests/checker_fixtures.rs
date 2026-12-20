//! Fixture-based checker tests.
//!
//! Two test functions walk `tests/checker/{ok,fail}/` and enforce one
//! expectation per fixture. The `ok` set must check cleanly, then
//! `canon build`, and `canon run` to exit 0 when it has a `Unit =>
//! Program` entry: a program the checker accepts and the code generator
//! cannot build or run is the bug (accepted = implemented). The `fail`
//! set must produce stderr that matches a sibling `.stderr` golden file
//! exactly.
//!
//! Adding a new positive test: drop an `.can` file into `ok/`.
//! Adding a new negative test:
//!   1. Drop an `.can` file into `fail/`.
//!   2. Run `CANON_UPDATE_FIXTURES=1 cargo test --test checker_fixtures`
//!      (or `just update-fixtures`) to generate the golden `.stderr`.
//!   3. Review the generated `.stderr` and commit both files.
//!
//! Updating error wording: same flow — re-run with the env var set
//! and review the diff to all affected `.stderr` files.

mod common;

use common::*;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Builds `fixture` from `dir` (a scratch copy of `tests/checker/ok`, so
/// no `build/` lands in the tree), then runs it when it has a CLI entry.
fn build_failure(dir: &Path, fixture: &Path) -> Option<String> {
    let name = fixture.file_name().unwrap();
    std::fs::copy(fixture, dir.join(name)).expect("copy fixture");
    let src = std::fs::read_to_string(fixture).expect("read fixture");
    let steps: &[&str] = match src.contains("Unit => Program") {
        true => &["build", "run"],
        false => &["build"],
    };
    steps.iter().find_map(|step| {
        let out = Command::new(canon_binary())
            .arg(step)
            .arg(name)
            .current_dir(dir)
            .env_remove("CANON_UPDATE_FIXTURES")
            .output()
            .expect("run canon");
        (!out.status.success()).then(|| {
            format!(
                "{} checks, but `canon {step}` fails:\n{}",
                fixture.display(),
                indent(
                    &format!(
                        "{}{}",
                        String::from_utf8_lossy(&out.stdout),
                        String::from_utf8_lossy(&out.stderr)
                    ),
                    "  | "
                ),
            )
        })
    })
}

#[test]
fn checker_ok_fixtures() {
    let dir = PathBuf::from("tests/checker/ok");
    let fixtures = collect_fixtures(&dir);
    assert!(
        !fixtures.is_empty(),
        "no fixtures found in `{}` — the harness should always have something to run",
        dir.display()
    );

    let scratch = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("checker_ok");
    let _ = std::fs::remove_dir_all(&scratch);
    vendor_from("tests/checker/ok", &scratch);

    let mut failures: Vec<String> = Vec::new();
    for fixture in &fixtures {
        let actual = run_check_fixture(fixture);
        if !actual.is_empty() {
            failures.push(format!(
                "{} unexpectedly produced errors:\n{}",
                fixture.display(),
                indent(&actual, "  | "),
            ));
            continue;
        }
        failures.extend(build_failure(&scratch, fixture));
    }

    if !failures.is_empty() {
        panic!(
            "{}/{} ok-fixture(s) failed:\n\n{}",
            failures.len(),
            fixtures.len(),
            failures.join("\n\n"),
        );
    }
}

#[test]
fn checker_fail_fixtures() {
    let dir = PathBuf::from("tests/checker/fail");
    let fixtures = collect_fixtures(&dir);
    assert!(
        !fixtures.is_empty(),
        "no fixtures found in `{}` — the harness should always have something to run",
        dir.display()
    );

    let mut failures: Vec<String> = Vec::new();
    for fixture in &fixtures {
        let actual = run_check_fixture(fixture);
        if actual.is_empty() {
            failures.push(format!(
                "{}: expected the checker to report errors, but it accepted the program",
                fixture.display(),
            ));
            continue;
        }
        let golden = fixture.with_extension("stderr");
        if let Err(msg) = compare_or_update_golden(&golden, &actual) {
            failures.push(msg);
        }
    }

    if !failures.is_empty() {
        panic!(
            "{}/{} fail-fixture(s) failed:\n\n{}",
            failures.len(),
            fixtures.len(),
            failures.join("\n\n"),
        );
    }
}
