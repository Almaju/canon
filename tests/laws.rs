//! Programs written with laws alone: no constructor of `tests/laws/*.can`
//! has a body. The compiler finds the bodies, the program runs on both
//! backends, and an independent Rust collection judges what it prints.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

fn write(name: &str, laws: &str, main: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("main.can");
    // Equations come last.
    let (declared, laws) = laws.trim().rsplit_once("\n\n").unwrap();
    let source = format!("{declared}\n\n{main}\n\n{laws}\n");
    std::fs::write(&path, canon::formatter::format(&source).unwrap()).unwrap();
    path
}

fn lines(name: &str, laws: &str, main: &str) -> Vec<String> {
    let path = write(name, laws, main);
    let loaded = canon::loader::load_module(&path).unwrap();
    assert!(
        canon::codegen::canonc::generate(&loaded).is_some(),
        "{name} fell back to the reference"
    );
    let run = |reference: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_canon"));
        cmd.arg("run").arg(&path).env_remove("CANON_REFERENCE");
        if reference {
            cmd.env("CANON_REFERENCE", "1");
        }
        let out = cmd.output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{name}: {err}");
        String::from_utf8(out.stdout).unwrap()
    };
    let printed = run(false);
    assert_eq!(printed, run(true), "{name}: the backends disagree");
    printed.lines().map(str::to_string).collect()
}

// A file of the prelude read as a program: the family it shares with
// `contains.can` comes along.
fn prelude(laws: &str) -> String {
    let contains = include_str!("../packages/canon/src/contains.can");
    let contains = contains.replace("Contains = Bool\n\n", "");
    let (declared, laws) = laws.trim().rsplit_once("\n\n").unwrap();
    format!("{declared}\n\n{}\n\n{laws}\n", contains.trim())
}

fn random(seed: &mut u32, below: u32) -> u32 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    (*seed >> 16) % below
}

fn main_of(steps: &[String]) -> String {
    format!("Stdout => Run {{\n{}    Ok()\n}}", steps.concat())
}

fn json<T: std::fmt::Display>(all: impl IntoIterator<Item = T>) -> String {
    let all = all.into_iter().map(|v| v.to_string()).collect::<Vec<_>>();
    format!("[{}]", all.join(","))
}

// Preorder: the size, what the node holds, then its children.
fn sound(tokens: &mut std::str::SplitWhitespace, gap: i32, held: usize) -> i32 {
    match tokens.next().unwrap() {
        "." => 0,
        "leaf" => 1,
        size => {
            for _ in 0..held {
                tokens.next().unwrap();
            }
            let a = sound(tokens, gap, held);
            let b = sound(tokens, gap, held);
            assert!((a - b).abs() <= gap, "unbalanced");
            assert_eq!(size.parse(), Ok(a.max(b) + 1), "stale size");
            a.max(b) + 1
        }
    }
}

#[test]
fn an_agenda_is_a_balanced_tree_that_keeps_the_first_booking() {
    let shape = r#"Booked = String

Report = String

Shape = String

(Agenda<Int, Int>) => Report {
    `{Agenda -> Slots -> Json}/{Agenda -> Task(Slot(0)) -> Booked}/{Agenda -> Task(Slot(7)) -> Booked}/{Agenda -> Shape}`
}

(Option<Task<Int>>) => Booked {
    Option -> (
        * None { "none" }
        * Some<Task<Int>> { Task -> String }
    )
}

<S, T>(Agenda<S, T>) => Shape {
    Agenda -> (
        * Day { `{Day.Depth} {Day.Slot} {Day.Task} {Day.Earlier -> Shape} {Day.Later -> Shape}` }
        * Free { "." }
    )
}

"#;
    let (mut seed, mut steps, mut expected) = (7, vec![], vec![]);
    for run in 0..6 {
        let mut agenda = BTreeMap::new();
        let mut code = String::from("    Agenda<Int, Int>()");
        for i in 0..24 {
            // One run in order, the rest at random.
            let slot = if run == 0 { i } else { random(&mut seed, 20) };
            if run > 0 && random(&mut seed, 4) == 0 {
                agenda.remove(&slot);
                code += &format!(" -> Cancel({slot})");
            } else {
                agenda.entry(slot).or_insert(100 + i);
                code += &format!(" -> Reserve(Slot({slot}) * Task({}))", 100 + i);
            }
        }
        steps.push(format!("{code} -> Report -> print(Stdout)\n"));
        let booked = |slot| {
            agenda
                .get(slot)
                .map_or("none".to_string(), |t| t.to_string())
        };
        let slots = json(agenda.keys());
        expected.push(format!("{slots}/{}/{}", booked(&0), booked(&7)));
    }
    let laws = include_str!("laws/agenda.can");
    let printed = lines("laws_agenda", laws, &(shape.to_string() + &main_of(&steps)));
    assert_eq!(printed.len(), expected.len());
    for (line, wanted) in printed.iter().zip(&expected) {
        let (seen, shape) = line.rsplit_once('/').unwrap();
        assert_eq!(seen, wanted);
        sound(&mut shape.split_whitespace(), 2, 2);
    }
}

