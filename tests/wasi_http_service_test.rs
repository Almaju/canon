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
use std::process::{Child, Command};
use std::time::Duration;

#[test]
fn wasi_http_service_smoke() {
    let workdir = std::env::temp_dir().join(format!("canon_wasi_http_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let src_path = workdir.join("service.can");
    std::fs::write(
        &src_path,
        r#"Request -> Response
  Response = Response(Body = "created: ok" & Headers() & Status = 201)
"#,
    )
    .unwrap();

    let (mut child, addr) = serve(&src_path);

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
        r#"Request -> Response
  Response = Response(
    Body = "<h1>hi</h1>"
    & Headers(Headers(Headers() & "content-type" & "text/html") & "x-canon" & "1")
    & Status = 200
  )
"#,
    )
    .unwrap();

    let (mut child, addr) = serve(&src_path);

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
        r#"Request -> Response
  Response = Response(Body = "got GET" & Headers() & Status = 200) when Method(Request) = "GET"
  Response = Response(Body = "got POST" & Headers() & Status = 201) when Method(Request) = "POST"
  Response = Response(Body = "no {Method(Request)}" & Headers() & Status = 405)
    when Method(Request) != ("GET" | "POST")
"#,
    )
    .unwrap();

    let (mut child, addr) = serve(&src_path);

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
        r"HtmlResponse & NotFound & Segments from router

Request -> Response
  Response = HtmlResponse(<p>{Text}</p>) when Path(Request) = Path & At(Segments(Path) & 2) = Text
  Response = NotFound() when Path(Request) = Nothing
  Response = NotFound() when Path(Request) = Path & At(Segments(Path) & 2) = Nothing
",
    )
    .unwrap();
    common::vendor_from("examples/notes-api", &workdir);

    let (mut child, addr) = serve(&src_path);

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
        r"Request -> Response
  Response = Response(Body = Text(Chunks(Request)) & Headers() & Status = 200)
",
    )
    .unwrap();

    let (mut child, addr) = serve(&src_path);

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
        r#"Request -> Response
  Response = Response(Body = "hello {Header}" & Headers() & Status = 200)
    when Header(Request & "authorization") = Header
  Response = Response(Body = "who?" & Headers() & Status = 401)
    when Header(Request & "authorization") = Nothing
"#,
    )
    .unwrap();

    let (mut child, addr) = serve(&src_path);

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
        r"Request -> Response
  Response = Response(
    Chunks = Mapped(Chunks(Request) & (Text -> Text = Uppercased(Text)))
    & Headers()
    & Status = 200
  )
",
    )
    .unwrap();

    let (mut child, addr) = serve(&src_path);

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
    let (mut child, addr) = serve(&package);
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
        r#"Request -> Response ! Clock & MonotonicClock
  ! Response = Response(Body = "{Path} at {Now(Unix())}" & Headers() & Status = 200)
    when Path(Request) = Path
  ! Slept(Duration = 1)
  Response = Response(Body = "" & Headers() & Status = 404) when Path(Request) = Nothing
"#,
    )
    .unwrap();

    let command = Command::new(env!("CARGO_BIN_EXE_canon"));
    let (mut child, addr) = serve_with(command, &src_path);
    let response = send_request(&addr).unwrap_or_else(|e| {
        let _ = child.kill();
        panic!("request failed: {e}");
    });
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        response.starts_with("HTTP/1.1 200") && response.contains("\r\n\r\n/ at 2"),
        "expected the path and the clock's RFC 3339 time in the body, got:\n{response}"
    );
    let _ = std::fs::remove_dir_all(&workdir);
}

