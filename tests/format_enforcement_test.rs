//! Formatting is a compiler phase. A divergence from canonical form is
//! told with what the checker finds, so `canon check` (and
//! `build`/`run`/`test`) reports it as an ordinary
//! `error[path:line:col]` diagnostic, fused into the same run as
//! semantic errors rather than gating in front of them. There is no
//! separate formatter command: `canon check --fix` rewrites what is
//! mechanically fixable (formatting, including sort-order violations —
//! the formatter sorts) in place, re-loads, and checks the result.

use canon::written::{format, strayed};
use std::path::PathBuf;
use std::process::Command;

/// Two spaces before `then`: line 2 diverges.
const UNFORMATTED: &str = r#"Run -> Nothing ! Output
  ! new Output = old Output  then "hello"
"#;

/// Lines out of canonical order, which says nothing of what the program
/// does: `--fix` sorts them.
const UNSORTED_LINES: &str = r#"Run -> Nothing ! Output
  ! new Output = old Output then "yes" when 1 = 1
  ! new Output = old Output then "no" when 1 != 1
"#;

fn canon_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_canon"))
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("canon_fmt_unify_{}_{}", name, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn canonical_source_has_no_format_error() {
    let canonical = format(UNFORMATTED).expect("fixture parses");
    assert!(
        strayed(&canonical).is_none(),
        "canonical form must be a fixpoint"
    );
}

#[test]
fn divergence_is_a_format_error_spanning_the_first_differing_line() {
    let err = strayed(UNFORMATTED).expect("unformatted source yields an error");
    assert!(
        err.message.contains("canon check --fix"),
        "error names the fixer, got: {}",
        err.message
    );
    assert_eq!((err.line, err.column), (2, 29), "first divergence");
}

#[test]
fn a_program_answers_in_words() {
    let laid = |source: &str| canon::written::format(source).expect("it reads");
    let laws = "  Nothing when 1 = 2\n  Text = \"no\" when 1 = 1\n";
    let words = format!("Run -> Nothing | Text\n{laws}");
    let codes = "Run -> 0 | 1\n  0 when 1 = 2\n  1 = \"no\" when 1 = 1\n";
    assert_eq!(laid(codes), words);
    assert_eq!(laid(&words), words);
}

#[test]
fn a_range_has_one_form() {
    let laid = |condition| {
        let source = format!("Fee -> IsFair\n  IsFair = ({condition})\n");
        format(&source).expect("it reads")
    };
    let range = laid("0 <= Fee <= 9");
    for same in ["Fee >= 0 & Fee <= 9", "9 >= Fee & 0 <= Fee"] {
        assert_eq!(laid(same), range, "{same}");
    }
    let apart = "Fee <= Price & Fee >= Price";
    assert!(laid(apart).contains(apart), "{}", laid(apart));
}

#[test]
fn unparseable_source_defers_to_the_checker() {
    // A parse error is the checker pipeline's diagnostic to report,
    // with its precise location — format_error stays silent.
    assert!(strayed("Nothing -> (").is_none());
}

#[test]
fn check_rejects_unformatted_source_and_fix_repairs_it() {
    let file = scratch("fixes").join("main.can");
    std::fs::write(&file, UNFORMATTED).unwrap();

    let out = Command::new(canon_bin())
        .arg("check")
        .arg(&file)
        .output()
        .expect("canon check spawns");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "unformatted file fails check");
    assert!(
        stderr.contains("main.can:2:29]") && stderr.contains("not canonically formatted"),
        "format divergence reported as a located compiler error, got:\n{stderr}"
    );
    assert!(
        stderr.contains("error(s) found."),
        "counted like any other compile error, got:\n{stderr}"
    );

    // One invocation fixes and checks: `--fix` writes the canonical
    // form, re-loads, and the same run passes.
    let out = Command::new(canon_bin())
        .args(["check", "--fix"])
        .arg(&file)
        .output()
        .expect("canon check --fix spawns");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(0),
        "--fix repairs and passes in one run, stderr:\n{stderr}"
    );
    assert!(
        stdout.contains("fixed:") && stdout.contains("All checks passed."),
        "reports the fix and the clean check, got:\n{stdout}"
    );
    let fixed = std::fs::read_to_string(&file).unwrap();
    assert_eq!(fixed, format(UNFORMATTED).unwrap(), "canonical on disk");
}