#[test]
fn a_playlist_joins_and_stays_balanced() {
    let shape = r#"Shape = String

<T>(Playlist<T>) => Shape {
    Playlist -> (
        * Mix { `{Mix.Tall} {Mix.Opening -> Shape} {Mix.Closing -> Shape}` }
        * Silence { "." }
        * Single { "leaf" }
    )
}

"#;
    let (mut seed, mut steps, mut expected) = (3, vec![], vec![]);
    for (a, b) in [(0, 0), (0, 5), (5, 0), (1, 30), (30, 1), (9, 17)] {
        let mut row = |n: u32| {
            let tracks = (0..n).map(|_| random(&mut seed, 9)).collect::<Vec<_>>();
            let code = tracks.iter().map(|t| format!(" -> Added({t})"));
            (
                format!("Playlist<Int>(){}", code.collect::<String>()),
                tracks,
            )
        };
        let ((left, first), (right, second)) = (row(a), row(b));
        let code = format!("    {left} -> Opening -> Medley({right} -> Closing)");
        let all = [first, second].concat();
        steps.push(format!("{code} -> Tracks -> Json -> print(Stdout)\n"));
        expected.push(json(&all));
        steps.push(format!("{code} -> Calls -> print(Stdout)\n"));
        expected.push(all.len().to_string());
        steps.push(format!("{code} -> Shape -> print(Stdout)\n"));
        expected.push("shape".into());
    }
    let laws = include_str!("laws/playlist.can");
    let printed = lines(
        "laws_playlist",
        laws,
        &(shape.to_string() + &main_of(&steps)),
    );
    assert_eq!(printed.len(), expected.len());
    for (line, wanted) in printed.iter().zip(&expected) {
        if wanted == "shape" {
            sound(&mut line.split_whitespace(), 1, 0);
        } else {
            assert_eq!(line, wanted);
        }
    }
}

#[test]
fn a_shelf_is_sorted_from_its_far_end() {
    let (mut seed, mut steps, mut expected) = (11, vec![], vec![]);
    for _ in 0..8 {
        let mut shelf = BTreeSet::new();
        let mut code = String::from("    Shelf<Int>()");
        for _ in 0..16 {
            let title = random(&mut seed, 9);
            if random(&mut seed, 3) == 0 {
                shelf.remove(&title);
                code += &format!(" -> Taken({title})");
            } else {
                shelf.insert(title);
                code += &format!(" -> Placed({title})");
            }
        }
        steps.push(format!("{code} -> Titles -> Json -> print(Stdout)\n"));
        expected.push(json(&shelf));
        steps.push(format!("{code} -> Count -> print(Stdout)\n"));
        expected.push(shelf.len().to_string());
        steps.push(format!("{code} -> Wanted(4) -> String -> print(Stdout)\n"));
        expected.push(if shelf.contains(&4) { "True" } else { "False" }.into());
    }
    let laws = include_str!("laws/shelf.can");
    assert_eq!(lines("laws_shelf", laws, &main_of(&steps)), expected);
}

// The laws of a file the program names, and not the entry's own.
#[test]
fn a_program_uses_a_file_of_laws() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("laws_beside");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("shelf.can"), include_str!("laws/shelf.can")).unwrap();
    let main = main_of(&[
        "    Shelf<Int>() -> Placed(2) -> Placed(1) -> Titles -> Json -> print(Stdout)\n".into(),
    ]);
    let path = dir.join("main.can");
    std::fs::write(&path, canon::formatter::format(&main).unwrap()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_canon"))
        .arg("run")
        .arg(&path)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        (&*String::from_utf8_lossy(&out.stdout), &*err),
        ("[1,2]\n", "")
    );
}

// A dependency without one body: a set, a bounded number, a text made
// byte by byte, one block by block, two readers found from their writers, and two that say what
// they expected.
#[test]
fn a_package_is_written_in_laws() {
    let src = Path::new(env!("CARGO_TARGET_TMPDIR")).join("laws_package/src");
    let _ = std::fs::remove_dir_all(&src);
    let package = src.join("slug@0.1.0");
    std::fs::create_dir_all(&package).unwrap();
    let laws = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/laws/package");
    for file in std::fs::read_dir(laws).unwrap().flatten() {
        std::fs::copy(file.path(), package.join(file.file_name())).unwrap();
    }
    std::fs::write(src.join("main.can"), include_str!("laws/package_main.can")).unwrap();
    for reference in [false, true] {
        let mut run = Command::new(env!("CARGO_BIN_EXE_canon"));
        run.arg("run").arg(src.parent().unwrap());
        if reference {
            run.env("CANON_REFERENCE", "1");
        }
        let out = run.output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            (&*String::from_utf8_lossy(&out.stdout), &*err),
            ("hello-big-world\n3\nnone\n1/20/3\n1/-2/0\nnone\nnone\nnone\nnorth\nnone\nTrue\n1\n3\nLovelace Ada\nwho is Ada?\n0\n1\n9\n10\n0\n0\n1\n299\n-1\n6\nexpected `0` to `9` at 4\nexpected `0` to `9` or `x` at 3\n2\nexpected `]` at 5\nexpected `;` at 3\nexpected `[` at 1\n0o10\n0o0\n-0o1000000000000000000000\n[]\n1010\n00001010\n#0\n#f\n#00\n#ff\n616263.\nexpected `0` to `9` or `a` to `f` at 5\nabc\nj\nexpected `0` to `9` or `a` to `f` at 4\nexpected `0` to `9` or `a` to `f` at 4\n", "")
        );
    }
}