/// A handler that traps still gets its client an answer.
#[test]
fn a_handler_that_traps_answers_500() {
    let workdir = std::env::temp_dir().join(format!("canon_wasi_http_trap_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let src_path = workdir.join("service.can");
    std::fs::write(
        &src_path,
        r#"Depth = Int

Int -> Depth
  Depth = 0 when Int < 0
  Depth = 1 + Depth(Int = Int + 1) when Int >= 0

Request -> Response
  Response = Response(Body = "{Depth(1)}" & Headers() & Status = 200)
"#,
    )
    .unwrap();

    let (mut child, addr) = serve(&src_path);
    let response = send_request(&addr);
    let _ = child.kill();
    let _ = child.wait();
    let response = response.expect("an answer");
    assert!(response.starts_with("HTTP/1.1 500"), "got:\n{response}");
    let _ = std::fs::remove_dir_all(&workdir);
}

/// A handler reaches what a CLI program does: it writes a file, reads it
/// back, streams a line to stdout and asks a peer over a socket.
#[test]
fn a_handler_reaches_files_and_sockets() {
    let workdir =
        std::env::temp_dir().join(format!("canon_wasi_http_reach_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    std::thread::spawn(move || {
        while let Ok((mut conn, _)) = listener.accept() {
            let mut got = [0u8; 4];
            conn.read_exact(&mut got).expect("read");
            conn.write_all(&got.to_ascii_uppercase()).expect("write");
        }
    });
    let src_path = workdir.join("service.can");
    let note = workdir.join("note.txt");
    let note = note.display();
    std::fs::write(
        &src_path,
        format!(
            r#"Answered = Text

Nothing -> Answered | Text ! Disk & Network & Output
  ! Printed(Stream = ("asking" then "\n"))
  ! Answered = Received(
    Socket(
      Bytes = Text(Read(File = Written(Contents = "note" & Path = "{note}")))
      & Socket(Host = "127.0.0.1" & Port = {port})
    )
  )

Request -> Response ! Disk & Network & Output
  ! Response = Response(Body = Answered & Headers() & Status = 200) when Answered() = Answered
  ! Response = Response(Body = Text & Headers() & Status = 500) when Answered() = Text
"#
        ),
    )
    .unwrap();
    let fix = Command::new(env!("CARGO_BIN_EXE_canon"))
        .args(["check", "--fix"])
        .arg(&src_path)
        .status();
    assert!(fix.expect("run canon").success());

    let (mut child, addr) = serve_with(Command::new(env!("CARGO_BIN_EXE_canon")), &src_path);
    let response = send_request(&addr);
    let _ = child.kill();
    let _ = child.wait();
    let response = response.expect("a response");
    assert!(
        response.starts_with("HTTP/1.1 200") && response.ends_with("NOTE"),
        "got:\n{response}"
    );
    let _ = std::fs::remove_dir_all(&workdir);
}

/// The server of `tests/addresses/<name>.can`, in a folder of its own that
/// holds `places`, asked what `ask` asks.
fn answering(name: &str, places: &[(&str, &str)], ask: impl Fn(&str, &Path)) {
    let program = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/addresses/{name}.can"));
    let folder = format!("canon_address_{name}_{}", std::process::id());
    let folder = std::env::temp_dir().join(folder);
    std::fs::create_dir_all(&folder).unwrap();
    for (place, text) in places {
        std::fs::write(folder.join(place), text).unwrap();
    }
    let mut command = Command::new(env!("CARGO_BIN_EXE_canon"));
    command.current_dir(&folder);
    let (mut child, addr) = serve_with(command, &program);
    let asked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ask(&addr, &folder)));
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&folder);
    if let Err(panic) = asked {
        std::panic::resume_unwind(panic);
    }
}

/// What `line` (`POST /todos`) with `body` is answered: `201 {…}`.
fn asked(addr: &str, line: &str, body: &str) -> String {
    let response = send_to(addr, line, body).expect("a response");
    let (head, body) = response.split_once("\r\n\r\n").expect("a head");
    let status = head.split(' ').nth(1).expect("a status");
    format!("{status} {body}").trim_end().to_string()
}

/// How many of `count` requests at the same time are answered `status`.
fn at_once(count: usize, status: &str, ask: impl Fn(usize) -> String + Sync) -> usize {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let ask = || {
        let mut answered = 0;
        loop {
            let n = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if n >= count {
                return answered;
            }
            answered += usize::from(ask(n).starts_with(status));
        }
    };
    std::thread::scope(|threads| {
        let asking: Vec<_> = (0..20).map(|_| threads.spawn(ask)).collect();
        { asking.into_iter() }
            .map(|asking| asking.join().unwrap())
            .sum()
    })
}

