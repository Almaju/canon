//! `canon use` and `canon upgrade`, over a `curl` of the test's own.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// What `curl` answers: an installer, or where the latest release is.
const CURL: &str = r#"#!/bin/sh
case "$*" in
  *install.sh) cat <<'END'
mkdir -p "$CANON_INSTALL/toolchains/$CANON_CHANNEL"
echo "$CANON_CHANNEL" > "$CANON_INSTALL/toolchains/$CANON_CHANNEL/canon"
END
  ;;
  *) printf %s "$LATEST" ;;
esac
"#;

/// An installation with nothing in it, and a folder to work in.
fn installation(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("canon_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    for folder in ["path", "home", "work/inner"] {
        fs::create_dir_all(root.join(folder)).unwrap();
    }
    let curl = root.join("path/curl");
    fs::write(&curl, CURL).unwrap();
    fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
    root.canonicalize().unwrap()
}

/// The code, then what is printed, then what is complained of.
fn canon(root: &Path, folder: &str, line: &str, latest: &str) -> (Option<i32>, String, String) {
    let path = std::env::var("PATH").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_canon"))
        .args(line.split(' '))
        .current_dir(root.join(folder))
        .env("CANON_INSTALL", root.join("home"))
        .env("LATEST", latest)
        .env("PATH", format!("{}:{path}", root.join("path").display()))
        .env_remove("CANON_TOOLCHAIN")
        .env_remove("CANON_RESOLVED")
        .output()
        .expect("canon spawns");
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (out.status.code(), text(&out.stdout), text(&out.stderr))
}

#[test]
fn a_folder_and_those_below_use_a_toolchain() {
    let root = installation("use");
    assert_eq!(canon(&root, "work", "use", "").1, "stable\n");
    let work = root.join("work");
    let work = work.display();
    let using = format!("Using nightly in {work} (and below).\n");
    let missing = "Toolchain 'nightly' is not installed — installing…\n";
    let told = canon(&root, "work", "use nightly", "");
    assert_eq!(told, (Some(0), format!("{missing}{using}"), String::new()));
    assert_eq!(canon(&root, "work", "use nightly", "").1, using);
    let told = canon(&root, "work/inner", "use", "").1;
    let origin = format!("nightly (canon use in {work})");
    assert_eq!(told, format!("{origin}\n\ninstalled:\n  nightly\n"));
    assert!(canon(&root, "home", "use", "").1.starts_with("stable\n"));

    let (code, _, complaint) = canon(&root, "work", "use weekly", "");
    assert_eq!(code, Some(1));
    assert!(complaint.contains("unknown toolchain `weekly`"));
}

#[test]
fn the_active_toolchain_is_renewed() {
    let root = installation("upgrade");
    let told = canon(&root, "work", "upgrade", "");
    let updating = "Updating the 'stable' toolchain…\n".to_string();
    assert_eq!(told, (Some(0), updating, String::new()));
    assert!(root.join("home/toolchains/stable/canon").is_file());

    let page = "https://github.com/almaju/canon/releases/tag/v";
    let ours = env!("CARGO_PKG_VERSION");
    let told = canon(&root, "work", "upgrade --check", &format!("{page}{ours}")).1;
    assert_eq!(told, format!("canon is up to date (v{ours})\n"));
    let told = canon(&root, "work", "upgrade --check", &format!("{page}99.0.0")).1;
    assert!(told.starts_with("A new version is available: v99.0.0 (current: "));
    let (code, _, complaint) = canon(&root, "work", "upgrade -c", "https://github.com");
    assert_eq!(code, Some(1));
    assert!(complaint.contains("no published releases found"));

    canon(&root, "work", "use nightly", "");
    let told = canon(&root, "work", "upgrade --check", "").1;
    assert!(told.starts_with("The nightly toolchain is published continuously"));
}
