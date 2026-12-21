//! `Url -> Fetched(Client)?` reaches the network through `wasi:http/client`:
//! the component imports the standard interface, and the embedded
//! runtime's default sender carries the request. `canonc` generates
//! both the client and the relay.
//!
//! A `Request => Response` program served by `canon run --addr` is the
//! peer, so the round trip is real TCP without leaving the machine: a
//! GET whose body echoes the path, a POST that answers 201 (built from
//! its body, then from its url: any input may pipe in), and a path
//! that answers 404 — the status the `HttpError` carries. A handler
//! served on `RELAY_PORT` fetches from it too (a copy on
//! `UPSTREAM_PORT`): a webhook that answers with what it forwarded.

use std::io::Write;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Distinct from every port the other test binaries bind.
const PORT: u16 = 38441;
const RELAY_PORT: u16 = 38442;
const UPSTREAM_PORT: u16 = 38443;

fn canon() -> Command {
    Command::new(env!("CARGO_BIN_EXE_canon"))
}

fn workdir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("http-client-test");
    std::fs::create_dir_all(&dir).expect("create workdir");
    dir
}

/// `canon` generates the program with `canonc`, not the reference.
fn assert_canonc_compiles(path: &Path) {
    let loaded = canon::loader::load_module(path).expect("load");
    assert!(
        canon::codegen::canonc::generate(&loaded).is_some(),
        "canonc refused {}",
        path.display()
    );
}