#[test]
fn addresses_keep_a_table() {
    answering("todos", &[], |addr, folder| {
        assert_eq!(asked(addr, "GET /todos", ""), "200 []");
        let made = asked(addr, "POST /todos", r#"{"title":"Pain é"}"#);
        let id = { made.split('"').nth(3) }.expect("an id").to_string();
        let todo = |state: &str| format!(r#"{{"id":"{id}","state":"{state}","title":"Pain é"}}"#);
        assert_eq!(made, format!("201 {}", todo("open")));
        for malformed in [r#"{"title":""}"#, r#"{"title":3}"#, "{}", "no", ""] {
            assert_eq!(asked(addr, "POST /todos", malformed), "400", "{malformed}");
        }
        assert_eq!(asked(addr, "PUT /todos/none/done", ""), "404");
        let done = asked(addr, &format!("PUT /todos/{id}/done"), "");
        assert_eq!(done, format!("200 {}", todo("done")));
        assert_eq!(
            asked(addr, "GET /todos?all", ""),
            format!("200 [{}]", todo("done"))
        );
        assert_eq!(asked(addr, "PATCH /todos", ""), "404");

        // One set aside is hidden, and stays as it is.
        let kept = folder.join("todos.json");
        std::fs::write(&kept, format!("[{}]", todo("archived"))).unwrap();
        assert_eq!(asked(addr, &format!("PUT /todos/{id}/done"), ""), "409");
        assert_eq!(asked(addr, "GET /todos", ""), "200 []");
        assert_eq!(asked(addr, &format!("DELETE /todos/{id}"), ""), "204");
        assert_eq!(asked(addr, &format!("DELETE /todos/{id}"), ""), "404");

        // What the place asks is asked of what is read there.
        for broken in ["oops", r#"[{"id":"1","state":"open","title":""}]"#] {
            std::fs::write(&kept, broken).unwrap();
            assert_eq!(asked(addr, "GET /todos", ""), "500", "{broken}");
            assert_eq!(asked(addr, "POST /todos", r#"{"title":"x"}"#), "500");
            assert_eq!(std::fs::read_to_string(&kept).unwrap(), broken);
        }
    });
}

/// A part changes by its name, and a path asks what its type asks.
#[test]
fn addresses_change_one_part() {
    answering("notes", &[], |addr, _| {
        let note = |title: &str| format!(r#"{{"done":true,"id":"a","title":"{title}"}}"#);
        assert_eq!(asked(addr, "POST /notes", &note("avant")), "201");
        let changed = asked(addr, "PATCH /notes/a", r#"{"title":"après"}"#);
        assert_eq!(changed, format!("200 {}", note("après")));
        assert_eq!(
            asked(addr, "GET /notes", ""),
            format!("200 [{}]", note("après"))
        );
        assert_eq!(asked(addr, "GET /echo/ann", ""), "200 ann");
        assert_eq!(asked(addr, "GET /echo/abcdefg", ""), "404");
    });
}

/// None of the changes asked at the same time is lost, nor made twice.
#[test]
fn addresses_change_a_place_one_at_a_time() {
    let accounts = r#"[{"balance":50,"id":"ann"},{"balance":50,"id":"bob"}]"#;
    answering(
        "transfers",
        &[("accounts.json", accounts)],
        |addr, folder| {
            let transfer = |amount: &str, from: &str, to: &str| {
                let body =
                    format!(r#"{{"amount":{amount},"destination":"{to}","origin":"{from}"}}"#);
                asked(addr, "POST /transfers", &body)
            };
            let kept = || std::fs::read_to_string(folder.join("accounts.json")).unwrap();
            assert_eq!(transfer("10.25", "ann", "bob"), "200");
            let after = r#"[{"balance":39.75,"id":"ann"},{"balance":60.25,"id":"bob"}]"#;
            assert_eq!(kept(), after);
            assert_eq!(transfer("40", "ann", "bob"), "409");
            assert_eq!(transfer("0", "ann", "bob"), "400");
            assert_eq!(transfer("1", "ann", "ann"), "400");
            assert_eq!(transfer("1", "ann", "zoe"), "404");
            assert_eq!(kept(), after);
            at_once(60, "200", |n| match n % 2 {
                0 => transfer("7", "ann", "bob"),
                _ => transfer("7", "bob", "ann"),
            });
            let kept = kept();
            let cents = kept.split("\"balance\":").skip(1).map(|rest| {
                let end = rest.find(',').unwrap();
                (rest[..end].parse::<f64>().unwrap() * 100.0).round() as i64
            });
            assert_eq!(cents.sum::<i64>(), 10000, "{kept}");
        },
    );
}

#[test]
fn addresses_sell_no_more_than_the_shop_has() {
    let shop = r#"{"orders":[],"price":12.5,"supply":25}"#;
    answering("shop", &[("shop.json", shop)], |addr, folder| {
        let made = asked(addr, "POST /orders", r#"{"quantity":5}"#);
        assert!(made.starts_with("201 "), "{made}");
        assert_eq!(asked(addr, "POST /orders", r#"{"quantity":0}"#), "400");
        assert_eq!(asked(addr, "POST /orders", r#"{"quantity":21}"#), "409");
        let sold = at_once(40, "201", |_| {
            asked(addr, "POST /orders", r#"{"quantity":1}"#)
        });
        assert_eq!(sold, 20);
        let shop = std::fs::read_to_string(folder.join("shop.json")).unwrap();
        assert_eq!(shop.matches("\"id\"").count(), 21, "{shop}");
        let id: String = { made.split('"').nth(3) }.expect("an id").to_string();
        let refund = format!("POST /orders/{id}/refund");
        assert!(asked(addr, &refund, "").ends_with(r#""state":"refunded"}"#));
        assert_eq!(asked(addr, &refund, ""), "409");
        assert_eq!(asked(addr, "POST /orders/none/refund", ""), "404");
    });
}

#[test]
fn addresses_keep_a_number_a_text_or_a_price() {
    let places = [
        ("clicks.json", "3\n"),
        ("motto.json", "\"é\"\n"),
        ("tariff.json", " 5.5\n"),
    ];
    answering("values", &places, |addr, folder| {
        let kept = |place: &str| std::fs::read_to_string(folder.join(place)).unwrap();
        assert_eq!(asked(addr, "POST /clicks", r#"{"step":4}"#), "204");
        assert_eq!(kept("clicks.json"), "7");
        assert_eq!(asked(addr, "POST /clicks", r#"{"step":0}"#), "409");
        assert_eq!(asked(addr, "PUT /motto", r#"{"said":"\"b"}"#), "204");
        assert_eq!(kept("motto.json"), r#""é\"b""#);
        assert_eq!(asked(addr, "GET /motto", ""), "200 é\"b");
        assert_eq!(asked(addr, "POST /tariff", r#"{"price":1.25}"#), "200 6.75");
        assert_eq!(kept("tariff.json"), "6.75");
        std::fs::write(folder.join("clicks.json"), "many").unwrap();
        assert_eq!(asked(addr, "POST /clicks", r#"{"step":1}"#), "500");
    });
}

#[test]
fn addresses_answer_pages_texts_and_numbers() {
    let counter = r#"{"count":2,"label":"clicks"}"#;
    answering("pages", &[("counter.json", counter)], |addr, folder| {
        let page = send_path(addr, "/").expect("a page").to_ascii_lowercase();
        assert!(page.contains("content-type: text/html"), "{page}");
        assert_eq!(asked(addr, "GET /", ""), "200 <h1>Hello</h1>");
        assert_eq!(asked(addr, "GET /count", ""), "200 clicks: 2");
        assert_eq!(asked(addr, "GET /hello/Zo%C3%A9", ""), "200 Hello, Zoé!");
        assert_eq!(asked(addr, "GET /hello/world", ""), "200 Hello, everyone!");
        assert_eq!(asked(addr, "GET /hello", ""), "404");
        let counted = r#"200 {"count":5,"label":"clicks"}"#;
        assert_eq!(asked(addr, "POST /count", r#"{"step":3}"#), counted);
        assert_eq!(asked(addr, "POST /count", r#"{"step":-1}"#), "409");
        assert_eq!(asked(addr, "POST /count", r#"{"step":"3"}"#), "400");
        assert_eq!(asked(addr, "PUT /count/9", r#"{"label":"taps"}"#), "204");
        assert_eq!(asked(addr, "PUT /count/nine", r#"{"label":"taps"}"#), "404");
        assert_eq!(asked(addr, "PUT /count/9", "{}"), "400");
        assert_eq!(asked(addr, "GET /count", ""), "200 taps: 9");
        std::fs::remove_file(folder.join("counter.json")).unwrap();
        assert_eq!(asked(addr, "GET /count", ""), "500");
    });
}

/// `canon run --addr` on `target` (a file or a package directory), and the
/// address it listens on.
fn serve(target: &Path) -> (Child, String) {
    serve_with(Command::new(env!("CARGO_BIN_EXE_canon")), target)
}

/// `serve` through `command`, for a caller that sets its environment.
fn serve_with(mut command: Command, target: &Path) -> (Child, String) {
    command.arg("run").arg(target);
    common::serve(command.args(["--addr", common::ANY_ADDRESS]))
}

fn send_verb(addr: &str, verb: &str) -> std::io::Result<String> {
    send_line(addr, &format!("{verb} /"))
}

fn send_path(addr: &str, path: &str) -> std::io::Result<String> {
    send_line(addr, &format!("GET {path}"))
}

fn send_body(addr: &str, body: &str) -> std::io::Result<String> {
    send_to(addr, "POST /", body)
}

fn send_to(addr: &str, line: &str, body: &str) -> std::io::Result<String> {
    let mut stream = TcpStream::connect(addr)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.write_all(
        format!(
            "{line} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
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