#[test]
fn fix_repairs_sort_order_violations_too() {
    let file = scratch("sorts").join("main.can");
    std::fs::write(&file, UNSORTED_LINES).unwrap();

    let out = Command::new(canon_bin())
        .args(["check", "--fix"])
        .arg(&file)
        .output()
        .expect("canon check --fix spawns");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(0),
        "sort-order violation is auto-fixed, stderr:\n{stderr}\nstdout:\n{stdout}"
    );
    let fixed = std::fs::read_to_string(&file).unwrap();
    let no = fixed.find("no").expect("first line present");
    let yes = fixed.find("yes").expect("second line present");
    assert!(no < yes, "lines sorted on disk:\n{fixed}");
}

#[test]
fn format_and_semantic_errors_report_in_one_run() {
    // Fused, not gated: a difference of format doesn't short-circuit the
    // semantic checker.
    let file = scratch("fused").join("main.can");
    std::fs::write(&file, UNFORMATTED.replace("hello", "{Shutter}")).unwrap();

    let out = Command::new(canon_bin())
        .arg("check")
        .arg(&file)
        .output()
        .expect("canon check spawns");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr.contains("not canonically formatted")
            && stderr.contains("`Shutter` is not known here"),
        "one run reports both phases, got:\n{stderr}"
    );
}

#[test]
fn fmt_is_not_a_command() {
    let out = Command::new(canon_bin())
        .args(["fmt", "main.can"])
        .output()
        .expect("canon spawns");
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("unknown command `fmt`"), "got:\n{stderr}");
}

/// A package's `*_test.can` files are unreachable from its entry, so
/// nothing loaded them and `--fix` left them non-canonical — while
/// `canon test` failed them for exactly that. One `canon check --fix`
/// over the package now covers them, and the per-file form works too:
/// a test file's entry is its tests, so it no longer trips the
/// entry-point requirement after being fixed.
#[test]
fn fix_covers_a_package_s_test_files() {
    const UNFORMATTED_TEST: &str = r"Nothing -> SumAddsOperands
  SumAddsOperands   = TestResult(1 + 2 = 3)

SumAddsOperands = TestResult
";
    let src = scratch("pkgtests").join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(
        src.join("main.can"),
        r#"Run -> Nothing ! Output
  ! new Output = old Output then "hi"
"#,
    )
    .unwrap();
    let test_file = src.join("sum_test.can");
    std::fs::write(&test_file, UNFORMATTED_TEST).unwrap();
    let pkg = src.parent().unwrap();

    let out = Command::new(canon_bin())
        .args(["check", "--fix"])
        .arg(pkg)
        .output()
        .expect("canon check --fix spawns");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(0),
        "package fix passes, stderr:\n{stderr}"
    );
    assert_eq!(
        std::fs::read_to_string(&test_file).unwrap(),
        format(UNFORMATTED_TEST).unwrap(),
        "the test file is canonical on disk"
    );

    // `canon test` agrees — the format gate it enforces is now
    // satisfied by the command it points at.
    let out = Command::new(canon_bin())
        .arg("test")
        .arg(&src)
        .output()
        .expect("canon test spawns");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(0),
        "tests run clean, stderr:\n{stderr}"
    );

    // And the per-file form exits 0 rather than demanding an entry
    // point the shape is not supposed to have.
    let out = Command::new(canon_bin())
        .arg("check")
        .arg(&test_file)
        .output()
        .expect("canon check spawns");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(0),
        "a test file is a valid unit for check, stderr:\n{stderr}"
    );
}

/// A program whose every question is asked in the shortest words, but the
/// one whose answer may be missing.
const SHORT: &str = r#"Done = Bool
IsClosed = Bool
IsLate = Bool
IsThird = Bool
Limit = Int
Live = List(Bool)

Live -> IsThird
  IsThird = (At(Live & 3) = True)

Model = Done & Limit & Title

Model & Title -> Renamed
  Renamed = Model(Model & Title)

Model -> IsClosed
  IsClosed = Done(Model)

Model -> IsLate
  IsLate = False when Done(Model) | Limit(Model) > 2
  IsLate = True when Done(Model) = False & Limit(Model) <= 2

Models = List(Model)

Models -> Pending
  Pending = Filtered(Models & IsLate(Model))

Pending = List(Model)
Renamed = Model

Run -> Nothing ! Output
  ! new Output
    = old Output
        then "{IsThird((Live = List(False)) then True)} {IsClosed(Model)}"
        then "{Length(Pending(Models = List(Model)))} {Title(Renamed(Model & Title = "b"))}"
  Model = Model(Done = False & Limit = 2 & Title = "a")

Title = Text
"#;