// Each file of `laws/words` has one kind of law: a text of another file, a
// type that repeats, a `?` that leaves by a constructor of its own, a hole
// given as it is, any text folded byte by byte, arms that say their type,
// a generic type whose uses differ by their error, a builtin of a text with
// a hole.
#[test]
fn laws_of_every_kind_meet_in_a_program() {
    let src = Path::new(env!("CARGO_TARGET_TMPDIR")).join("laws_words/src");
    let _ = std::fs::remove_dir_all(&src);
    std::fs::create_dir_all(&src).unwrap();
    let laws = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/laws/words");
    for file in std::fs::read_dir(laws).unwrap().flatten() {
        std::fs::copy(file.path(), src.join(file.file_name())).unwrap();
    }
    for reference in [false, true] {
        let mut run = Command::new(env!("CARGO_BIN_EXE_canon"));
        run.arg("run").arg(src.parent().unwrap());
        if reference {
            run.env("CANON_REFERENCE", "1");
        }
        let out = run.output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            (&*String::from_utf8_lossy(&out.stdout), &*err),
            ("bob\nno greeting\nabc\n{\"key\":\"a\",\"value\":\"b\"}\n16706\nmissing\nb?c\n[]\n0\n3105\nbest\nnot b\nnone\n5 letters\nwanted bob\nnot 3\n300\n", "")
        );
    }
}

// A hole names a type of another package, which says its bytes there.
#[test]
fn a_law_speaks_of_an_imported_type() {
    let src = Path::new(env!("CARGO_TARGET_TMPDIR")).join("laws_imported/src");
    let package = src.join("dye@0.1.0");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(
        package.join("letter.can"),
        include_str!("laws/package/letter.can"),
    )
    .unwrap();
    std::fs::write(src.join("hue.can"), "Letter <- dye\n\nHue = String\n\nString => Option<Hue>\n\nHue(`#{Letter}`) = Some(`#{Letter}`)\n").unwrap();
    std::fs::write(src.join("main.can"), canon::formatter::format("Shown = String\n\n(Option<Hue>) => Shown {\n    Option -> (\n        * None { \"none\" }\n        * Some<Hue> { Hue }\n    )\n}\n\nStdout => Run {\n    Hue(\"#b\") -> Shown -> print(Stdout)\n    Hue(\"#g\") -> Shown -> print(Stdout)\n    Ok()\n}\n").unwrap()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_canon"))
        .arg("run")
        .arg(src.parent().unwrap())
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        (&*String::from_utf8_lossy(&out.stdout), &*err),
        ("#b\nnone\n", "")
    );
}

// Lists of digits known by the number they write. Nothing says how to
// multiply or to divide them: 7e20 * 3e25 / 1e37 is 2100000000.
#[test]
fn numbers_of_any_size_follow_from_what_they_are_worth() {
    beside("big", "2100000000\n2\n0\n");
}

// A list told as its first entry, then the rest: 100000 of them need
// neither a deep stack nor a copy each. A list cut in runs keeps the last.
#[test]
fn a_list_told_piece_by_piece_is_gathered_in_place() {
    beside("runs", "100000\n[3,2,1]\n3\n[1]\n");
}

// 4^5, 4^-3 and 3^39 from what a power of a sum is.
#[test]
fn a_power_follows_from_the_power_of_a_sum() {
    beside("powers", "1024\n0.015625\n1\n1\n4052555153018976267\n");
}

// What a server may send, up to three lists deep.
fn answer(seed: &mut u32, depth: u32) -> String {
    let text = |seed: &mut u32, all: &[&str]| {
        let length = random(seed, 6);
        (0..length)
            .map(|_| all[random(seed, all.len() as u32) as usize])
            .collect::<String>()
    };
    let safe = ["a", "é", "1", "-", "$", "*", " "];
    match random(seed, if depth < 3 { 8 } else { 6 }) {
        0 => "*-1\r\n".into(),
        1 => "$-1\r\n".into(),
        2 => format!("+{}\r\n", text(seed, &safe)),
        3 => format!("-{}\r\n", text(seed, &safe)),
        4 => format!(":{}\r\n", random(seed, 4000) as i32 - 2000),
        5 => {
            let held = text(seed, &["a", "é", "\r", "\n", "$", "+", "0"]);
            format!("${}\r\n{held}\r\n", held.len())
        }
        _ => {
            let count = random(seed, 4);
            let held = (0..count).map(|_| answer(seed, depth + 1));
            format!("*{count}\r\n{}", held.collect::<String>())
        }
    }
}

