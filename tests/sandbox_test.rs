//! `canon/sandbox`: a program compiles a `wasi:cli` command handed over
//! as base64 and runs it, its arguments in and its exit code and stdout
//! out. `canon run` serves the interface (`src/runtime/sandbox.rs`).
//! A run that never ends is cut at thirty seconds and comes back as the
//! run's `Err`, as does text that is not a component. A library
//! component's function is called with JSON arguments, and may reach
//! the network.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn canon(args: &[&str], cwd: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_canon"))
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("run canon")
}

fn succeeded(out: Output) -> String {
    assert!(
        out.status.success(),
        "canon failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A project of one entry, at a fresh directory under `root`.
fn project(root: &Path, name: &str, source: &str) -> PathBuf {
    let dir = root.join(name);
    fs::create_dir_all(dir.join("src")).expect("create src");
    fs::write(dir.join("src/main.can"), source).expect("write entry");
    dir
}

/// The command `source` builds to, as base64.
fn guest(root: &Path, name: &str, source: &str) -> String {
    built(project(root, name, source), name)
}

/// The component the package at `dir` builds to, as base64.
fn built(dir: PathBuf, name: &str) -> String {
    succeeded(canon(&["build", "."], &dir));
    base64(&fs::read(dir.join(format!("build/{name}.wasm"))).expect("read guest"))
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

const ECHO: &str = "Shown = String

Environment * Exit * Stdout => Run {
    Environment
        -> Args
        -> folded(Shown(\"args:\") * (Shown * String) => Shown { `{Shown} {String}` })
        -> print(Stdout)
    Exit -> Exited(3)
    Ok()
}
";

const SPIN: &str = "Spun = Int

Int => Spun {
    Int -> eq(0) -> (
        * False { Int -> sum(1) -> Spun }
        * True { Int }
    )
}

Stdout => Run {
    Spun(1)
        -> String
        -> print(Stdout)
    Ok()
}
";

const HOG: &str = "Block = String

Int => Block {
    Int -> eq(0) -> (
        * False { Int -> difference(1) -> Block -> joined(Int -> difference(1) -> Block) }
        * True { \"0123456789abcdef\" }
    )
}

Stdout => Run {
    Block(30)
        -> length
        -> print(Stdout)
    Ok()
}
";

const HOST: &str = "Stdout <- canon.wasi.cli.stdout

Shown = String

Path => Result<Shown, String> {
    Path -> String -> File -> Read? -> String -> Base64 -> Compiled? -> Ran(List(\"a\" * \"b\")) -> (
        * Err<String> { Shown(`error: {String}`) -> Ok }
        * Ok<Ran> { Shown(`exit {Ran.Output.ExitCode}: {Ran.Output.Stdout}`) -> Ok }
    )
}

Stdout => Run {
    Path(\"echo.b64\")
        -> Shown?
        -> print(Stdout)
    Path(\"echo.b64\")
        -> Shown?
        -> print(Stdout)
    Path(\"spin.b64\")
        -> Shown?
        -> print(Stdout)
    Path(\"hog.b64\")
        -> Shown?
        -> print(Stdout)
    Base64(\"aGVsbG8=\") -> Compiled -> (
        * Err<String> => Unit { String -> print(Stdout) }
        * Ok<Compiled> => Unit { \"compiled\" -> print(Stdout) }
    )
    Ok()
}
";

#[test]
fn a_program_runs_a_command_in_the_sandbox() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sandbox-test-tmp");
    let _ = fs::remove_dir_all(&root);
    let host = project(&root, "host", HOST);
    fs::write(host.join("echo.b64"), guest(&root, "echo", ECHO)).expect("write echo");
    fs::write(host.join("spin.b64"), guest(&root, "spin", SPIN)).expect("write spin");
    fs::write(host.join("hog.b64"), guest(&root, "hog", HOG)).expect("write hog");
    succeeded(canon(&["add", "canon/sandbox"], &host));
    succeeded(canon(&["check", "--fix", "src/main.can"], &host));
    assert_eq!(
        succeeded(canon(&["run", "."], &host)),
        "exit 3: args: a b\n\n\
         exit 3: args: a b\n\n\
         error: out of time: a run may last thirty seconds\n\
         error: out of memory: the heap would grow past 256 MiB\n\
         not a component: failed to parse WebAssembly module\n"
    );
}

/// A library: a greeting from a name or from a person, and a page
/// fetched from an address.
fn library(root: &Path) -> PathBuf {
    let dir = root.join("lib");
    fs::create_dir_all(dir.join("src")).expect("create src");
    for (file, source) in [
        ("address.can", "Address = String\n"),
        ("age.can", "Age = Int\n"),
        ("name.can", "Name = String\n"),
        ("person.can", "Person = Age * Name\n"),
        (
            "greeting.can",
            "Greeting = String\n\nName => Greeting {\n    `hello {Name}`\n}\n\nPerson => Greeting {\n    `{Person.Name} is {Person.Age}`\n}\n",
        ),
        (
            "page.can",
            "Page = String\n\nAddress * Client => Result<Page, String> {\n    Address -> Url? -> Fetched(Client) -> (\n        * Err<HttpError> { Err(\"unreachable\") }\n        * Ok<Fetched> { Fetched -> String -> Page -> Ok }\n    )\n}\n",
        ),
    ] {
        fs::write(dir.join("src").join(file), source).expect("write library");
    }
    succeeded(canon(&["check", "--fix", "."], &dir));
    dir
}

/// Answers one request with `body`, at the address returned.
fn serve_once(body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let address = format!("http://{}/page", listener.local_addr().expect("address"));
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut request = [0; 4096];
        let _ = stream.read(&mut request);
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
    });
    address
}

const CALLER: &str = "Stdout <- canon.wasi.cli.stdout

Shown = String

Arguments * Function => Result<Shown, String> {
    File(\"lib.b64\") -> Read? -> String -> Base64 -> Compiled? -> Called(Arguments * Function) -> (
        * Err<String> { `error: {String}` -> Shown -> Ok }
        * Ok<Called> { Called -> Shown -> Ok }
    )
}

Stdout => Run {
    Shown(Arguments(\"[\\\"Ada\\\"]\") * Function(\"greeting-from-name\"))? -> print(Stdout)
    Shown(Arguments(\"[{\\\"age\\\": 36, \\\"name\\\": \\\"Ada\\\"}]\") * Function(\"greeting-from-person\"))? -> print(Stdout)
    Shown(Arguments(\"[1]\") * Function(\"greeting-from-name\"))? -> print(Stdout)
    Shown(Arguments(\"[]\") * Function(\"missing\"))? -> print(Stdout)
    Shown(Arguments(\"[\\\"ADDRESS\\\"]\") * Function(\"page\"))? -> print(Stdout)
    Ok()
}
";

#[test]
fn a_program_calls_a_library_function_in_the_sandbox() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sandbox-call-tmp");
    let _ = fs::remove_dir_all(&root);
    let host = project(
        &root,
        "host",
        &CALLER.replace("ADDRESS", &serve_once("served")),
    );
    fs::write(host.join("lib.b64"), built(library(&root), "lib")).expect("write lib");
    succeeded(canon(&["add", "canon/sandbox"], &host));
    succeeded(canon(&["check", "--fix", "src/main.can"], &host));
    assert_eq!(
        succeeded(canon(&["run", "."], &host)),
        "\"hello Ada\"\n\
         \"Ada is 36\"\n\
         error: argument `name`: expected a string\n\
         error: no function `missing`: the component exports none by that name\n\
         {\"ok\":\"served\"}\n"
    );
}
