//! End-to-end integration test for the `wasi:http/service` world.
//!
//! A Canon program whose entry is a free `(Request) => Response`
//! function compiles to a standard WebAssembly component exporting
//! `wasi:http/handler@0.3.3#handle` — the same export
//! `wasmtime serve` and any compliant WASI HTTP host instantiate. This
//! test drives the whole pipeline: compile the program, serve it via
//! `canon run --addr`, send a real HTTP request over TCP, and assert
//! the response status.
//!
//! The slice-1b contract is deliberately minimal: the handler ignores
//! the request and returns an empty 200. Request introspection and
//! response composition are slices 2–3; when they land, this test
//! grows assertions on echoed request data.

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Distinct from the ports in `http_handler_test.rs` so the test
/// binaries can run in parallel.
const TEST_PORT: u16 = 38431;
/// Separate ports per test — the tests in this binary may run
/// concurrently.
const HEADERS_TEST_PORT: u16 = 38432;
const METHOD_TEST_PORT: u16 = 38433;
const ROUTER_TEST_PORT: u16 = 38434;
const BODY_TEST_PORT: u16 = 38435;
const REQUEST_HEADER_TEST_PORT: u16 = 38436;
const STREAMED_BODY_TEST_PORT: u16 = 38437;
const NOTES_API_TEST_PORT: u16 = 38438;
const IMPORTS_TEST_PORT: u16 = 38439;

#[test]
fn wasi_http_service_smoke() {
    let workdir = std::env::temp_dir().join(format!("canon_wasi_http_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let src_path = workdir.join("service.can");
    std::fs::write(
        &src_path,
        r#"Request => Response {
    Body("created: ok") -> Response(Headers() * Status(201))
}
"#,
    )
    .unwrap();

    let addr = format!("127.0.0.1:{TEST_PORT}");
    let mut child = serve(&src_path, &addr);

    // Two sequential requests on separate connections: the second one
    // guards against per-request state corruption. The 201 pins the
    // *runtime* status from the compiled handler body, and the body
    // assertion pins the string-body path (contents stream written
    // after `task.return`, then closed — a hung/chunked response fails
    // the read).
    for attempt in 1..=2 {
        let response = send_request(&addr).unwrap_or_else(|e| {
            let _ = child.kill();
            panic!("request {attempt} failed: {e}");
        });
        assert!(
            response.starts_with("HTTP/1.1 201"),
            "request {attempt}: expected HTTP 201, got:\n{response}"
        );
        assert!(
            response.ends_with("created: ok"),
            "request {attempt}: expected the concat-built body, got:\n{response}"
        );
    }

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&workdir);
}

