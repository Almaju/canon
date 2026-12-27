//! `install.sh` from an archive served by a `curl` of the test's own.
#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

fn program(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// The first `canon use nightly` installs from the launcher, while it runs.
#[test]
fn the_launcher_is_replaced_while_it_runs() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("installer");
    let _ = fs::remove_dir_all(&root);
    let folder = format!("canon-nightly-{}-unknown-linux-gnu", std::env::consts::ARCH);
    program(&root.join(&folder).join("canon"), "the new one");
    let tar = Command::new("tar")
        .args(["-czf", "canon.tar.gz", &folder])
        .current_dir(&root)
        .status();
    assert!(tar.unwrap().success());
    // `curl … --output <file> <url>`: the archive has no checksum here.
    let curl = "#!/bin/sh
for url; do :; done
case \"$url\" in *.sha256) exit 22 ;; esac
while [ \"$1\" != --output ]; do shift; done
cp \"$ARCHIVE\" \"$2\"
";
    program(&root.join("path/curl"), curl);
    let home = root.join("home");
    let launcher = home.join("bin/canon");
    fs::create_dir_all(launcher.parent().unwrap()).unwrap();
    fs::copy("/bin/sleep", &launcher).unwrap();
    let mut running = Command::new(&launcher).arg("60").spawn().unwrap();
    let path = std::env::var("PATH").unwrap();
    let out = Command::new("sh")
        .arg("install.sh")
        .env("ARCHIVE", root.join("canon.tar.gz"))
        .env("CANON_CHANNEL", "nightly")
        .env("CANON_INSTALL", &home)
        .env("PATH", format!("{}:{path}", root.join("path").display()))
        .output();
    running.kill().unwrap();
    running.wait().unwrap();
    let out = out.unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert_eq!(fs::read_to_string(&launcher).unwrap(), "the new one");
}
