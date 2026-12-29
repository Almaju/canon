//! Exit-code threading: a Canon program calling
//! `canon/cli`'s `exit` terminates the `canon run` process with
//! that code. The stdlib wrapper rides the *real*
//! `wasi:cli/exit@0.3.3#exit-with-code` import — the
//! first narrow-int (u8) WASI binding emitted by the WIT-informed
//! extern lowering — and the runtime maps the resulting `I32Exit`
//! trap onto the process exit status.

use std::path::PathBuf;
use std::process::Command;

#[test]
fn canon_test_exit_codes() {
    // `canon test` exits 1 when any test fails and 0 when all pass —
    // the synthesised main counts failures and drives
    // `wasi:cli/exit#exit-with-code`.
    let workdir = std::env::temp_dir().join(format!("canon_test_exit_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let canon_bin = PathBuf::from(env!("CARGO_BIN_EXE_canon"));

    let failing = workdir.join("failing_test.can");
    std::fs::write(
        &failing,
        r#"BrokenMath = TestResult

Nothing -> BrokenMath
  BrokenMath = "math is broken" when 1 + 2 != 7
  BrokenMath = Nothing when 1 + 2 = 7

Nothing -> WorkingMath
  WorkingMath = TestResult(1 + 2 = 3)

WorkingMath = TestResult
"#,
    )
    .unwrap();
    let out = Command::new(&canon_bin)
        .arg("test")
        .arg(&failing)
        .output()
        .expect("canon test spawns");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("[FAIL] BrokenMath: math is broken"),
        "single-line failure banner, got:\n{stdout}"
    );
    assert!(stdout.contains("[ ok ] WorkingMath"), "got:\n{stdout}");
    assert_eq!(out.status.code(), Some(1), "failing suite exits 1");

    let passing = workdir.join("passing_test.can");
    std::fs::write(
        &passing,
        r"Nothing -> WorkingMath
  WorkingMath = TestResult(1 + 2 = 3)

WorkingMath = TestResult
",
    )
    .unwrap();
    let out = Command::new(&canon_bin)
        .arg("test")
        .arg(&passing)
        .output()
        .expect("canon test spawns");
    assert_eq!(out.status.code(), Some(0), "passing suite exits 0");

    // An equation that does not hold fails the suite, names itself and says
    // what its left side gives.
    let equations = workdir.join("equations_test.can");
    let written = "\
Age = Int

Age -> IsOld
  IsOld = (Age > 60)

Age -> Mood
  Mood = Level(Age) when Age < 12
  Mood = Name(\"old\") when Age >= 12

IsOld = Bool
Level = Int
Mood = Level | Name
Name = Text

1 + 2 = 3
1 + 2 = 4
First(List(3)) = Nothing
Int(\"7\") = MalformedInt
Int(\"x\") = 5
IsOld(Age = 3) = True
Mood(Age = 13) = Level(1)
Mood(Age = 3) = Name(\"x\")
Substring(\"hi!\" & From = 1 & To = 2) = \"hi?\"
Value(Inserted(Key = \"a\" & Map(Text & Int)() & Value = 1) & Key = \"a\") = 2
";
    std::fs::write(&equations, written).unwrap();
    let out = Command::new(&canon_bin)
        .arg("test")
        .arg(&equations)
        .output()
        .expect("canon test spawns");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("[ ok ] 1 + 2 = 3"), "got:\n{stdout}");
    for line in [
        "1 + 2 = 4: it is 3",
        "First(List(3)) = Nothing: it is 3",
        "Int(\"7\") = MalformedInt: it is 7",
        "Int(\"x\") = 5: it is MalformedInt",
        "= \"hi?\": it is \"hi",
        "Key = \"a\") = 2: it is 1",
        "Mood(Age = 3) = Name(\"x\"): it is 3",
        "Mood(Age = 13) = Level(1): it is \"old\"",
        "IsOld(Age = 3) = True: it is False",
    ] {
        assert!(stdout.contains(line), "no `{line}` in:\n{stdout}");
    }
    assert_eq!(out.status.code(), Some(1), "a false equation exits 1");

    // A named test fails with what it refuses, is handed what it touches,
    // and no name of the file is one the examples are run under. Each example
    // is shown as written, whatever the laws of the files beside.
    let mirrored = "\
List(T) -> Mirrored(T)
  Mirrored(List 1 then List 2) = Mirrored(List 2) then Mirrored(List 1)
  Mirrored(List()) = List()
  Mirrored(List(T)) = List(T)

Mirrored(T) = List(T)
";
    std::fs::write(workdir.join("mirrored.can"), mirrored).unwrap();
    let named = workdir.join("named_test.can");
    let written = "\
Clock -> LateClock
  ! LateClock = TestResult(Unix(Clock) < 0)

Equation1 = Int
LateClock = TestResult

Equation1(3) + 1 = 4
Mirrored(1 then 2) = 2 then 1
";
    std::fs::write(&named, written).unwrap();
    let out = Command::new(&canon_bin)
        .arg("test")
        .arg(&named)
        .output()
        .expect("canon test spawns");
    let said = format!(
        "running 3 test(s) from {}\n[FAIL] LateClock: \n[ ok ] Equation1(3) + 1 = 4\n\
             [ ok ] Mirrored(1 then 2) = 2 then 1\n",
        named.display()
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), said);
    assert_eq!(out.status.code(), Some(1), "a false test exits 1");

    let empty = workdir.join("empty_test.can");
    std::fs::write(
        &empty,
        "Request -> Response\n  Response = Response(Body = \"hi\" & Headers() & Status = 200)\n",
    )
    .unwrap();
    let out = Command::new(&canon_bin)
        .arg("test")
        .arg(&empty)
        .output()
        .expect("canon test spawns");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("no tests found"), "got:\n{stderr}");

    let _ = std::fs::remove_dir_all(&workdir);
}

#[test]
fn exit_code_propagates() {
    let workdir = std::env::temp_dir().join(format!("canon_exit_test_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let src_path = workdir.join("exit3.can");
    std::fs::write(
        &src_path,
        r#"Run -> Nothing ! Exit & Output
  ! Exited(3)
  ! new Output = old Output then "terminating with 3"
"#,
    )
    .unwrap();

    let canon_bin = PathBuf::from(env!("CARGO_BIN_EXE_canon"));
    let out = Command::new(&canon_bin)
        .arg("run")
        .arg(&src_path)
        .output()
        .expect("canon run spawns");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("terminating with 3"),
        "print before exit reached stdout, got:\n{stdout}"
    );
    assert_eq!(
        out.status.code(),
        Some(3),
        "exit code propagates; stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let _ = std::fs::remove_dir_all(&workdir);
}

#[test]
fn args_reach_argv() {
    // The entry takes no arguments — `wasi:cli/run.run` passes none.
    // The argument vector is fetched instead: `Environment -> Args` reads argv via
    // `wasi:cli/environment#get-arguments`, and `canon run` forwards
    // everything after the target into it.
    let workdir = std::env::temp_dir().join(format!("canon_argc_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let src_path = workdir.join("argc.can");
    std::fs::write(
        &src_path,
        r"Run -> Nothing ! Environment & Output
  ! new Output = old Output then Length(Args(Environment))
",
    )
    .unwrap();
    let canon_bin = PathBuf::from(env!("CARGO_BIN_EXE_canon"));

    // No args: `Environment -> Args -> Length` is 0, and reaching the end is exit 0.
    let out = Command::new(&canon_bin)
        .arg("run")
        .arg(&src_path)
        .output()
        .expect("canon run spawns");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "0",
        "argv is empty with no forwarded args"
    );
    assert_eq!(out.status.code(), Some(0), "reaching the end → exit 0");

    // Two forwarded args: argv length 2.
    let out = Command::new(&canon_bin)
        .arg("run")
        .arg(&src_path)
        .arg("alpha")
        .arg("beta")
        .output()
        .expect("canon run spawns");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "2",
        "forwarded args reach the program's argv; stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(0), "success is implicit");

    let _ = std::fs::remove_dir_all(&workdir);
}

#[test]
fn a_result_entry_fails_on_err() {
    // A `Result` entry that hits `Err` — through `?` or as its final
    // value — writes the error's string payload to stderr and exits 1,
    // instead of discarding the result and exiting 0.
    let workdir = std::env::temp_dir().join(format!("canon_result_entry_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let canon_bin = PathBuf::from(env!("CARGO_BIN_EXE_canon"));

    let via_try = workdir.join("via_try.can");
    std::fs::write(
        &via_try,
        r#"Run -> Nothing | Text ! Output
  ! new Output = old Output then Int("nope")
"#,
    )
    .unwrap();
    let out = Command::new(&canon_bin)
        .arg("run")
        .arg(&via_try)
        .output()
        .expect("canon run spawns");
    assert_eq!(out.status.code(), Some(1), "`?` on Err exits 1");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("expected `"),
        "the error payload reaches stderr, got:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let final_err = workdir.join("final_err.can");
    std::fs::write(
        &final_err,
        r#"Run -> Nothing | Text ! Output
  ! new Output = old Output then "start"
  Text = "ended badly"
"#,
    )
    .unwrap();
    let mut run = Command::new(&canon_bin);
    let out = run
        .arg("run")
        .arg(&final_err)
        .output()
        .expect("canon run spawns");
    assert_eq!(out.status.code(), Some(1), "an Err final value exits 1");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "start\n");
    assert_eq!(String::from_utf8_lossy(&out.stderr), "ended badly\n");

    // An error of its own type leaves through the `String` constructor
    // the program declares for it.
    let typed_err = workdir.join("typed_err.can");
    std::fs::write(
        &typed_err,
        r#"Failure = Missing | Seconds

Failure -> Text
  Text = "missing" when Failure = Missing
  Text = "timed out after {Seconds}s" when Failure = Seconds

Int -> Report | Failure
  Failure = Seconds(Int) when Int > 5
  Report = "waited {Int}s" when Int <= 5

Report = Text

Run -> Nothing ! Output
  ! new Output = old Output then Report(2) then Report(9)

Seconds = Int
"#,
    )
    .unwrap();
    let out = Command::new(&canon_bin)
        .arg("run")
        .arg(&typed_err)
        .output()
        .expect("canon run spawns");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "waited 2s\n");
    assert_eq!(String::from_utf8_lossy(&out.stderr), "timed out after 9s\n");
    assert_eq!(out.status.code(), Some(1), "a typed Err exits 1");
}

#[test]
fn eprint_writes_to_stderr() {
    let workdir = std::env::temp_dir().join(format!("canon_eprint_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let program = workdir.join("eprint.can");
    std::fs::write(
        &program,
        r#"Run -> Nothing ! Errors & Output
  ! new Errors = old Errors then "err" then 7
  ! new Output = old Output then "out"
"#,
    )
    .unwrap();
    let out = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_canon")))
        .arg("run")
        .arg(&program)
        .output()
        .expect("canon run spawns");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "out\n");
    assert_eq!(String::from_utf8_lossy(&out.stderr), "err\n7\n");
    assert_eq!(out.status.code(), Some(0));
}

#[test]
fn an_error_chosen_by_the_entry_exits_1() {
    let workdir = std::env::temp_dir().join(format!("canon_err_exit_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();
    let src_path = workdir.join("chosen.can");
    std::fs::write(
        &src_path,
        r#"Run -> Nothing | Text
  Text = "no" when 1 = 1
"#,
    )
    .unwrap();
    let mut run = Command::new(env!("CARGO_BIN_EXE_canon"));
    let out = run.arg("run").arg(&src_path).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stderr), "no\n");
    assert_eq!(out.status.code(), Some(1));
    let _ = std::fs::remove_dir_all(&workdir);
}

/// `canon test` writes the `Run` of a test file: one there is refused where
/// it is written.
#[test]
fn a_run_in_a_test_file_is_refused_where_it_is() {
    let folder = std::env::temp_dir().join(format!("canon_own_run_{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("own_test.can");
    let source = "Greeting = Text\n\nRun -> Nothing ! Output\n  ! new Output = old Output then Greeting(\"hi\")\n";
    std::fs::write(&file, source).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_canon"))
        .arg("test")
        .arg(&file)
        .output()
        .expect("canon test spawns");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(":3:1]: test files must not declare a `Run`"),
        "got:\n{stderr}"
    );
    assert_eq!(out.status.code(), Some(1));
}