/// Response headers: `Headers().set(name, value)` chains compile to
/// real `[method]fields.append` calls, so the values reach the wire.
/// Pins the slice-2 headers wiring (previously `.set` silently
/// degraded to empty headers).
#[test]
fn wasi_http_service_response_headers() {
    let workdir = std::env::temp_dir().join(format!("canon_wasi_http_hdr_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let src_path = workdir.join("service.can");
    std::fs::write(
        &src_path,
        r#"Request => Response {
    Body("<h1>hi</h1>")
        -> Response(Status(200) * Headers().set("content-type" * "text/html").set("x-canon" * "1"))
}
"#,
    )
    .unwrap();

    let addr = format!("127.0.0.1:{HEADERS_TEST_PORT}");
    let mut child = serve(&src_path, &addr);

    let response = send_request(&addr).unwrap_or_else(|e| {
        let _ = child.kill();
        panic!("request failed: {e}");
    });
    let _ = child.kill();
    let _ = child.wait();
    let head = response
        .split("\r\n\r\n")
        .next()
        .unwrap_or(&response)
        .to_ascii_lowercase();
    assert!(
        head.contains("content-type: text/html"),
        "expected content-type header from Headers().set, got:\n{response}"
    );
    assert!(
        head.contains("x-canon: 1"),
        "expected second chained header, got:\n{response}"
    );
    assert!(
        response.ends_with("<h1>hi</h1>"),
        "expected the html body, got:\n{response}"
    );
    let _ = std::fs::remove_dir_all(&workdir);
}

/// Request introspection: `Request.method()` surfaces the WIT `method`
/// variant as a plain `String`, so REST verbs route via literal
/// dispatch. Pins both the static-discriminant mapping (GET/POST) and
/// the catch-all arm receiving the method name (PUT via the interned
/// static string).
#[test]
fn wasi_http_service_method_dispatch() {
    let workdir = std::env::temp_dir().join(format!("canon_wasi_http_mth_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let src_path = workdir.join("service.can");
    std::fs::write(
        &src_path,
        r#"Request => Response {
    Request.method() -> (
        * "GET" { Body("got GET") -> Response(Status(200) * Headers()) }
        * "POST" { Body("got POST") -> Response(Status(201) * Headers()) }
        * String { Body(`no {String}`) -> Response(Headers() * Status(405)) }
    )
}
"#,
    )
    .unwrap();

    let addr = format!("127.0.0.1:{METHOD_TEST_PORT}");
    let mut child = serve(&src_path, &addr);

    for (verb, expected_status, expected_body) in [
        ("GET", "200", "got GET"),
        ("POST", "201", "got POST"),
        ("PUT", "405", "no PUT"),
    ] {
        let response = send_verb(&addr, verb).unwrap_or_else(|e| {
            let _ = child.kill();
            panic!("{verb} request failed: {e}");
        });
        assert!(
            response.starts_with(&format!("HTTP/1.1 {expected_status}")),
            "{verb}: expected {expected_status}, got:\n{response}"
        );
        assert!(
            response.ends_with(expected_body),
            "{verb}: expected body `{expected_body}`, got:\n{response}"
        );
    }

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&workdir);
}

/// The `router` package builds responses through the same
/// `Response` / `Headers` constructors the handler world compiles
/// natively, from a vendored file rather than the entry. Pins the
/// package end to end: path segments read from the live request, a
/// content-typed 200, and the 404 helper.
#[test]
fn wasi_http_service_router_package() {
    let workdir = std::env::temp_dir().join(format!("canon_wasi_http_rt_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let src_path = workdir.join("service.can");
    std::fs::write(
        &src_path,
        r#"HtmlResponse * NotFound * Segments <- router

Request => Response {
    Request.path() -> (
        * None { NotFound() }
        * Some<String> {
            String -> Segments -> At(2) -> (
                * None { NotFound() }
                * Some<String> { Html(`<p>{String}</p>`) -> HtmlResponse }
            )
        }
    )
}
"#,
    )
    .unwrap();
    common::vendor_from("examples/notes-api", &workdir);

    let addr = format!("127.0.0.1:{ROUTER_TEST_PORT}");
    let mut child = serve(&src_path, &addr);

    let found = send_path(&addr, "/notes/42?x=1").unwrap_or_else(|e| {
        let _ = child.kill();
        panic!("request failed: {e}");
    });
    let missing = send_path(&addr, "/").unwrap_or_else(|e| {
        let _ = child.kill();
        panic!("request failed: {e}");
    });
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&workdir);

    assert!(found.starts_with("HTTP/1.1 200"), "got:\n{found}");
    assert!(
        found
            .to_ascii_lowercase()
            .contains("content-type: text/html"),
        "HtmlResponse sets the content type, got:\n{found}"
    );
    assert!(found.ends_with("<p>42</p>"), "got:\n{found}");
    assert!(missing.starts_with("HTTP/1.1 404"), "got:\n{missing}");
    assert!(missing.ends_with("not found"), "got:\n{missing}");
}

/// Request body: `Request.body()` is the body as a `Stream<String>`
/// (`consume-body`), pulled inside the handler and drained here into
/// the response. The instance outlives one request, so the empty and
/// the long body pin that the next request still finds a fresh one.
#[test]
fn wasi_http_service_request_body() {
    let workdir = std::env::temp_dir().join(format!("canon_wasi_http_body_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let src_path = workdir.join("service.can");
    std::fs::write(
        &src_path,
        r#"Request => Response {
    Request
        .body()
        -> String
        -> Body
        -> Response(Headers() * Status(200))
}
"#,
    )
    .unwrap();

    let addr = format!("127.0.0.1:{BODY_TEST_PORT}");
    let mut child = serve(&src_path, &addr);

    let long = "x".repeat(200_000);
    for body in ["hello world", "", long.as_str(), "again"] {
        let response = send_body(&addr, body).unwrap_or_else(|e| {
            let _ = child.kill();
            panic!("POST failed: {e}");
        });
        assert!(
            response.starts_with("HTTP/1.1 200"),
            "expected 200, got:\n{}",
            &response[..response.len().min(200)]
        );
        let (_, echoed) = response.split_once("\r\n\r\n").unwrap_or(("", ""));
        assert_eq!(
            echoed,
            body,
            "expected the body back, got {} bytes",
            echoed.len()
        );
    }

    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&workdir);
}

fn send_request(addr: &str) -> std::io::Result<String> {
    send_verb(addr, "GET")
}

/// Request headers: `Request.header(name)` is the first value of the
/// named header, `None` when the request doesn't carry it.
#[test]
fn wasi_http_service_request_header() {
    let workdir = std::env::temp_dir().join(format!("canon_wasi_http_rh_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let src_path = workdir.join("service.can");
    std::fs::write(
        &src_path,
        r#"Request => Response {
    Request.header("authorization") -> (
        * None { Body("who?") -> Response(Headers() * Status(401)) }
        * Some<String> { Body(`hello {String}`) -> Response(Headers() * Status(200)) }
    )
}
"#,
    )
    .unwrap();

    let addr = format!("127.0.0.1:{REQUEST_HEADER_TEST_PORT}");
    let mut child = serve(&src_path, &addr);

    let carried = send_header(&addr, "Authorization: Bearer abc");
    let absent = send_verb(&addr, "GET");
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&workdir);
    let carried = carried.expect("request with the header");
    let absent = absent.expect("request without the header");

    assert!(carried.starts_with("HTTP/1.1 200"), "got:\n{carried}");
    assert!(carried.ends_with("hello Bearer abc"), "got:\n{carried}");
    assert!(absent.starts_with("HTTP/1.1 401"), "got:\n{absent}");
    assert!(absent.ends_with("who?"), "got:\n{absent}");
}

/// Streamed response body: a `Chunks` (`Stream<String>`) body is pulled
/// after `task.return` and written chunk by chunk — here the request
/// body, uppercased stage by stage, larger than one host read.
#[test]
fn wasi_http_service_streamed_body() {
    let workdir = std::env::temp_dir().join(format!("canon_wasi_http_sb_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let src_path = workdir.join("service.can");
    std::fs::write(
        &src_path,
        r#"Request => Response {
    Request
        .body()
        -> Mapped((String) => String { String -> Uppercased })
        -> Chunks
        -> Response(Headers() * Status(200))
}
"#,
    )
    .unwrap();

    let addr = format!("127.0.0.1:{STREAMED_BODY_TEST_PORT}");
    let mut child = serve(&src_path, &addr);

    let sent = "abc".repeat(100_000);
    let response = send_body(&addr, &sent);
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&workdir);
    let response = response.expect("streamed request");

    assert!(
        response.starts_with("HTTP/1.1 200"),
        "got:\n{}",
        &response[..200.min(response.len())]
    );
    assert!(
        response.ends_with(&sent.to_uppercase()),
        "expected the 300 KB body uppercased, got {} bytes",
        response.len()
    );
}

/// `examples/notes-api`, served as the package it is: every route
/// answers. `/notes/1` ends in an arm piping a JSON literal into
/// `JsonResponse`, which once relabeled the literal instead of
/// constructing the response, and the handler trapped.
#[test]
fn wasi_http_service_notes_api_example() {
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/notes-api");
    let addr = format!("127.0.0.1:{NOTES_API_TEST_PORT}");
    let mut child = serve(&package, &addr);
    let [root, notes, one, missing] =
        ["/", "/notes", "/notes/1", "/notes/9"].map(|path| send_path(&addr, path));
    let _ = child.kill();
    let _ = child.wait();

    let root = root.expect("GET /");
    assert!(root.starts_with("HTTP/1.1 303"), "got:\n{root}");
    let notes = notes.expect("GET /notes");
    assert!(notes.starts_with("HTTP/1.1 200"), "got:\n{notes}");
    assert!(
        notes.ends_with(r#"{"id":2,"title":"write the docs"}]"#),
        "got:\n{notes}"
    );
    let one = one.expect("GET /notes/1");
    assert!(one.starts_with("HTTP/1.1 200"), "got:\n{one}");
    assert!(
        one.ends_with(r#"{"id":1,"title":"ship canon v1"}"#),
        "got:\n{one}"
    );
    let missing = missing.expect("GET /notes/9");
    assert!(missing.starts_with("HTTP/1.1 404"), "got:\n{missing}");
}

/// A handler reaches WASI beyond `wasi:http/types`: an async import
/// (`wait-for`, through the waitable intrinsics) and a clock read whose
/// result is decoded, both imported after the handler's fixed block.
/// The capabilities it receives sit beside the request, which it still
/// reads.
#[test]
fn wasi_http_service_imports() {
    let workdir =
        std::env::temp_dir().join(format!("canon_wasi_http_imports_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let src_path = workdir.join("service.can");
    std::fs::write(
        &src_path,
        r#"MonotonicClock * Request * SystemClock => Response {
    MonotonicClock -> Slept(1)
    Request.path() -> (
        * None { Status(404) -> Response(Body("") * Headers()) }
        * Some<String> {
            Status(200)
                -> Response(Body(`{String} at {SystemClock -> Unix -> Now -> String}`) * Headers())
        }
    )
}
"#,
    )
    .unwrap();

    let addr = format!("127.0.0.1:{IMPORTS_TEST_PORT}");
    for reference in [false, true] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_canon"));
        if reference {
            command.env("CANON_REFERENCE", "1");
        }
        let mut child = serve_with(command, &src_path, &addr);
        let response = send_request(&addr).unwrap_or_else(|e| {
            let _ = child.kill();
            panic!("request failed: {e}");
        });
        let _ = child.kill();
        let _ = child.wait();
        assert!(
            response.starts_with("HTTP/1.1 200") && response.contains("\r\n\r\n/ at 2"),
            "expected the path and the clock's RFC 3339 time in the body (reference: {reference}), got:\n{response}"
        );
    }
    let _ = std::fs::remove_dir_all(&workdir);
}

/// `canon run --addr` on `target` (a file or a package directory);
/// returns once the port accepts connections (the first request also
/// pays component compilation, hence the generous cap).
fn serve(target: &Path, addr: &str) -> Child {
    serve_with(Command::new(env!("CARGO_BIN_EXE_canon")), target, addr)
}

/// `serve` through `command`, for a caller that sets its environment.
fn serve_with(mut command: Command, target: &Path, addr: &str) -> Child {
    let mut child = command
        .arg("run")
        .arg(target)
        .arg("--addr")
        .arg(addr)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn `canon run --addr`");
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if TcpStream::connect(addr).is_ok() {
            return child;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let out = child.wait_with_output().expect("server output");
    panic!(
        "server never bound {addr}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn send_verb(addr: &str, verb: &str) -> std::io::Result<String> {
    send_line(addr, &format!("{verb} /"))
}

fn send_path(addr: &str, path: &str) -> std::io::Result<String> {
    send_line(addr, &format!("GET {path}"))
}

fn send_body(addr: &str, body: &str) -> std::io::Result<String> {
    let mut stream = TcpStream::connect(addr)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.write_all(
        format!(
            "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    Ok(common::unchunked(response))
}

fn send_header(addr: &str, header: &str) -> std::io::Result<String> {
    let mut stream = TcpStream::connect(addr)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.write_all(
        format!("GET / HTTP/1.1\r\nHost: localhost\r\n{header}\r\nConnection: close\r\n\r\n")
            .as_bytes(),
    )?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    Ok(common::unchunked(response))
}

fn send_line(addr: &str, request_line: &str) -> std::io::Result<String> {
    let mut stream = TcpStream::connect(addr)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.write_all(
        format!("{request_line} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .as_bytes(),
    )?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    Ok(common::unchunked(response))
}
