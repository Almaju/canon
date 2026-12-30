//! End-to-end integration test for fullstack packages.
//!
//! A package whose `src/` declares the Elm triple in one file and a
//! `Request => Response` handler in another is a fullstack package —
//! entry files are discovered by *shape*, so the fixtures here use
//! arbitrary filenames on purpose. `canon run <dir> --addr` compiles
//! both entries and serves them from one process on one address: the
//! web bundle owns `/`, `/index.html`, `/canon-web.js`, and
//! `/<name>.wasm`; every other request dispatches to the server
//! component. This test drives the whole pipeline over real TCP and
//! pins that routing split.

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

#[test]
fn fullstack_serves_bundle_and_backend_on_one_address() {
    let workdir = std::env::temp_dir().join(format!("canon_fullstack_{}", std::process::id()));
    let src = workdir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(
        src.join("browser-side.can"),
        r#"Init = Model
Model = Text

Model & Msg -> Model
  Model = Msg

Model -> Html
  Html = <p>{Model}</p>

Nothing -> Init
  Init = Model("hello")
"#,
    )
    .unwrap();
    std::fs::write(
        src.join("http-side.can"),
        r#"Request -> Response
  Response = Response(Body = "api: ok" & Headers() & Status = 200) when Path(Request) = "/api"
  Response = Response(Body = "missing" & Headers() & Status = 404) when Path(Request) != "/api"
"#,
    )
    .unwrap();

    let canon_bin = PathBuf::from(env!("CARGO_BIN_EXE_canon"));
    let (mut child, addr) = common::serve(
        Command::new(&canon_bin)
            .arg("run")
            .arg(&workdir)
            .args(["--addr", common::ANY_ADDRESS]),
    );

    // The bundle's four paths come from memory: the shell, the host JS,
    // and the compiled web app (a core module, magic `\0asm`). The
    // package directory's name is the app's stem.
    let stem = workdir.file_name().unwrap().to_string_lossy().into_owned();
    for (path, marker) in [
        ("/".to_string(), "canonWebStart"),
        ("/index.html".to_string(), "canonWebStart"),
        ("/canon-web.js".to_string(), "canon-web.js"),
        (format!("/{stem}.wasm"), "\0asm"),
    ] {
        let response = get(&addr, &path).unwrap_or_else(|e| {
            let _ = child.kill();
            panic!("GET {path} failed: {e}");
        });
        assert!(
            response.starts_with("HTTP/1.1 200"),
            "GET {path}: expected HTTP 200, got:\n{response}"
        );
        assert!(
            response.contains(marker),
            "GET {path}: expected body containing {marker:?}, got:\n{response}"
        );
    }

    // Every other path dispatches to the server component.
    let response = get(&addr, "/api").unwrap_or_else(|e| {
        let _ = child.kill();
        panic!("GET /api failed: {e}");
    });
    assert!(
        response.starts_with("HTTP/1.1 200"),
        "GET /api: expected HTTP 200 from the guest, got:\n{response}"
    );
    assert!(
        response.ends_with("api: ok"),
        "GET /api: expected the guest body, got:\n{response}"
    );

    // A browser navigation the backend answers 404 gets the app's page,
    // so a reload on a client-side route lands on the app; the same
    // path fetched by code stays the backend's 404, and a navigation
    // the backend answers keeps its answer.
    for (path, accept, expected) in [
        ("/done", "text/html,application/xhtml+xml", "canonWebStart"),
        ("/done", "*/*", "missing"),
        ("/api", "text/html", "api: ok"),
    ] {
        let response = get_accepting(&addr, path, accept).unwrap_or_else(|e| {
            let _ = child.kill();
            panic!("GET {path} failed: {e}");
        });
        assert!(
            response.contains(expected),
            "GET {path} (Accept: {accept}): expected {expected:?}, got:\n{response}"
        );
    }

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&workdir);
}

/// A page with no server: the files beside its bundle are served too, and a
/// navigation that nothing answers gets the page.
#[test]
fn a_page_alone_is_served_with_the_files_beside_it() {
    let workdir = std::env::temp_dir().join(format!("canon_page_{}", std::process::id()));
    for (file, text) in [
        ("src/main.can", "Init = Model\nModel = Text\n\nModel & Msg -> Model\n  Model = Msg\n\nModel -> Html\n  Html = <p>{Model}</p>\n\nNothing -> Init\n  Init = Model(\"hello\")\n"),
        ("build/notes.css", "p { color: red }\n"),
    ] {
        let file = workdir.join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let mut canon = Command::new(env!("CARGO_BIN_EXE_canon"));
    let run = canon.arg("run").arg(&workdir);
    let (mut child, addr) = common::serve(run.args(["--addr", common::ANY_ADDRESS]));
    let answers = [
        ("/", "*/*", "200", "canonWebStart"),
        ("/notes.css", "*/*", "200", "text/css"),
        ("/done", "text/html", "200", "canonWebStart"),
        ("/done", "*/*", "404", "not found"),
    ]
    .map(|(path, accept, status, holds)| {
        let answer = get_accepting(&addr, path, accept).unwrap_or_default();
        let is_right = answer.starts_with(&format!("HTTP/1.1 {status}")) && answer.contains(holds);
        (is_right, path, answer)
    });
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&workdir);
    for (is_right, path, answer) in answers {
        assert!(is_right, "GET {path}:\n{answer}");
    }
}

/// Two files declaring the same world is not a package shape — the
/// resolver must refuse with the file list rather than pick one.
#[test]
fn conflicting_entries_are_an_error() {
    let workdir =
        std::env::temp_dir().join(format!("canon_fullstack_conflict_{}", std::process::id()));
    let src = workdir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    for name in ["first.can", "second.can"] {
        std::fs::write(
            src.join(name),
            r#"Run -> Nothing ! Output
  ! new Output = old Output then "hi"
"#,
        )
        .unwrap();
    }

    let canon_bin = PathBuf::from(env!("CARGO_BIN_EXE_canon"));
    let out = Command::new(&canon_bin)
        .arg("check")
        .arg(&workdir)
        .output()
        .expect("failed to spawn `canon check`");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "conflicting entries should fail, got:\n{stderr}"
    );
    assert!(
        stderr.contains("conflicting entries")
            && stderr.contains("first.can")
            && stderr.contains("second.can"),
        "expected both files named in the error, got:\n{stderr}"
    );

    let _ = std::fs::remove_dir_all(&workdir);
}

fn get(addr: &str, path: &str) -> std::io::Result<String> {
    get_accepting(addr, path, "*/*")
}

fn get_accepting(addr: &str, path: &str, accept: &str) -> std::io::Result<String> {
    let mut stream = TcpStream::connect(addr)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nAccept: {accept}\r\nConnection: close\r\n\r\n"
    )?;
    stream.flush()?;
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf)?;
    Ok(common::unchunked(
        String::from_utf8_lossy(&buf).into_owned(),
    ))
}