// Where the answer that starts a text ends: an independent reader. Err says
// whether it only lacks its end.
fn answered(text: &[u8]) -> Result<usize, bool> {
    let end = text.iter().position(|b| [b'\r', b'\n'].contains(b));
    let line = end.map_or(text, |end| &text[..end]);
    let (kind, held) = line.split_first().ok_or(text.is_empty())?;
    let held = std::str::from_utf8(held).unwrap();
    let counts = b"$*".contains(kind);
    let digits = held.strip_prefix('-').unwrap_or(held);
    let negative = digits.len() < held.len();
    let begins = match kind {
        b'+' | b'-' => true,
        b'$' | b'*' if negative => "1".starts_with(digits),
        b'$' | b'*' | b':' => {
            digits.bytes().all(|b| b.is_ascii_digit())
                && !(digits.starts_with('0') && (negative || digits.len() > 1))
        }
        _ => false,
    };
    let Some(end) = end.filter(|_| begins) else {
        return Err(begins);
    };
    let number = held.parse::<i64>();
    if !b"+-".contains(kind) && number.is_err() {
        return Err(false);
    }
    // Compared as far as it goes.
    let ends = |at: usize| match (text.get(at), text.get(at + 1)) {
        (Some(b'\r'), Some(b'\n')) => Ok(at + 2),
        (Some(b'\r'), None) | (None, _) => Err(true),
        _ => Err(false),
    };
    let mut at = ends(end)?;
    let count = number.unwrap_or(-1);
    if !counts || count < 0 {
        return Ok(at);
    }
    if *kind == b'$' {
        return ends(at.saturating_add(count as usize).min(text.len()));
    }
    for _ in 0..count {
        at += answered(&text[at..])?;
    }
    Ok(at)
}

// The reader found from how an answer is written, on answers whole, cut
// short, changed and followed by more.
#[test]
fn a_reader_follows_from_a_text_that_says_its_own_length() {
    let mut seed = 11;
    let mut all: Vec<String> = [
        "",
        "$3\r\nabcd\r\n",
        "$03\r\nabc\r\n",
        ":99999999999999999999\r\n",
        "$18446744073709551617\r\na\r\n",
        "$9223372036854775807\r\n",
        ":-0\r\n",
        "+a\nb\r\n",
        "$-2\r\n",
    ]
    .map(str::to_string)
    .into();
    for _ in 0..150 {
        let text = answer(&mut seed, 0);
        let near = |seed: &mut u32| {
            let mut at = random(seed, text.len() as u32 + 1) as usize;
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            at
        };
        let (cut, at) = (near(&mut seed), near(&mut seed));
        let other = ["\r", "\n", "1", "-", "$", "a"][random(&mut seed, 6) as usize];
        let after = text[at..].chars().next().map_or(at, |c| at + c.len_utf8());
        all.push(text[..cut].to_string());
        all.push(format!("{}{other}{}", &text[..at], &text[after..]));
        all.push(format!("{text}{other}"));
        all.push(text);
    }
    let expected = all.iter().map(|text| match answered(text.as_bytes()) {
        Ok(end) if end == text.len() => text.clone(),
        Err(true) => "unfinished".into(),
        _ => "broken".into(),
    });
    let quoted = |text: String| {
        let text = text.replace('\r', "\\r").replace('\n', "\\n");
        format!("\"{text}\"")
    };
    let expected = json(expected.map(quoted)) + "\n";
    let given = all
        .iter()
        .map(|text| format!("={text}"))
        .collect::<Vec<_>>();
    beside_given("wire", &given, &expected);
}

// The program `tests/laws/<name>/`, by both generators.
fn beside(name: &str, said: &str) {
    beside_given(name, &[], said);
}

fn beside_given(name: &str, given: &[String], said: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/laws")
        .join(name);
    let main = dir.join("main.can");
    let loaded = canon::loader::load_module(&main).unwrap();
    assert!(
        canon::codegen::canonc::generate(&loaded).is_some(),
        "{name} fell back to the reference"
    );
    for reference in [false, true] {
        let mut run = Command::new(env!("CARGO_BIN_EXE_canon"));
        run.arg("run").arg(&main).args(given);
        run.env_remove("CANON_REFERENCE");
        if reference {
            run.env("CANON_REFERENCE", "1");
        }
        let out = run.output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!((&*String::from_utf8_lossy(&out.stdout), &*err), (said, ""));
    }
}

