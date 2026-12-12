//! Modules: a module is a folder, and two modules may declare the same
//! name. A name resolves in its own module first, then the rest of its
//! package, where no module takes precedence — so a name two other
//! modules declare is reached by its qualified spelling, the shortest
//! run of folders that tells it apart (`user.Id`), and by no other.
//! `tests/runtime/modules_share_a_name.can` runs the accepted case.

use std::path::PathBuf;
use std::process::Command;

fn canon_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_canon"))
}

/// Writes `files` into a fresh package `src/` and runs `canon check` on
/// it, returning (exit code, stderr).
fn check_package(name: &str, files: &[(&str, &str)]) -> (Option<i32>, String) {
    let src = std::env::temp_dir()
        .join(format!("canon_modules_{}_{}", name, std::process::id()))
        .join("src");
    let _ = std::fs::remove_dir_all(src.parent().unwrap());
    for (file, body) in files {
        let path = src.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }
    let out = Command::new(canon_bin())
        .arg("check")
        .arg(src.parent().unwrap())
        .output()
        .expect("canon check spawns");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

const TWO_IDS: [(&str, &str); 2] = [
    ("billing/id.can", "Id = Int\n"),
    ("user/id.can", "Id = String\n"),
];

#[test]
fn a_name_two_modules_declare_is_ambiguous_unqualified() {
    let main = "Unit => Program {\n    Id(42) -> Print\n    Ok()\n}\n";
    let (code, stderr) = check_package("ambiguous", &[TWO_IDS[0], TWO_IDS[1], ("main.can", main)]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    assert!(
        stderr.contains(
            "`Id` is ambiguous: more than one module declares it — write `billing.Id` or `user.Id`"
        ),
        "stderr:\n{stderr}"
    );
}

#[test]
fn a_module_reaches_its_own_declaration_unqualified() {
    let main = "Unit => Program {\n    user.Id(\"ada\")\n        -> Mention\n        -> Print\n    Ok()\n}\n";
    let mention = "Mention = String\n\nId => Mention {\n    `@{Id}`\n}\n";
    let (code, stderr) = check_package(
        "own_module",
        &[
            TWO_IDS[0],
            TWO_IDS[1],
            ("user/mention.can", mention),
            ("main.can", main),
        ],
    );
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
}

#[test]
fn qualifying_an_uncontested_name_is_an_error() {
    let main = "Unit => Program {\n    user.Id(\"ada\") -> Print\n    Ok()\n}\n";
    let (code, stderr) = check_package("uncontested", &[TWO_IDS[1], ("main.can", main)]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    assert!(
        stderr.contains(
            "`user.Id`: nothing shadows `Id`, so the plain name is its one spelling — write `Id`"
        ),
        "stderr:\n{stderr}"
    );
}

#[test]
fn the_qualifier_is_the_shortest_run_of_folders_that_tells_them_apart() {
    let files = [
        ("north/user/id.can", "Id = String\n"),
        ("south/user/id.can", "Id = Int\n"),
    ];
    let main = "Unit => Program {\n    north.user.Id(\"ada\") -> Print\n    Ok()\n}\n";
    let (code, stderr) = check_package("shortest", &[files[0], files[1], ("main.can", main)]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");

    let main = "Unit => Program {\n    user.Id(\"ada\") -> Print\n    Ok()\n}\n";
    let (code, stderr) = check_package("too_short", &[files[0], files[1], ("main.can", main)]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    assert!(
        stderr.contains("`user.Id` is ambiguous: more than one module declares it — write `north.user.Id` or `south.user.Id`"),
        "stderr:\n{stderr}"
    );
}
