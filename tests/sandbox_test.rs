//! `canon/sandbox`: a program compiles a `wasi:cli` command handed over
//! as base64 and runs it, its arguments in and its exit code and stdout
//! out. `canon run` serves the interface (`src/runtime/sandbox.rs`).
//! A run that never ends is cut at five seconds and comes back as the
//! run's `Err`, as does text that is not a component.

use std::fs;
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
    let dir = project(root, name, source);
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
        -> Folded(Shown(\"args:\") * (Shown * String) => Shown { `{Shown} {String}` })
        -> Print(Stdout)
    Exit -> Exited(3)
    Ok()
}
";

const SPIN: &str = "Spun = Int

Int => Spun {
    Int -> Eq(0) -> (
        * False { Int -> Sum(1) -> Spun }
        * True { Int }
    )
}

Stdout => Run {
    Spun(1)
        -> String
        -> Print(Stdout)
    Ok()
}
";

const HOG: &str = "Block = String

Int => Block {
    Int -> Eq(0) -> (
        * False { Int -> Difference(1) -> Block -> Joined(Int -> Difference(1) -> Block) }
        * True { \"0123456789abcdef\" }
    )
}

Stdout => Run {
    Block(30)
        -> Length
        -> Print(Stdout)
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
        -> Print(Stdout)
    Path(\"echo.b64\")
        -> Shown?
        -> Print(Stdout)
    Path(\"spin.b64\")
        -> Shown?
        -> Print(Stdout)
    Path(\"hog.b64\")
        -> Shown?
        -> Print(Stdout)
    Base64(\"aGVsbG8=\") -> Compiled -> (
        * Err<String> => Unit { String -> Print(Stdout) }
        * Ok<Compiled> => Unit { \"compiled\" -> Print(Stdout) }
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
         error: out of time: a run may last five seconds\n\
         error: out of memory: the heap would grow past 256 MiB\n\
         not a component: failed to parse WebAssembly module\n"
    );
}