/// Serve `source` on `port`; returns once the port accepts connections.
fn serve(path: &Path, source: &str, port: u16) -> Child {
    std::fs::write(path, source).expect("write server");
    let addr = format!("127.0.0.1:{port}");
    let mut child = canon()
        .args(["run", path.to_str().expect("utf-8 path"), "--addr", &addr])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn `canon run --addr`");
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if TcpStream::connect(&addr).is_ok() {
            return child;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let out = child.wait_with_output().expect("server output");
    panic!(
        "server never bound {addr}:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

const SERVER: &str = r#"Request => Response {
    Request.method() -> (
        * "POST" {
            Request.path() -> (
                * None { Body("no path") -> Response(Headers() * Status(400)) }
                * Some<String> { Body(`posted {String}`) -> Response(Headers() * Status(201)) }
            )
        }
        * String {
            Request.path() -> (
                * None { Body("no path") -> Response(Headers() * Status(400)) }
                * Some<String> {
                    String -> (
                        * "/missing" { Body("nothing here") -> Response(Headers() * Status(404)) }
                        * String { Body(`got {String}`) -> Response(Headers() * Status(200)) }
                    )
                }
            )
        }
    )
}
"#;

#[test]
fn fetched_talks_to_a_wasi_http_service() {
    let dir = workdir();
    let mut server = serve(&dir.join("server.can"), SERVER, PORT);
    let client = dir.join("client");
    std::fs::create_dir_all(&client).expect("create client dir");
    let program = format!(
        "Client * Stdout => Run {{
    Url(\"http://127.0.0.1:{PORT}/hello?x=1\")? -> Fetched(Client)? -> Print(Stdout)
    Body(\"data\")
        -> Fetched(
            Client
            * Method(\"POST\")
            * RequestHeaders(\"content-type: text/plain\")
            * Url(\"http://127.0.0.1:{PORT}/in\")?
        )?
        -> Print(Stdout)
    Url(\"http://127.0.0.1:{PORT}/url-first\")?
        -> Fetched(Body(\"\") * Client * Method(\"POST\") * RequestHeaders(\"accept: text/plain\"))?
        -> Print(Stdout)
    Url(\"http://127.0.0.1:{PORT}/missing\")? -> Fetched(Client) -> (
        * Err<HttpError> => Unit {{ HttpError -> Print(Stdout) }}
        * Ok<Fetched> => Unit {{ Fetched -> Print(Stdout) }}
    )
    Ok()
}}
"
    );
    let main = client.join("main.can");
    std::fs::write(&main, program).expect("write client");
    let fix = canon()
        .args(["check", "--fix", main.to_str().expect("utf-8 path")])
        .output()
        .expect("canon check --fix");
    assert!(
        fix.status.success(),
        "client program does not check:\n{}{}",
        String::from_utf8_lossy(&fix.stdout),
        String::from_utf8_lossy(&fix.stderr)
    );
    assert_canonc_compiles(&main);
    let out = canon()
        .args(["run", main.to_str().expect("utf-8 path")])
        .output()
        .expect("canon run");
    let _ = server.kill();
    let _ = server.wait();
    assert!(
        out.status.success(),
        "canon run failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "got /hello?x=1\nposted /in\nposted /url-first\nHTTP 404: nothing here\n"
    );
    let _ = std::io::stdout().flush();
}

#[test]
fn a_handler_fetches_while_it_answers() {
    let dir = workdir().join("relay");
    std::fs::create_dir_all(&dir).expect("create relay dir");
    let mut server = serve(&dir.join("server.can"), SERVER, UPSTREAM_PORT);
    let relay = format!(
        "Client * Request => Response {{
    Url(\"http://127.0.0.1:{UPSTREAM_PORT}/in\") -> (
        * Err<InvalidUrl> {{ Body(InvalidUrl) -> Response(Headers() * Status(500)) }}
        * Ok<Url> {{
            Request.body()
                -> String
                -> Body
                -> Fetched(Client * Method(\"POST\") * RequestHeaders(\"content-type: text/plain\") * Url)
                -> (
                    * Err<HttpError> {{ Body(HttpError) -> Response(Headers() * Status(502)) }}
                    * Ok<Fetched> {{ Body(`relayed: {{Fetched}}`) -> Response(Headers() * Status(200)) }}
                )
        }}
    )
}}
"
    );
    let main = dir.join("relay.can");
    std::fs::write(&main, &relay).expect("write relay");
    let fix = canon()
        .args(["check", "--fix", main.to_str().expect("utf-8 path")])
        .output()
        .expect("canon check --fix");
    assert!(
        fix.status.success(),
        "relay does not check:\n{}{}",
        String::from_utf8_lossy(&fix.stdout),
        String::from_utf8_lossy(&fix.stderr)
    );
    assert_canonc_compiles(&main);
    let source = std::fs::read_to_string(&main).expect("read relay");
    let mut relay = serve(&main, &source, RELAY_PORT);
    let answer = (|| -> std::io::Result<String> {
        use std::io::Read;
        let mut stream = TcpStream::connect(("127.0.0.1", RELAY_PORT))?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.write_all(
            b"POST /hook HTTP/1.1\r\nhost: localhost\r\ncontent-length: 5\r\nconnection: close\r\n\r\nissue",
        )?;
        let mut out = String::new();
        stream.read_to_string(&mut out)?;
        Ok(out)
    })();
    let _ = relay.kill();
    let _ = relay.wait();
    let _ = server.kill();
    let _ = server.wait();
    let answer = answer.expect("relay answers");
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.contains("relayed: posted /in"), "{answer}");
}

/// The client closes a request's trailers and a response body's `res`
/// future by writing `ok(…)` from a buffer of `HTTP_FUTURE_RESULT_SIZE`
/// bytes (`src/codegen/wasm/mod.rs`): the host bounds-checks the whole
/// value, so a shorter buffer at the end of memory traps. Pins that size
/// to the vendored WIT.
#[test]
fn http_futures_fit_the_buffer_the_client_writes() {
    let mut resolve = wit_parser::Resolve::default();
    let wit = Path::new(env!("CARGO_MANIFEST_DIR")).join("packages/canon/wit/wasi");
    for file in ["clocks", "random", "filesystem", "sockets", "cli", "http"] {
        resolve
            .push_path(wit.join(format!("{file}.wit")))
            .expect("vendored WIT parses");
    }
    let mut sizes = wit_parser::SizeAlign::default();
    sizes.fill(&resolve).expect("canonical layout");
    let http = resolve
        .packages
        .iter()
        .find(|(_, p)| p.name.name == "http")
        .map(|(id, _)| id)
        .expect("wasi:http");
    // The futures whose error is `wasi:http`'s `error-code`.
    let in_http = |ty: &wit_parser::Type| match ty {
        wit_parser::Type::Id(id) => matches!(
            resolve.types[*id].owner,
            wit_parser::TypeOwner::Interface(i) if resolve.interfaces[i].package == Some(http)
        ),
        _ => false,
    };
    let futures: Vec<usize> = resolve
        .types
        .iter()
        .filter_map(|(_, ty)| match &ty.kind {
            wit_parser::TypeDefKind::Future(Some(value @ wit_parser::Type::Id(id))) => {
                match &resolve.types[*id].kind {
                    wit_parser::TypeDefKind::Result(r) if r.err.as_ref().is_some_and(in_http) => {
                        Some(sizes.size(value).size_wasm32())
                    }
                    _ => None,
                }
            }
            _ => None,
        })
        .collect();
    assert!(!futures.is_empty());
    assert!(futures.iter().all(|&size| size == 40), "{futures:?}");
}
