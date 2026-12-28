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
    let source = format!("{laws}\n{main}\n");
    std::fs::write(&path, canon::syntax::format(&source).unwrap()).unwrap();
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
    let contains = contains.replace("Contains = Bool\n", "");
    format!("{laws}\n{contains}")
}

fn random(seed: &mut u32, below: u32) -> u32 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    (*seed >> 16) % below
}

// The program that prints each of `texts`.
fn main_of(texts: &[String]) -> String {
    let all = texts.join(" then ");
    format!("Run -> 0 | 1 ! Output\n  ! new Output = old Output then {all}\n")
}

fn list_of(items: &[u32]) -> String {
    let all: Vec<String> = items.iter().map(|item| format!("List({item})")).collect();
    all.join(" then ")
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
    let shape = r#"
Agenda(Int & Int) & Slot(Int) -> Booked
  Booked = "none" when Task(Agenda & Slot) = Nothing
  Booked = Text(Task) when Task(Agenda & Slot) = Task

Agenda(Int & Int) -> Report
  Report = "{Json(Slots(Agenda))}/{Booked(Agenda & Slot = 0)}/{Booked(Agenda & Slot = 7)}/{Shape(Agenda)}"

Agenda(S & T) -> Shape
  Shape = "." when Agenda = Free
  Shape = "{Depth(Day)} {Slot(Day)} {Task(Day)} {Shape(Earlier(Day))} {Shape(Later(Day))}"
    when Agenda = Day

Booked = Text
Report = Text
Shape = Text

"#;
    let (mut seed, mut steps, mut expected) = (7, vec![], vec![]);
    for run in 0..6 {
        let mut agenda = BTreeMap::new();
        let mut code = String::from("Agenda(Int & Int)()");
        for i in 0..24 {
            // One run in order, the rest at random.
            let slot = if run == 0 { i } else { random(&mut seed, 20) };
            if run > 0 && random(&mut seed, 4) == 0 {
                agenda.remove(&slot);
                code = format!("Agenda({code} & Cancel = {slot})");
            } else {
                agenda.entry(slot).or_insert(100 + i);
                code = format!(
                    "Agenda({code} & Reserve(Slot = {slot} & Task = {}))",
                    100 + i
                );
            }
        }
        steps.push(format!("Report({code})"));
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
    let shape = r#"
Playlist(T) -> Shape
  Shape = "." when Playlist = Silence
  Shape = "leaf" when Playlist = Single
  Shape = "{Tall(Mix)} {Shape(Opening(Mix))} {Shape(Closing(Mix))}" when Playlist = Mix

Shape = Text

"#;
    let (mut seed, mut steps, mut expected) = (3, vec![], vec![]);
    for (a, b) in [(0, 0), (0, 5), (5, 0), (1, 30), (30, 1), (9, 17)] {
        let mut row = |n: u32| {
            let tracks = (0..n).map(|_| random(&mut seed, 9)).collect::<Vec<_>>();
            let code = tracks
                .iter()
                .fold("Playlist(Int)()".to_string(), |code, t| {
                    format!("Playlist(Added = {t} & {code})")
                });
            (code, tracks)
        };
        let ((left, first), (right, second)) = (row(a), row(b));
        let code = format!("Medley(Closing = {right} & Opening = {left})");
        let all = [first, second].concat();
        steps.push(format!("Json(Tracks({code}))"));
        expected.push(json(&all));
        steps.push(format!("Calls({code})"));
        expected.push(all.len().to_string());
        steps.push(format!("Shape({code})"));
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
        let mut code = String::from("Shelf(Int)()");
        for _ in 0..16 {
            let title = random(&mut seed, 9);
            if random(&mut seed, 3) == 0 {
                shelf.remove(&title);
                code = format!("Shelf({code} & Lifted = {title})");
            } else {
                shelf.insert(title);
                code = format!("Shelf(Placed = {title} & {code})");
            }
        }
        steps.push(format!("Json(Titles({code}))"));
        expected.push(json(&shelf));
        steps.push(format!("Count({code})"));
        expected.push(shelf.len().to_string());
        steps.push(format!("Text(Wanted({code} & 4))"));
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
    let main =
        main_of(&["Json(Titles(Shelf(Placed = 1 & Shelf(Placed = 2 & Shelf(Int)()))))".into()]);
    let path = dir.join("main.can");
    std::fs::write(&path, canon::syntax::format(&main).unwrap()).unwrap();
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
    std::fs::write(src.join("hue.can"), "Letter from dye\n\nHue = Text\n\nText -> Hue | Nothing\n  Hue(\"#{Letter}\") = \"#{Letter}\"\n").unwrap();
    std::fs::write(
        src.join("main.can"),
        "Run -> 0 | 1 ! Output
  ! new Output = old Output then Shown(\"#b\") then Shown(\"#g\")

Shown = Text

Text -> Shown
  Shown = \"none\" when Hue(Text) = Nothing
  Shown = Hue when Hue(Text) = Hue
",
    )
    .unwrap();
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

// The same laws in other bases, the digit of weight one at either end.
#[test]
fn numbers_in_any_base_follow_from_the_value_of_a_digit() {
    let big = include_str!("laws/big/big.can");
    for (name, base, front) in [("thousand", 1000, true), ("seven", 7, false)] {
        let mut laws = big.replace("1073741824", &base.to_string());
        if !front {
            laws = laws.replace("Big = (Int then Big)", "Big = (Big then Int)");
        }
        let values: [i64; 9] = [
            0,
            1,
            6,
            999,
            1000,
            342_999_999_999,
            1_000_000_000_000,
            117_649,
            987_654_321_012,
        ];
        let (mut texts, mut expected) = (vec![], vec![]);
        for (i, a) in values.iter().enumerate() {
            let b = values[(i * 5 + 2) % values.len()];
            let power = [0, 1, 2, 3, 9, 14][i % 6];
            let (wide, other) = (i128::from(*a), i128::from(b));
            for (more, value) in [
                (format!("BigPlus = Big({b})"), wide + other),
                (format!("BigTimes = {i}"), wide * i as i128),
                (format!("BigPower = {power}"), wide * 10i128.pow(power)),
                (format!("BigFactor = Big({b})"), wide * other),
            ] {
                texts.push(format!("Json(Big(Big({a}) & {more}))"));
                expected.push(value);
            }
            texts.push(format!("Text(BigBelow(Big({a}) & Big({b})))"));
            expected.push((*a < b).into());
        }
        let printed = lines(name, &laws, &main_of(&texts));
        assert_eq!(printed.len(), expected.len());
        for (line, want) in printed.iter().zip(expected) {
            let digits = line.trim_matches(['[', ']']).split(',');
            let digits = digits.filter(|d| !d.is_empty());
            let mut digits: Vec<i128> = match &line[..] {
                "True" => vec![1],
                "False" => vec![],
                _ => digits.map(|d| d.parse().unwrap()).collect(),
            };
            assert!(digits.iter().all(|d| (0..base).contains(d)), "{line}");
            if front {
                digits.reverse();
            }
            assert_eq!(digits.iter().fold(0, |v, d| v * base + d), want, "{line}");
        }
    }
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
    let end = text.iter().position(|b| b"\r\n".contains(b));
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
    let steps = steps.map(|text| format!("Shown(\"{text}\")"));
    assert_eq!(
        lines("laws_octal", laws, &main_of(&steps)),
        ["no", "9223372036854775807", "no", "15", "no"]
    );
}

// The byte that says which field it is need not be in the value.
#[test]
fn a_hole_may_be_left_out_of_the_value() {
    let laws = "Field = Text
FieldCode = Byte where 1 <= FieldCode <= 255 & FieldCode != 77

Int -> FieldCode | Nothing

Shown = Text

Text -> Field | Nothing
  Field(\"{FieldCode}{Text}\") = Text

Text -> Shown
  Shown = \"none\" when Field(Text) = Nothing
  Shown = Field when Field(Text) = Field
";
    let steps = ["Sfatal", "Mfatal"].map(|text| format!("Shown(\"{text}\")"));
    assert_eq!(
        lines("laws_field", laws, &main_of(&steps)),
        ["fatal", "none"]
    );
}

#[test]
fn a_number_out_of_bounds_gives_the_error_a_law_says() {
    let steps = ["0 - 1", "0", "100", "101"].map(|n| format!("Shown({n})"));
    let said = include_str!("fixtures/libraries/palette/src/percent.can");
    let shown = "Shown = Text

Int -> Shown
  Shown = NotPercent when Percent(Int) = NotPercent
  Shown = Text(Percent) when Percent(Int) = Percent
";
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
    let shown = "Shown = Text

Text -> Shown
  Shown = \"not {NotHex}\" when Hex(Text) = NotHex
  Shown = Hex when Hex(Text) = Hex
";
    let steps = ["#12", "12"].map(|text| format!("Shown(\"{text}\")"));
    assert_eq!(
        lines("laws_hex", &format!("{shown}\n\n{said}"), &main_of(&steps)),
        ["12", "not expected `#` at 1"]
    );
}

// Laws that do not say one thing are refused, never guessed at.
#[test]
fn laws_that_cannot_be_followed_are_refused() {
    let list = |laws: &str| format!("List(T) -> Twice(T)\n{laws}\n\nTwice(T) = List(T)\n");
    let small = |cond: &str| format!("Int -> Small | Nothing\n\nSmall = Int where {cond}\n");
    let joined = "  Twice(List 1 then List 2) = Twice(List 1) then Twice(List 2)\n  Twice(List(T)) = List(T)";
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
    let big = include_str!("laws/big/big.can");
    let growth = include_str!("laws/powers/growth.can");
    let wire = include_str!("laws/wire/answer.can");
    // The law that starts so, replaced, with the lines it goes on over.
    let with = |text: &str, start: &str, new: &str| {
        let mut lines: Vec<&str> = text.lines().collect();
        let at = lines
            .iter()
            .position(|l| l.starts_with(&format!("  {start}")));
        let at = at.unwrap_or_else(|| panic!("no law starts with {start}"));
        let rest = lines[at + 1..].iter().take_while(|l| l.starts_with("   "));
        let end = at + 1 + rest.count();
        lines.splice(at..end, new.lines());
        lines.join("\n") + "\n"
    };
    let mut wrong = vec![];
    for (case, laws, reason) in [
        // Contradictory.
        ("no value", small("9 <= Small & Small <= 1"), "contradict each other"),
        ("empty list", list(&format!("  Twice(List()) = List(1)\n{joined}")), "contradicts the law of a concatenation"),
        ("empty text", "List(Text) -> Told\n  Told(List 1 then List 2) = \"{Told(List 1)}{Told(List 2)}\"\n  Told(List()) = \"x\"\n  Told(List(Text)) = Text\n\nTold = Text\n".into(), "contradicts the law of a concatenation"),
        ("no join of any", "List(T) -> Mirrored(T)\n  Mirrored(List()) = List()\n  Mirrored(List(T)) = List(T)\n\nMirrored(T) = List(T)\n".into(), "no law gives the image of a concatenation"),
        ("two images", list(&format!("{joined}\n  Twice(List 1 then List 2) = Twice(List 2) then Twice(List 1)")), "two answers"),
        // Incomplete.
        ("nothing", "Int -> Small | Nothing\n\nSmall = Int\n".into(), "no law says what it gives"),
        ("no join", list("  Twice(List(T)) = List(T)"), "no law gives the image of a concatenation"),
        ("no variant", with(set, "Items(Absent)", ""), "no law gives the `Items` of `Absent`"),
        ("no order", map.replace("Ascending(Keys(Map))\n    & ", ""), "none says they are in order"),
        ("one side", map.replace("    & Height(Left(Node)) <= Height(Right(Node)) + 1\n", ""), "nothing bounds"),
        ("a part left out", map.replace("then Entry(Key(Node) & Value(Node)) then", "then"), "the image must match the element type"),
        ("a part twice", map.replace("then Entries(Right(Node))", "then Entries(Left(Node))"), "is not the size of a child"),
        ("a size nobody keeps", map.replace("Node(K & V) = Height & ", "Node(K & V) = "), "a measure must be cached by its type"),
        ("a law of sorted lists", "List(Int) 1 & List(Int) 2 -> Merged\n  Merged(Sorted(List 1) & Sorted(List 2)) = Sorted(List 1 then List 2)\n\nMerged = List(Int)\n".into(), "cannot use this law"),
        ("no worth of a list", with(big, "BigValue(Big = List())", ""), "cannot use this law"),
        ("a factor below zero", big.replace(" where 0 <= BigTimes <= 4294967295", ""), "the result can be negative"),
        // Several results.
        ("any order", with(sort, "Ascending(Sorted", ""), "both preserve distinct keys"),
        ("any entries", with(sort, "Ties(Tied", ""), "both satisfy the order"),
        // A definition that calls itself without end.
        ("circular", list("  Twice(List) = Twice(List)"), "says nothing"),
        ("circular view", with(map, "Entries(Removed", "  Entries(Removed(K & Map)) = Entries(Removed(K & Map))"), "nothing says what"),
        // Duplicates and order.
        ("duplicates", with(set, "Distinct(Items", ""), "may appear twice"),
        ("out of order", with(map, "Entries(Inserted", "  Entries(Inserted(Key & Map & Value)) = Entries(Map) then Entry(Key & Value)"), "out of order"),
        ("no order", set.replace(" where Order(T)", ""), "ask for `Order`"),
        // Int bounds.
        ("overflow", small("Small > 9223372036854775807"), "no `Int` satisfies"),
        // A text that two values share, or that says itself.
        ("ambiguous", "Host = Text\nPath = Text\nPlace = Host & Path\n\nPlace -> Text\n  Text = \"{Host(Place)}/{Path(Place)}\"\n\nText -> Place | Nothing\n  Place(Text(Place)) = Place\n".into(), "two values may be written alike"),
        ("alike", heading.replace("\"west\"", "\"east\""), "are both written \"east\""),
        ("incomplete", version.replace(".{Patch(Version)}", ""), "does not say every part"),
        ("missing case", heading.replace("  Text(West) = \"west\"\n", ""), "for `West`"),
        ("two readings", columns.replace(" & ColumnByte != 44", ""), "may"),
        ("same text", columns.replace("{Column 1},{Column 2}", "{Column},{Column}").replace("{Column 2} {Column 1}", "{Column}"), "the same text twice"),
        ("no other text", with(columns, "Greeted = ", ""), "no law speaks of any other `Text`"),
        ("missing shape", with(columns, "Rank(Line = \"{Column},", ""), "no law speaks of `\"{Column},{Line}\"`"),
        ("a list left out", with(columns, "Columns(Line = \"{Column},", ""), "no law speaks of `\"{Column},{Line}\"`"),
        // The greatest value that obeys, of many.
        ("which root", with(root, "(Root * Root", ""), "none says which"),
        ("no end", with(root, "Root <= Area", ""), "one the greatest"),
        ("another root", root.replace("(Root * Root >", "(Root * 3 >"), "is not about what `Root` obeys"),
        // A power of a sum that the power of 0 or of -1 contradicts.
        ("zero", growth.replace("= 1.0", "= 2.0"), "cannot use this law"),
        ("back", growth.replace("= 0.25", "= 0.5"), "cannot use this law"),
        ("below zero", growth.replace(" where Steps >= 0", ""), "what a negative `Steps` gives"),
        // A number that cannot be written as it is read.
        ("another base", octal.replace("* 8", "* 10"), "in base 10 an `OctalDigit` has to be worth 0 to 9"),
        ("no negative", with(octal, "Shift >= 0", ""), "no text is read as a negative `Shift`"),
        ("no last digit", octal.replace("Shift(Bits = \"\") = 0", "Shift(Bits = \"\") = 1"), "is not read digit by digit"),
        ("no width", with(octal, "Length(Octet", ""), "no law says what `Size` does"),
        ("a gap", shade.replace("* 16", "* 15"), "a digit counts 15 times"),
        ("no text", shade.replace("<= 271", "<= 272"), "no text is read as 272"),
        ("two texts", with(shade, "Shade(\"#{Hex}\")", "  Shade(\"#{Hex}\") = HexWorth(Hex)\n  Shade(\"0{Hex 1}{Hex 2}\") = HexWorth(Hex 1) * 16 + HexWorth(Hex 2) + 16"), "two texts of one length are read alike"),
        // A text that says its own length.
        ("no length", with(wire, "Frame(Blob)", r#"  Frame(Blob) = "${Blob}\r\n""#), "nothing says where the text of `Blob` ends"),
        ("a late length", with(wire, "Frame(Blob)", r#"  Frame(Blob) = "{Blob}${Length(Blob)}\r\n""#), "nothing says where the text of `Blob` ends"),
        ("a length run on", with(wire, "Frame(Blob)", r#"  Frame(Blob) = "${Length(Blob)}{Blob}""#), "may be written alike"),
        ("one start", wire.replace("$-1", "$3"), "may be written alike"),
        ("no end of line", wire.replace(r"+{Status}\r\n", "+{Status}"), "may be written alike"),
        ("backwards", with(wire, "Frames(List 1", "  Frames(List 1 then List 2) = \"{Frames(List 2)}{Frames(List 1)}\""), "in turn"),
        ("only its length", with(wire, "Frame(Blob)", r#"  Frame(Blob) = "${Length(Blob)}\r\n""#), "does not say what `Blob` holds"),
        ("another beginning", wire.replace("Int < Length", "Int <= Length").replace("Int >= Length", "Int > Length"), "the beginning of a `Frame`"),
        ("no other answer", with(wire, "Unread", ""), "no law speaks of any other `Frame`"),
        // A text written block by block.
        ("no end", with(pairs, "PairsWritten(\"{Byte}\")", ""), "no law speaks of `\"{Byte}\"`"),
        ("two blocks", with(pairs, "PairsWritten(\"{Byte 1}", "  PairsWritten(\"{Byte}{Text}\") = \"{Pair(PairNumber = Byte & PairWidth = 2)}{PairsWritten(Text)}\""), "two laws speak of `\"{Byte}\"`"),
        ("a short block", pairs.replace("PairWidth = 4", "PairWidth = 3"), "3 digits do not hold"),
        ("which end", pairs.replace("PairWidth = 2)}.", "PairWidth = 4)}"), "two texts may be written alike"),
        ("half a byte", pairs.replace("* 256", "* 128"), "nothing reads back"),
        ("no word for the others", "Int -> Small | NotSmall\n  Small >= 3\n\nNotSmall = Text\nSmall = Int\n".into(), "no law speaks of any other `Int`"),
        ("no first value", "Seed = Int\n\nText -> Seed\n  Seed(\"{Text}{Byte}\") = Seed(Text) + Byte\n".into(), "no law speaks of"),
        // Nothing found is not a proof that nothing exists.
        ("stale size", with(map, "Height(Node)", "  Height(Node) = Maximum(Height(Left(Node)) & Height(Right(Node)))"), "no derivation within the search bounds"),
        ("too balanced", map.replace("+ 1\n    &", "+ 0\n    &").replace("(Left(Node)) + 1\n", "(Left(Node)) + 0\n"), "allow a gap of 1"),
    ] {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("laws_refused");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("letter.can"), include_str!("laws/package/letter.can")).unwrap();
        let path = dir.join("main.can");
        std::fs::write(&path, laws).unwrap();
        let said = refusal(&path).unwrap_or_else(|| panic!("{case}: accepted"));
        if !said.message().contains(reason) {
            wrong.push(format!("{case}: {}", said.message()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// The first error of the program at `path`, as the source has it.
fn refusal(path: &Path) -> Option<canon::error::CanonError> {
    let loaded = match canon::loader::load_module(path) {
        Ok(loaded) => loaded,
        Err(error) => return Some(error),
    };
    let errors = canon::checker::check_semantics(&loaded);
    errors.into_iter().next()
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
        // The headers meet the prelude's own, of the same name.
        let is_law = |line: u32| {
            laws.lines()
                .nth(line as usize - 1)
                .is_some_and(|l| l.starts_with(' '))
        };
        let errors = errors
            .iter()
            .filter(|e| e.span().file == file && is_law(e.span().line));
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
            "Length(Titles(Shelf))",
            "Titles(Shelf)",
            "Count",
        ),
        (
            "no such name",
            shelf,
            "Length(Titles(Shelf))",
            "Lenght(Titles(Shelf))",
            "Lenght",
        ),
        (
            "not a value here",
            shelf,
            "Length(Titles(Shelf))",
            "Length(Titles(Other))",
            "Other",
        ),
        (
            "another entry",
            playlist,
            "then Track(Added)",
            "then Tall(Added)",
            "Tall",
        ),
        (
            "too many inputs",
            agenda,
            "Ascending(Slots(Agenda))",
            "Ascending(Slots(Agenda & 1))",
            "Slots",
        ),
    ] {
        assert!(laws.contains(old), "{case}");
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("laws_typed");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("main.can");
        std::fs::write(&path, laws.replacen(old, new, 1)).unwrap();
        let error = refusal(&path).unwrap_or_else(|| panic!("{case}: accepted"));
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
            error.span().line.abs_diff(line) < 2,
            "{case}: line {}",
            error.span().line
        );
    }
}

#[test]
fn a_law_holds_at_the_edges_of_its_type() {
    let source = |ty: &str, kept: &str, low: &str, high: &str| {
        format!(
            "{kept} = {ty} where {low} {kept} {high}

Shown = Text

{ty} -> Shown
  Shown = \"no\" when {kept}({ty}) = Nothing
  Shown = Text({kept}) when {kept}({ty}) = {kept}

{ty} -> {kept} | Nothing
"
        )
    };
    let ints = source("Int", "Small", "3 <=", "< 9223372036854775807");
    // NaN compares false with everything, so it never meets a law.
    let floats = source("Float", "Ratio", "0.0 <=", "<= 1.0");
    let large = "9223372036854775806";
    let larger = "9223372036854775807";
    let nan = "Quotient(0.0 & 0.0)";
    let infinite = "Quotient(1.0 & 0.0)";
    for (name, laws, given, expected) in [
        (
            "laws_ints",
            ints,
            ["2", "3", large, larger],
            ["no", "3", large, "no"],
        ),
        (
            "laws_floats",
            floats,
            [nan, infinite, "0.5", "1.5"],
            ["no", "no", "0.5", "no"],
        ),
    ] {
        let main = main_of(&given.map(|value| format!("Shown({value})")));
        assert_eq!(lines(name, &laws, &main), expected);
    }
}

#[test]
fn a_list_is_known_by_one_element_more() {
    let laws = "List(T) -> Unique(T)
  Unique(List then T) = Unique(List) then T when Contains(T & List) = False
  Unique(List then T) = Unique(List) when Contains(T & List) = True
  Unique(List()) = List()

Unique(T) = List(T)
";
    let mut seed = 5;
    let mut texts = Vec::new();
    let mut expected = Vec::new();
    for length in [1, 2, 3, 7, 12] {
        let list: Vec<u32> = (0..length).map(|_| random(&mut seed, 6)).collect();
        let mut seen = Vec::new();
        for item in &list {
            if !seen.contains(item) {
                seen.push(*item);
            }
        }
        texts.push(format!("Json(Unique({}))", list_of(&list)));
        expected.push(json(seen));
    }
    assert_eq!(lines("laws_unique", laws, &main_of(&texts)), expected);
}

#[test]
fn a_text_is_known_by_its_two_ends() {
    let laws = "Palindrome = Bool

Text -> Palindrome
  Palindrome(\"\") = True
  Palindrome(\"{Byte 1}{Text}{Byte 2}\") = False when Byte 1 != Byte 2
  Palindrome(\"{Byte 1}{Text}{Byte 2}\") = Palindrome(Text) when Byte 1 = Byte 2
  Palindrome(\"{Byte}\") = True
";
    let words = ["", "a", "ab", "aa", "aba", "abba", "abca", "kayak", "kayac"];
    let texts = words.map(|word| format!("Text(Palindrome(\"{word}\"))"));
    let expected = words.map(|word| {
        let back: String = word.chars().rev().collect();
        if back == word { "True" } else { "False" }.to_string()
    });
    assert_eq!(lines("laws_palindrome", laws, &main_of(&texts)), expected);
}

#[test]
fn a_sort_by_a_key_keeps_the_order_of_equals() {
    let laws = "List(Player) -> Ranking
  Ascending(Points(Ranking(List))) = True
  Filtered(Ranking(List) & Test = (Player -> Bool = Points(Player) = Points)) = Filtered(List & Test = (Player -> Bool = Points(Player) = Points))

Name = Text
Player = Name & Points
Points = Int
Ranking = List(Player)
";
    let mut seed = 11;
    let mut texts = Vec::new();
    let mut expected = Vec::new();
    for length in [1, 2, 5, 9] {
        let mut team: Vec<(usize, u32)> = (0..length).map(|i| (i, random(&mut seed, 4))).collect();
        let players: Vec<String> = team
            .iter()
            .map(|(i, points)| format!("List(Player(Name = \"n{i}\" & Points = {points}))"))
            .collect();
        texts.push(format!("Json(Name(Ranking({})))", players.join(" then ")));
        team.sort_by_key(|(_, points)| *points);
        let names = team.iter().map(|(i, _)| format!("\"n{i}\""));
        expected.push(json(names));
    }
    assert_eq!(lines("laws_ranking", laws, &main_of(&texts)), expected);
}

#[test]
fn a_root_is_known_by_the_next_one_that_fails() {
    let laws = "Area = Int where Area >= 0

Area -> Root
  (Root(Area) + 1) * (Root(Area) + 1) > Area
  Root(Area) * Root(Area) <= Area
  Root(Area) >= 0

Int -> Area | Nothing

Root = Int
";
    let areas: [i64; 9] = [
        0,
        1,
        3,
        4,
        15,
        16,
        1_000_000_000_000,
        3_037_000_500,
        i64::MAX,
    ];
    let texts = areas.map(|area| format!("Root(Required(Area({area}) & \"negative\"))"));
    let expected = areas.map(|area| area.isqrt().to_string());
    assert_eq!(lines("laws_root", laws, &main_of(&texts)), expected);
}

#[test]
fn the_parts_of_an_answer_have_laws_of_their_own() {
    let laws = "Large = List(Int)

List(Int) & Pivot -> Parts
  Large(Parts((List 1 then List 2) & Pivot)) = Large(Parts(List 1 & Pivot)) then Large(Parts(List 2 & Pivot))
  Large(Parts(List() & Pivot)) = List()
  Large(Parts(List(Int) & Pivot)) = List() when Int < Pivot
  Large(Parts(List(Int) & Pivot)) = List(Int) when Int >= Pivot
  Small(Parts((List 1 then List 2) & Pivot)) = Small(Parts(List 1 & Pivot)) then Small(Parts(List 2 & Pivot))
  Small(Parts(List() & Pivot)) = List()
  Small(Parts(List(Int) & Pivot)) = List() when Int >= Pivot
  Small(Parts(List(Int) & Pivot)) = List(Int) when Int < Pivot

Parts = Large & Small
Pivot = Int
Small = List(Int)
";
    let mut seed = 3;
    let mut texts = Vec::new();
    let mut expected = Vec::new();
    for length in [1, 2, 5, 9] {
        let list: Vec<u32> = (0..length).map(|_| random(&mut seed, 9)).collect();
        let (small, large): (Vec<u32>, Vec<u32>) = list.iter().partition(|item| **item < 4);
        for (part, kept) in [("Small", small), ("Large", large)] {
            texts.push(format!(
                "Json({part}(Parts(({}) & Pivot = 4)))",
                list_of(&list)
            ));
            expected.push(json(kept));
        }
    }
    assert_eq!(lines("laws_parts", laws, &main_of(&texts)), expected);
}

#[test]
fn a_fact_beside_a_definition_is_checked_in_each_case() {
    let laws = |fact: &str| {
        format!(
            "Amount = Int

Amount -> Due
  {fact}
  Due = Amount when Amount < 200
  Due = Amount - 20 when 200 <= Amount < 500
  Due = Amount - 100 when Amount >= 500

Due = Int
"
        )
    };
    let main = main_of(&["Due(Amount = 100)", "Due(Amount = 499)"].map(str::to_string));
    for fact in ["Due <= Amount", "Due >= Amount - 100"] {
        assert_eq!(lines("laws_fact", &laws(fact), &main), ["100", "479"]);
    }
    for fact in ["Due < Amount", "Due <= 1000", "Due >= Amount - 99"] {
        let path = write("laws_fact_broken", &laws(fact), &main);
        let error = refusal(&path).unwrap_or_else(|| panic!("{fact}: accepted"));
        assert!(
            error.message().contains("does not follow from them"),
            "{fact}: {}",
            error.message()
        );
    }
}
