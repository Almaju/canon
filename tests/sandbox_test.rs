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

const ECHO: &str = r#"Run -> Nothing ! Environment & Exit & Output
  ! Exited(3)
  ! new Output
    = old Output
        then Folded(Args(Environment) & Shown("args:") & (Shown & Text -> Shown = "{Shown} {Text}"))

Shown = Text
"#;

const SPIN: &str = r"Int -> Spun
  Spun = Int when Int = 0
  Spun = Spun(Int + 1) when Int != 0

Run -> Nothing | Text ! Output
  ! new Output = old Output then Text(Spun(1))

Spun = Int
";

const HOG: &str = r#"Block = Text

Int -> Block
  Block = "0123456789abcdef" when Int = 0
  Block = "{Block(Int - 1)}{Block(Int - 1)}" when Int != 0

Run -> Nothing ! Output
  ! new Output = old Output then Length(Block(30))
"#;

const HOST: &str = r#"Output from canon.wasi.cli.stdout

FirstLine = Text

Nothing -> FirstLine
  FirstLine = "compiled" when Compiled(Base64("aGVsbG8=")) = Compiled
  FirstLine = FirstLine(Text) when Compiled(Base64("aGVsbG8=")) = Text

Path -> Shown | Text ! Disk
  ! Shown = "error: {Text}" when Ran(Compiled(Base64(Text(Read(File(Path))))) & ("a" then "b")) = Text
  ! Shown = "exit {ExitCode(Ran)}: {Stdout(Ran)}"
    when Ran(Compiled(Base64(Text(Read(File(Path))))) & ("a" then "b")) = Ran

Run -> Nothing | Text ! Disk & Output
  ! new Output
    = old Output
        then Shown(Path("echo.b64"))
        then Shown(Path("echo.b64"))
        then Shown(Path("spin.b64"))
        then Shown(Path("hog.b64"))
        then FirstLine()

Shown = Text
"#;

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
        ("address.can", "Address = Text\n"),
        ("age.can", "Age = Int\n"),
        ("name.can", "Name = Text\n"),
        ("person.can", "Person = Age & Name\n"),
        (
            "greeting.can",
            r#"Greeting = Text

Name -> Greeting
  Greeting = "hello {Name}"

Person -> Greeting
  Greeting = "{Name(Person)} is {Age(Person)}"
"#,
        ),
        (
            "page.can",
            r#"Address -> Page | Text ! Client
  ! Page = Fetched when Fetched(Url(Address)) = Fetched
  ! Text = "unreachable" when Fetched(Url(Address)) = HttpError

Page = Text
"#,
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

const CALLER: &str = r#"Output from canon.wasi.cli.stdout

Arguments & Function -> Shown | Text ! Disk
  ! Shown = "error: {Text}"
    when Called(Compiled(Base64(Text(Read(File("lib.b64"))))) & Arguments & Function) = Text
  ! Shown = Shown(Called)
    when Called(Compiled(Base64(Text(Read(File("lib.b64"))))) & Arguments & Function) = Called

Run -> Nothing | Text ! Disk & Output
  ! new Output
    = old Output
        then Shown(Arguments("[\"Ada\"]") & Function("greeting-from-name"))
        then Shown(
               Arguments("[{{\"age\": 36, \"name\": \"Ada\"}}]")
               & Function("greeting-from-person")
             )
        then Shown(Arguments("[1]") & Function("greeting-from-name"))
        then Shown(Arguments("[]") & Function("missing"))
        then Shown(Arguments("[\"ADDRESS\"]") & Function("page"))

Shown = Text
"#;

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