// The reader found for `Alpha` would be called `AlphaRead`, which its file
// declares, and its other one `AlphaWhole`, which another file does.
#[test]
fn a_name_found_never_meets_a_name_written() {
    let src = Path::new(env!("CARGO_TARGET_TMPDIR")).join("laws_names/src");
    std::fs::create_dir_all(&src).unwrap();
    let alpha = include_str!("laws/names/alpha.can");
    std::fs::write(src.join("alpha.can"), alpha).unwrap();
    let whole = include_str!("laws/names/alpha-whole.can");
    std::fs::write(src.join("alpha-whole.can"), whole).unwrap();
    std::fs::write(src.join("main.can"), include_str!("laws/names/main.can")).unwrap();
    for reference in [false, true] {
        let mut run = Command::new(env!("CARGO_BIN_EXE_canon"));
        run.arg("run").arg(src.parent().unwrap());
        if reference {
            run.env("CANON_REFERENCE", "1");
        }
        let out = run.output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            (&*String::from_utf8_lossy(&out.stdout), &*err),
            ("b\nnone\n4\nTrue\nmine\n12\n", "")
        );
    }
}

// A text of digits that no Int is worth is read like any other text.
#[test]
fn a_number_too_large_is_refused() {
    let laws = include_str!("laws/octal.can");
    let steps = [
        "2000000000000000000001",
        "777777777777777777777",
        "1000000000000000000000",
        "00000000000000000000000017",
        "8",
    ];
    let steps = steps.map(|text| format!("    Shown(\"{text}\") -> print(Stdout)\n"));
    assert_eq!(
        lines("laws_octal", laws, &main_of(&steps)),
        ["no", "9223372036854775807", "no", "15", "no"]
    );
}

// The byte that says which field it is need not be in the value.
#[test]
fn a_hole_may_be_left_out_of_the_value() {
    let laws = "Field = String\n\nFieldCode = Byte\n\nShown = String\n\nInt => Option<FieldCode>\n\nString => Option<Field>\n\n(Option<Field>) => Shown { Option -> ( * None { \"none\" } * Some<Field> { Field } ) }\n\nField(`{FieldCode}{String}`) = Some(`{String}`)\nFieldCode -> eq(77) = False()\nFieldCode -> ge(1) = True()\nFieldCode -> le(255) = True()";
    let steps = ["Sfatal", "Mfatal"]
        .map(|text| format!("    Field(\"{text}\") -> Shown -> print(Stdout)\n"));
    assert_eq!(
        lines("laws_field", laws, &main_of(&steps)),
        ["fatal", "none"]
    );
}

#[test]
fn a_number_out_of_bounds_gives_the_error_a_law_says() {
    let steps = ["-1", "0", "100", "101"].map(|n| match n.strip_prefix('-') {
        Some(n) => format!("    0 -> difference({n}) -> Percent -> Shown -> print(Stdout)\n"),
        None => format!("    {n} -> Percent -> Shown -> print(Stdout)\n"),
    });
    let said = include_str!("fixtures/libraries/palette/src/percent.can");
    let shown = "Shown = String\n\n(Result<Percent, NotPercent>) => Shown { Result -> ( * Err<NotPercent> { NotPercent } * Ok<Percent> { Percent -> String } ) }";
    assert_eq!(
        lines(
            "laws_percent",
            &format!("{shown}\n\n{said}"),
            &main_of(&steps)
        ),
        ["-1 is no percentage", "0", "100", "101 is no percentage"]
    );
}

// The value of a text may be one of its holes: what the others would need
// is not left in the program.
#[test]
fn a_hole_is_what_a_text_gives() {
    let said = include_str!("fixtures/libraries/palette/src/hex.can");
    let shown = "Shown = String\n\n(Result<Hex, NotHex>) => Shown { Result -> ( * Err<NotHex> { `not {NotHex}` } * Ok<Hex> { Hex } ) }";
    let steps =
        ["#12", "12"].map(|text| format!("    Hex(\"{text}\") -> Shown -> print(Stdout)\n"));
    assert_eq!(
        lines("laws_hex", &format!("{shown}\n\n{said}"), &main_of(&steps)),
        ["12", "not expected `#` at 1"]
    );
}

