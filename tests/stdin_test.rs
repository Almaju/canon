//! `Stdin -> Read` is `wasi:cli/stdin`'s byte stream as a `Stream<String>`.
//!
//! The binding's WIT shape is `tuple<stream<u8>, future<result<_,
//! error-code>>>`; Canon spells it `Stdin => Result<Read, IoError>` with
//! `Read = Stream<String>`, and `canonc/src/flows/` reads a chunk per
//! pull. These pin the stream against real pipes:
//! drained whole, pulled chunk by chunk, an input longer than one read,
//! nothing, and pumped straight to stdout through `Printed`.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

fn canon_run(name: &str, program: &str) -> Child {
    let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    path.push("target");
    path.push("stdin-test");
    // One directory per program: a sibling `.can` in the same directory
    // would be discovered as part of the program.
    path.push(name);
    std::fs::create_dir_all(&path).expect("create tmpdir");
    path.push("main.can");
    std::fs::write(&path, program).expect("write program");
    Command::new(env!("CARGO_BIN_EXE_canon"))
        .args(["run", path.to_str().expect("utf-8 path")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn canon run")
}

fn run_with_stdin(name: &str, program: &str, input: &[u8]) -> String {
    let mut child = canon_run(name, program);
    // Written from a thread: a program that pumps stdin to stdout
    // (`Printed`) fills the stdout pipe while the input is still
    // going in, and `wait_with_output` drains stdout only afterwards.
    let mut stdin = child.stdin.take().expect("piped stdin");
    let input = input.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let out = child.wait_with_output().expect("canon run");
    writer.join().expect("stdin writer").expect("write stdin");
    assert!(
        out.status.success(),
        "canon run failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("utf-8 stdout")
}

const LINES: &str = r#"FirstLine = Text

Read -> FirstLine
  FirstLine = "empty" when First(Sorted(Lines(Text(Read)))) = Nothing
  FirstLine = Text when First(Sorted(Lines(Text(Read)))) = Text

Run -> Nothing | Text ! Input & Output
  ! new Output = old Output then FirstLine(Read(Input)) then Length(Lines(Text(Read(Input))))
"#;

const LENGTH: &str = r"Run -> Nothing | Text ! Input & Output
  ! new Output = old Output then Length(Text(Read(Input)))
";

#[test]
fn stdin_lines_are_a_list_of_strings() {
    // The second `Stdin -> Read` finds the stream already drained: an empty
    // string, one (empty) line.
    assert_eq!(
        run_with_stdin("lines", LINES, b"pear\napple\nfig"),
        "apple\n1\n"
    );
}

#[test]
fn stdin_longer_than_one_chunk_is_read_whole() {
    let input = vec![b'x'; 300_000];
    assert_eq!(run_with_stdin("long", LENGTH, &input), "300000\n");
}

#[test]
fn empty_stdin_is_the_empty_string() {
    assert_eq!(run_with_stdin("empty", LENGTH, b""), "0\n");
}

const UPPER: &str = r"Run -> Nothing | Text ! Input & Output
  ! new Output = old Output then Text(Mapped(Read(Input) & (Text -> Text = Uppercased(Text))))
";

const FIRST_CHUNK: &str = r#"FirstChunk = Text

Read -> FirstChunk
  FirstChunk = "none" when First(Taken(Read & 1)) = Nothing
  FirstChunk = Text when First(Taken(Read & 1)) = Text

Run -> Nothing | Text ! Input & Output
  ! new Output = old Output then FirstChunk(Read(Input))
"#;

const TOTAL: &str = r"Run -> Nothing | Text ! Input & Output
  ! new Output
    = old Output
        then Folded(Read(Input) & Total = 0 & (Text & Total -> Total = Total + Length(Text)))

Total = Int
";

#[test]
fn stdin_chunks_map_before_the_drain() {
    assert_eq!(
        run_with_stdin("upper", UPPER, b"hello\nworld"),
        "HELLO\nWORLD\n"
    );
}

#[test]
fn stdin_pulls_one_chunk_at_a_time() {
    assert_eq!(run_with_stdin("first", FIRST_CHUNK, b"hi"), "hi\n");
    assert_eq!(run_with_stdin("first-empty", FIRST_CHUNK, b""), "none\n");
}

#[test]
fn stdin_folds_over_every_chunk() {
    let input = vec![b'x'; 300_000];
    assert_eq!(run_with_stdin("total", TOTAL, &input), "300000\n");
}

#[test]
fn a_piece_is_answered_before_the_input_ends() {
    let mut child = canon_run("live", FIRST_CHUNK);
    let mut stdin = child.stdin.take().expect("piped stdin");
    stdin.write_all(b"hi").expect("write stdin");
    let mut said = String::new();
    let mut stdout = child.stdout.take().expect("piped stdout");
    stdout.read_to_string(&mut said).expect("read stdout");
    assert_eq!(said, "hi\n");
    assert!(child.wait().expect("canon run").success());
    drop(stdin);
}

const CAPTURES: &str = r#"Counter = Int
Limit = Int

Limit & Mark -> Shown
  Shown = Text(
    Mapped(
      Unfolded(
        Counter = 1
        & (Counter -> Step | Nothing
            Nothing when Counter > Limit
            Step = Step(Counter = Counter + 1 & Line = "{Counter}{Mark}") when Counter <= Limit
          )
      )
      & (Text -> Text = "<{Mark}{Text}>")
    )
  )

Line = Text
Mark = Text

Run -> Nothing ! Output
  ! new Output
    = old Output
        then Shown(Limit = 3 & Mark = "!")
        then Text(
               Mapped(
                 Taken(Naturals & 2)
                 & (Text -> Text = "[{Text}{Shown(Limit = Length(Text) & Mark = Text)}]")
               )
             )
  Naturals = Unfolded(
    Counter = 1
    & (Counter -> Step | Nothing = Step(Counter = Counter + 1 & Line = "{Counter}"))
  )

Shown = Text
Step = Counter & Line
"#;

#[test]
fn a_step_of_a_stream_reads_the_names_around_it() {
    assert_eq!(
        run_with_stdin("captures", CAPTURES, b""),
        "<!1!><!2!><!3!>\n[1<111>][2<212>]\n"
    );
}

const PIPE: &str = r"Run -> Nothing | Text ! Input & Output
  ! Printed(Read(Input))
";

const LOUD_PIPE: &str = r#"Loud = Text

Run -> Nothing | Text ! Input & Output
  ! Printed(Mapped(Read(Input) & (Text -> Loud = "{Text}!")))
"#;

#[test]
fn stdin_pumps_to_stdout_a_chunk_at_a_time() {
    let input = vec![b'x'; 300_000];
    assert_eq!(
        run_with_stdin("pipe", PIPE, &input).len(),
        300_000,
        "every byte comes back, no newline appended"
    );
    assert_eq!(run_with_stdin("pipe-empty", PIPE, b""), "");
    // One small write is one chunk.
    assert_eq!(
        run_with_stdin("loud-pipe", LOUD_PIPE, b"hello\nworld"),
        "hello\nworld!"
    );
}