/// What `SHORT` says, and the longer words for it.
const LONGER: [(&str, &str); 8] = [
    (
        "Model(Model & Title)",
        "Model(Done(Model) & Limit(Model) & Title)",
    ),
    (
        "IsClosed = Done(Model)",
        "IsClosed = (Done(Model) != False)",
    ),
    ("when Done(Model) |", "when Done(Model) = True |"),
    ("Done(Model) = False &", "Done(Model) != True &"),
    ("Models & IsLate(Model))", "Models & IsLate(Model) = True)"),
    (
        "Models & IsLate(Model))",
        "Models & (Model -> Bool = IsLate(Model)))",
    ),
    (
        "Models & IsLate(Model))",
        "Models & Test = (Model -> Bool = IsLate(Model) = True))",
    ),
    ("(At(Live & 3) = True)", "(At(Live & 3) = True)"),
];

/// `canon <arguments> <file>`, its exit code and all it says.
fn canon(arguments: &[&str], file: &PathBuf) -> (Option<i32>, String) {
    let out = { Command::new(canon_bin()).args(arguments).arg(file) }
        .output()
        .expect("canon spawns");
    let said = [out.stdout, out.stderr].concat();
    (out.status.code(), String::from_utf8(said).unwrap())
}

#[test]
fn a_question_is_asked_in_one_way() {
    let file = scratch("short").join("main.can");
    for (short, long) in LONGER {
        assert_eq!(SHORT.matches(short).count(), 1, "{short}");
        std::fs::write(&file, SHORT.replace(short, long)).unwrap();
        let (code, said) = canon(&["check"], &file);
        assert_eq!(code, Some((short != long) as i32), "{long}: {said}");
        let (code, said) = canon(&["check", "--fix"], &file);
        assert_eq!(code, Some(0), "{long}: {said}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), SHORT);
    }
    let (_, said) = canon(&["run"], &file);
    assert_eq!(said, "False False\n1 b\n");
}

#[test]
fn a_law_states_a_fact_in_one_way() {
    let file = scratch("fact").join("shelf.can");
    let short = include_str!("laws/shelf.can");
    let long = short.replace(
        "  Ascending(Titles(Shelf))\n",
        "  Ascending(Titles(Shelf)) = True\n",
    );
    assert_ne!(long, short);
    std::fs::write(&file, long).unwrap();
    canon(&["check", "--fix"], &file);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), short);
}

#[test]
fn a_shape_is_said_in_one_way() {
    let file = scratch("shape").join("shape_of_a_text.can");
    let short = include_str!("runtime/shape_of_a_text.can");
    let laws = short
        .replace(" where Scheme = (\"http\" | \"https\")", "")
        .replace(
            "Text -> Scheme | Nothing\n",
            "Text -> Scheme | Nothing\n  Scheme(\"http\") = \"http\"\n  Scheme(\"https\") = \"https\"\n",
        );
    let unsorted = short.replace("(\"http\" | \"https\")", "(\"https\" | \"http\")");
    for long in [laws, unsorted] {
        assert_ne!(long, short);
        std::fs::write(&file, &long).unwrap();
        let (code, said) = canon(&["check"], &file);
        assert_eq!(code, Some(1), "{long}: {said}");
        canon(&["check", "--fix"], &file);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), short);
    }
}

#[test]
fn a_condition_is_written_in_one_way() {
    let file = scratch("condition").join("main.can");
    let short = r#"Bill = Int

Bill & Name -> Fee
  Fee = 1 when 0 < Bill < 100 & Name != ("Ada" | "Bob")
  Fee = 2 when Bill <= 0 | Bill >= 100 | Name = ("Ada" | "Bob")

Fee = Int
Name = Text

Run -> Nothing ! MonotonicClock & Output
  ! Slept(Duration = 1 min)
  ! new Output = old Output then 1.0 then 1500.0 then Fee(Bill = 3 & Name = "Eve")
"#;
    for (one, other) in [
        (
            "0 < Bill < 100 & Name != (\"Ada\" | \"Bob\")",
            "Name != (\"Ada\" | \"Bob\") & 0 < Bill < 100",
        ),
        ("Bill <= 0 | Bill >= 100", "Bill >= 100 | Bill <= 0"),
        ("Bill <= 0", "0 >= Bill"),
        ("Name != (\"Ada\" | \"Bob\")", "Name != (\"Bob\" | \"Ada\")"),
        ("Bill = 3 & Name = \"Eve\"", "Name = \"Eve\" & Bill = 3"),
        ("1 min", "60 s"),
        ("1.0 then 1500.0", "1e0 then 1.5e3"),
    ] {
        assert_eq!(short.matches(one).count(), 1, "{one}");
        std::fs::write(&file, short.replace(one, other)).unwrap();
        let (code, said) = canon(&["check"], &file);
        assert_eq!(code, Some(1), "{other}: {said}");
        let (code, said) = canon(&["check", "--fix"], &file);
        assert_eq!(code, Some(0), "{other}: {said}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), short);
    }
}