// Laws that do not say one thing are refused, never guessed at.
#[test]
fn laws_that_cannot_be_followed_are_refused() {
    let list = |laws: &str| format!("Twice<T> = List<T>\n\n<T>(List<T>) => Twice<T>\n\n{laws}\n");
    let int = |laws: &str| format!("Small = Int\n\nInt => Option<Small>\n\n{laws}\n");
    let joined = "List(T) -> Twice = List(T)\nList.1 -> joined(List.2) -> Twice = List.1 -> Twice -> joined(List.2 -> Twice)";
    let map = &prelude(include_str!("../packages/canon/src/map.can"));
    let set = &prelude(include_str!("../packages/canon/src/set.can"));
    let sort = include_str!("../packages/canon/src/sort.can");
    let heading = include_str!("laws/package/heading.can");
    let columns = include_str!("laws/package/columns.can");
    let octal = include_str!("laws/package/octal.can");
    let pairs = include_str!("laws/package/pairs.can");
    let root = include_str!("laws/package/root.can");
    let shade = include_str!("laws/package/shade.can");
    let version = include_str!("laws/package/version.can");
    let growth = include_str!("laws/powers/growth.can");
    let wire = include_str!("laws/wire/answer.can");
    // The law that starts so, replaced. A long one is broken over lines.
    let with = |text: &str, start: &str, new: &str| {
        let (declared, laws) = text.trim().rsplit_once("\n\n").unwrap();
        let mut all: Vec<String> = vec![];
        for line in laws.lines() {
            let begins = line.starts_with(|c: char| c.is_ascii_uppercase());
            if begins {
                all.push(line.to_string());
            } else if let Some(law) = all.last_mut() {
                *law = format!("{law} {}", line.trim());
            }
        }
        let law = all.iter_mut().find(|l| l.starts_with(start));
        *law.unwrap_or_else(|| panic!("no law starts with {start}")) = new.to_string();
        format!("{declared}\n\n{}\n", all.join("\n"))
    };
    for (case, laws, reason) in [
        // Contradictory.
        ("no value", int("Small -> ge(9) = True()\nSmall -> le(1) = True()"), "contradict each other"),
        ("empty list", list(&format!("List() -> Twice = List(1)\n{joined}")), "contradicts the law of a concatenation"),
        ("empty text", "told = List<String> => String\n\nList() -> told = \"x\"\nList(String) -> told = String\nList.1 -> joined(List.2) -> told = List.1 -> told -> joined(List.2 -> told)\n".into(), "told = List<String> => String: List() -> told = \"x\" contradicts the law of a concatenation"),
        ("no join of any", "mirrored<T> = List<T> => List<T>\n\nList() -> mirrored = List()\nList(T) -> mirrored = List(T)\n".into(), "mirrored<T> = List<T> => List<T>: missing concatenation law"),
        ("two images", list(&format!("{joined}\nList.1 -> joined(List.2) -> Twice = List.2 -> Twice -> joined(List.1 -> Twice)")), "contradicts another law"),
        ("two results", with(set, "Set -> contains(T)", "Set -> contains(T) = Set -> Items -> contains(T)\nSet -> contains(T) = Set -> Items -> contains(T) -> (* False => Bool { True() } * True => Bool { True() })"), "contradict each other"),
        // Incomplete.
        ("nothing", int(""), "no law says what it returns"),
        ("no join", list("List(T) -> Twice = List(T)"), "missing concatenation law"),
        ("no variant", with(set, "Absent()", ""), "no law gives the Items of Absent"),
        ("no order", with(map, "Map -> Keys -> Ascending", ""), "none says they are in order"),
        ("one side", with(map, "Node.Left -> Height", ""), "nothing bounds"),
        // Several results.
        ("any order", with(sort, "List -> sort -> Ascending", ""), "both preserve distinct keys"),
        ("any entries", with(sort, "List -> sort -> Ties", ""), "both satisfy the order"),
        // A definition that calls itself without end.
        ("circular", list("List -> Twice = List -> Twice"), "says nothing"),
        ("circular view", with(map, "Map -> remove(K)", "Map -> remove(K) -> Entries = Map -> remove(K) -> Entries"), "nothing says what"),
        // Duplicates and order.
        ("duplicates", with(set, "Set -> Items -> Distinct", ""), "may appear twice"),
        ("out of order", with(map, "Map -> insert(Key * Value)", "Map -> insert(Key * Value) -> Entries = Map -> Entries -> append(Key -> Entry(Value))"), "out of order"),
        ("no order", set.replace("<T: ord>", "<T>"), "ask for Ord"),
        // Int bounds.
        ("overflow", int("Small -> gt(9223372036854775807) = True()"), "no Int satisfies"),
        // A text that two values share, or that says itself.
        ("ambiguous", "Host = String\n\nPath = String\n\nPlace = Host * Path\n\nPlace => String\n\nString => Option<Place>\n\nPlace -> String = `{Place.Host}/{Place.Path}`\nPlace -> String -> Place = Some(Place)\n".into(), "two values may be written alike"),
        ("alike", heading.replace("\"west\"", "\"east\""), "are both written \"east\""),
        ("incomplete", version.replace(".{Version.Patch}", ""), "does not say every part"),
        ("itself", "Percent = Int\n\nPercent => String\n\nPercent -> String = `{Percent}%`\n".into(), "says nothing"),
        ("missing case", heading.replace("West() -> String = \"west\"\n", ""), "for West"),
        ("two readings", columns.replace("ColumnByte -> eq(44) = False()\n", ""), "may"),
        ("same text", columns.replace("{Column.1},{Column.2}", "{Column},{Column}").replace("{Column.2} {Column.1}", "{Column}"), "the same text twice"),
        ("no other text", columns.replace("String -> Greeted = `who is {String}?`\n", ""), "no law speaks of any other String"),
        ("missing shape", columns.replace("Rank(`{Column},{Line}`) = 2\n", ""), "no law speaks of `{Column},{Line}`"),
        ("a list left out", columns.replace("Columns(`{Column},{Line}`) = List(Column) -> joined(Line -> Columns)\n", ""), "no law speaks of `{Column},{Line}`"),
        // The greatest value that obeys, of many.
        ("which root", root.replace("Root -> product(Root) -> le(Area) -> not -> or(Area -> Root -> ge(Root)) = True()\n", ""), "no law says which"),
        ("no end", root.replace("Root -> le(Area) = True()\n", ""), "have to bound it"),
        ("another root", root.replace("Root -> product(Root) -> le(Area) -> not", "Root -> product(3) -> le(Area) -> not"), "is not what Root obeys"),
        // A power of a sum that the power of 0 or of -1 contradicts.
        ("zero", growth.replace("Growth = 1.0", "Growth = 2.0"), "no solver reads"),
        ("back", growth.replace("Growth = 0.25", "Growth = 0.5"), "no solver reads"),
        ("below zero", growth.replace("Steps -> ge(0) = True()\n", ""), "what a negative Steps gives"),
        // A number that cannot be written as it is read.
        ("another base", octal.replace("product(8)", "product(10)"), "in base 10 a OctalDigit has to be worth 0 to 9"),
        ("no negative", octal.replace("Shift -> ge(0) = True()\n", ""), "no text is read as a negative Shift"),
        ("no last digit", octal.replace("Shift(\"\") = 0\n", "Shift(\"\") = 1\n"), "is not read digit by digit"),
        ("no width", with(octal, "Shift -> Octet(Size) -> length", ""), "no law says what Size does"),
        ("a gap", shade.replace("product(16)", "product(15)"), "Hex.1 counts 15 times"),
        ("no text", shade.replace("le(271)", "le(272)"), "no text is read as 272"),
        ("two texts", shade.replace("Shade(`#{Hex}`)", "Shade(`0{Hex.1}{Hex.2}`) = Some(Hex.1 -> HexWorth -> product(16) -> sum(Hex.2 -> HexWorth) -> sum(16))\nShade(`#{Hex}`)"), "two texts of one length are read alike"),
        // A text that says its own length.
        ("no length", with(wire, "Blob -> Frame", r"Blob -> Frame = `${Blob}\r\n`"), "nothing says where the text of Blob ends"),
        ("a late length", with(wire, "Blob -> Frame", r"Blob -> Frame = `{Blob}${Blob -> length}\r\n`"), "nothing says where the text of Blob ends"),
        ("a length run on", with(wire, "Blob -> Frame", "Blob -> Frame = `${Blob -> length}{Blob}`"), "may be written alike"),
        ("one start", wire.replace("$-1", "$3"), "may be written alike"),
        ("no end of line", wire.replace(r"+{Status}\r\n", "+{Status}"), "may be written alike"),
        ("backwards", with(wire, "List.1 -> joined", "List.1 -> joined(List.2) -> Frames = List.2 -> Frames -> joined(List.1 -> Frames)"), "in turn"),
        ("only its length", with(wire, "Blob -> Frame", r"Blob -> Frame = `${Blob -> length}\r\n`"), "does not say what Blob holds"),
        ("another beginning", wire.replace("Int -> lt(", "Int -> le("), "the beginning of a Frame"),
        ("no other answer", with(wire, "Frame -> Answer", ""), "no law speaks of any other Frame"),
        // A text written block by block.
        ("no end", with(pairs, "PairsWritten(`{Byte}`)", ""), "no law speaks of `{Byte}`"),
        ("two blocks", with(pairs, "PairsWritten(`{Byte.1}", "PairsWritten(`{Byte}{String}`) = `{Byte -> PairNumber -> Pair(PairWidth(2))}{String -> PairsWritten}`"), "two laws speak of `{Byte}`"),
        ("a short block", pairs.replace("(PairWidth(4))", "(PairWidth(3))"), "3 digits do not hold"),
        ("which end", pairs.replace("(PairWidth(2))}.`", "(PairWidth(4))}`"), "two texts may be written alike"),
        ("half a byte", pairs.replace("product(256)", "product(128)"), "cannot read"),
        ("no word for the others", "NotSmall = String\n\nSmall = Int\n\nInt => Result<Small, NotSmall>\n\nSmall -> ge(3) = True()".into(), "no law speaks of any other Int"),
        ("no first value", "Seed = Int\n\nString => Seed\n\nSeed(`{String}{Byte}`) = String -> Seed -> sum(Byte)".into(), "no law speaks of"),
        // Nothing found is not a proof that nothing exists.
        ("stale size", with(map, "Node -> Height", "Node -> Height = Node.Left -> Height -> maximum(Node.Right -> Height)"), "no derivation within the search bounds"),
        ("too balanced", map.replace("sum(1)", "sum(0)"), "allow a gap of 1"),
    ] {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("laws_refused");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("letter.can"), include_str!("laws/package/letter.can")).unwrap();
        let path = dir.join("main.can");
        std::fs::write(&path, format!("{laws}\n")).unwrap();
        let loaded = canon::loader::load_module(&path).unwrap();
        let errors = canon::checker::check_semantics(&loaded);
        let error = errors.first().unwrap_or_else(|| panic!("{case}: accepted"));
        assert!(error.message().contains(reason), "{case}: {}", error.message());
    }
}

