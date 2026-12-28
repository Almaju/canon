//! `Socket(Host & Port)` opens a TCP connection through
//! `wasi:sockets`: the host name is looked up, `Socket(Bytes & Socket)`
//! writes, `Received(Socket)` reads what has arrived. The peer is a std listener on
//! this machine; the failures are the `error-code` case names.

mod common;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Output};

fn run(name: &str, printed: &str) -> Output {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("tcp-socket-test")
        .join(name);
    std::fs::create_dir_all(&dir).expect("create workdir");
    let main = dir.join("main.can");
    std::fs::write(
        &main,
        format!("Run -> 0 | 1 ! Network & Output\n  ! new Output = old Output then {printed}\n"),
    )
    .expect("write program");
    let canon = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_canon"))
            .args(args)
            .arg(&main)
            .output()
            .expect("run canon")
    };
    let fix = canon(&["check", "--fix"]);
    assert!(
        fix.status.success(),
        "program does not check:\n{}{}",
        String::from_utf8_lossy(&fix.stdout),
        String::from_utf8_lossy(&fix.stderr)
    );
    common::assert_canonc_compiles(&main);
    canon(&["run"])
}

#[test]
fn a_socket_writes_then_reads_the_reply() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let peer = std::thread::spawn(move || {
        let (mut conn, _) = listener.accept().expect("accept");
        let mut got = [0u8; 5];
        conn.read_exact(&mut got).expect("read");
        conn.write_all(&got.to_ascii_uppercase()).expect("write");
        got
    });
    let out = run(
        "round-trip",
        &format!(
            "Received(Socket(Bytes = \"hello\" & Socket(Host = \"localhost\" & Port = {port})))"
        ),
    );
    assert_eq!(&peer.join().expect("peer"), b"hello");
    assert!(
        out.status.success(),
        "canon run failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "HELLO\n");
}

#[test]
fn reading_past_the_peer_closing_is_an_error() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let peer = std::thread::spawn(move || drop(listener.accept().expect("accept")));
    let out = run(
        "closed",
        &format!("Received(Socket(Host = \"127.0.0.1\" & Port = {port}))"),
    );
    peer.join().expect("peer");
    assert!(!out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stderr), "closed\n");
}

#[test]
fn connecting_names_what_went_wrong() {
    let port = TcpListener::bind("127.0.0.1:0")
        .expect("bind")
        .local_addr()
        .expect("address")
        .port();
    let out = run(
        "refused",
        &format!("Received(Socket(Host = \"127.0.0.1\" & Port = {port}))"),
    );
    assert_eq!(String::from_utf8_lossy(&out.stderr), "connection-refused\n");
    let out = run(
        "unresolvable",
        "Received(Socket(Host = \"no-such-host.invalid\" & Port = 5432))",
    );
    assert_eq!(String::from_utf8_lossy(&out.stderr), "name-unresolvable\n");
}