#[test]
fn the_laws_of_the_prelude_are_well_typed() {
    for (name, laws) in [
        ("filter", include_str!("../packages/canon/src/filter.can")),
        ("list", include_str!("../packages/canon/src/list.can")),
        (
            "map",
            &prelude(include_str!("../packages/canon/src/map.can"))[..],
        ),
        ("reverse", include_str!("../packages/canon/src/reverse.can")),
        (
            "set",
            &prelude(include_str!("../packages/canon/src/set.can"))[..],
        ),
        ("sort", include_str!("../packages/canon/src/sort.can")),
    ] {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("laws_of_{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("main.can");
        std::fs::write(&path, laws).unwrap();
        let loaded = canon::loader::load_module(&path).unwrap();
        assert!(!loaded.laws.is_empty(), "{name}");
        assert!(loaded.refusal.is_none(), "{name}: {:?}", loaded.refusal);
        let file = canon::loader::file_id_of(&path);
        let errors = canon::checker::check_semantics(&loaded);
        let errors = errors.iter().filter(|e| e.span().file == file);
        let errors = errors.map(|e| format!("{}: {}", e.span().line, e.message()));
        assert_eq!(errors.collect::<Vec<_>>(), Vec::<String>::new(), "{name}");
    }
}

// A law is read like any function: what is wrong with its types is said
// before what cannot be derived from it.
#[test]
fn a_law_is_well_typed() {
    let shelf = include_str!("laws/shelf.can");
    let agenda = include_str!("laws/agenda.can");
    let playlist = include_str!("laws/playlist.can");
    for (case, laws, old, new, reason) in [
        (
            "two types",
            shelf,
            "Titles -> length",
            "Titles",
            "the same type",
        ),
        (
            "no such name",
            shelf,
            "Shelf -> Titles -> length",
            "Shelf -> Titles -> Lenght",
            "Lenght",
        ),
        (
            "not a value here",
            shelf,
            "= Shelf -> Titles -> length",
            "= Other -> Titles -> length",
            "Other",
        ),
        (
            "another entry",
            playlist,
            "append(Added -> Track)",
            "append(Added)",
            "takes `Track<Int>`",
        ),
        (
            "too many inputs",
            agenda,
            "Agenda -> Slots -> Ascending",
            "Agenda -> Slots(1) -> Ascending",
            "Slots",
        ),
    ] {
        assert!(laws.contains(old), "{case}");
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("laws_typed");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("main.can");
        std::fs::write(&path, laws.replacen(old, new, 1)).unwrap();
        let loaded = canon::loader::load_module(&path).unwrap();
        let errors = canon::checker::check_semantics(&loaded);
        let error = errors.first().unwrap_or_else(|| panic!("{case}: accepted"));
        let line = laws.lines().position(|l| l.contains(old)).unwrap() as u32 + 1;
        assert!(
            error.message().contains(reason),
            "{case}: {}",
            error.message()
        );
        assert_eq!(
            error.span().file,
            canon::loader::file_id_of(&path),
            "{case}"
        );
        assert!(
            error.span().line.abs_diff(line) < 12,
            "{case}: line {}",
            error.span().line
        );
    }
}

#[test]
fn a_law_holds_at_the_edges_of_its_type() {
    let source = |ty: &str, kept: &str, laws: &str, values: &[&str]| {
        let shown = values
            .iter()
            .map(|v| format!("    {v} -> Shown -> print(Stdout)\n"));
        format!(
            "{kept} = {ty}\n\nShown = String\n\n{ty} => Option<{kept}>\n\n{ty} => Shown {{\n    {ty} -> {kept} -> (\n        * None {{ \"no\" }}\n        * Some<{kept}> {{ {kept} -> String }}\n    )\n}}\n\n{}",
            main_of(&shown.collect::<Vec<_>>())
        ) + "\n\n" + laws
    };
    let ints = source(
        "Int",
        "Small",
        "Small -> ge(3) = True()\nSmall -> lt(9223372036854775807) = True()",
        &["2", "3", "9223372036854775806", "9223372036854775807"],
    );
    // NaN compares false with everything, so it never meets a law.
    let floats = source(
        "Float",
        "Ratio",
        "Ratio -> ge(0.0) = True()\nRatio -> le(1.0) = True()",
        &["0.0 -> quotient(0.0)", "1.0 -> quotient(0.0)", "0.5", "1.5"],
    );
    for (name, program, expected) in [
        ("laws_ints", ints, ["no", "3", "9223372036854775806", "no"]),
        ("laws_floats", floats, ["no", "no", "0.5", "no"]),
    ] {
        let (main, laws) = program.rsplit_once("\n\n").unwrap();
        assert_eq!(lines(name, &format!("{main}\n\n{laws}"), ""), expected);
    }
}
