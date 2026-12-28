//! What the prelude states by laws, and that the programs found for them do
//! what the laws say.

use std::sync::atomic::Ordering::Relaxed;

// Every passage of the prelude is stated by laws: none is the host's but
// those of `wasi/`.
#[test]
fn every_passage_of_the_prelude_is_stated_by_laws() {
    use canon::syntax::tree::{Item, Kind};
    let mut stated = 0;
    for file in canon::loader::bundled_package("canon").unwrap().files {
        if file.path.contains('@') {
            continue;
        }
        let items = canon::syntax::parser::parse(file.written, 0).unwrap().items;
        let passages = items.iter().filter_map(|item| match item {
            Item::Passage(passage) => Some(passage),
            _ => None,
        });
        let passages: Vec<_> = passages.collect();
        for passage in &passages {
            // Those of one family may stand under one header, or be what the
            // type itself says of its values.
            let family = passages.iter().filter(|p| p.gives() == passage.gives());
            let mut laws = family.flat_map(|p| &p.laws).peekable();
            let refined = items.iter().any(|item| {
                matches!(item, Item::Type(t)
                    if Some(&t.name[..]) == passage.gives() && t.cond.is_some())
            });
            assert!(refined || laws.peek().is_some(), "{}", file.path);
            assert!(laws.all(|l| !matches!(l.left.kind, Kind::Text(_)) || l.right.is_some()));
            stated += 1;
        }
    }
    assert_eq!(stated, 251);
}

// `src/prelude_laws.txt` is what `canonc` finds for them, so that no program
// waits for it.
#[test]
fn the_prelude_is_solved_ahead() {
    let files = canon::loader::bundled_package("canon").unwrap().files;
    let questions = files.iter().filter_map(canon::loader::bundled_question);
    let questions: Vec<_> = questions.collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let solve = || {
        let mut out = Vec::new();
        while let Some(question) = questions.get(next.fetch_add(1, Relaxed)) {
            let answer = canon::codegen::canonc::said("solved", question.clone()).unwrap();
            let key = canon::laws::key(question);
            out.push(format!("{key} {}:{answer}\n", answer.len()));
        }
        out
    };
    let mut found: Vec<String> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..3).map(|_| s.spawn(solve)).collect();
        threads
            .into_iter()
            .flat_map(|t| t.join().unwrap())
            .collect()
    });
    found.sort();
    let found = found.concat();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/prelude_laws.txt");
    if std::env::var_os("CANON_UPDATE_FIXTURES").is_some() {
        std::fs::write(path, found).unwrap();
    } else {
        let kept = std::fs::read_to_string(path).unwrap();
        assert!(kept == found, "stale: run `just update-fixtures`");
    }
}

// Headers and type definitions shipped by main at 483eb898.
// Modules may be regrouped and identical aliases shared.
#[test]
fn preserves_the_entire_prelude_interface() {
    let mut api = std::collections::BTreeSet::new();
    let pkg = canon::loader::bundled_package("canon").unwrap();
    for file in pkg.files {
        for block in file.written.trim().split("\n\n") {
            // A header may take several lines, each law starts one.
            let law = |line: &&str| line.starts_with("  ") && !line.starts_with("   ");
            let head: Vec<_> = block.lines().take_while(|line| !law(line)).collect();
            let head = head.join(" ");
            api.insert(head.split_whitespace().collect::<Vec<_>>().join(" "));
            // Types of a line each stand together.
            api.extend(block.lines().map(str::to_string));
        }
    }
    for signature in include_str!("prelude_api.txt").lines() {
        assert!(api.contains(signature), "missing {signature}");
    }
}

#[test]
fn prelude_suite_on_reference_backend() {
    // tests/canon_tests.rs already exercises the default generator.
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_canon"))
        .args(["test", "packages/canon/src"])
        .env("CANON_REFERENCE", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

// Written from RFC 8259, with a stack of open brackets.
fn is_json(s: &[u8]) -> bool {
    fn value(s: &[u8], mut i: usize) -> Option<usize> {
        let digits = |mut i: usize| {
            let from = i;
            while s.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            (i > from).then_some(i)
        };
        for word in ["true", "false", "null"] {
            if s[i..].starts_with(word.as_bytes()) {
                return Some(i + word.len());
            }
        }
        match s.get(i)? {
            b'"' => string(s, i),
            open @ (b'[' | b'{') => {
                let close = open + 2;
                i = blank(s, i + 1);
                if s.get(i) == Some(&close) {
                    return Some(i + 1);
                }
                loop {
                    if *open == b'{' {
                        i = blank(s, string(s, blank(s, i))?);
                        if s.get(i) != Some(&b':') {
                            return None;
                        }
                        i += 1;
                    }
                    i = blank(s, value(s, blank(s, i))?);
                    match s.get(i)? {
                        b',' => i += 1,
                        b if *b == close => return Some(i + 1),
                        _ => return None,
                    }
                }
            }
            _ => {
                i += usize::from(s[i] == b'-');
                let end = digits(i)?;
                if s[i] == b'0' && end > i + 1 {
                    return None;
                }
                i = end;
                if s.get(i) == Some(&b'.') {
                    i = digits(i + 1)?;
                }
                if matches!(s.get(i), Some(b'e' | b'E')) {
                    i += 1 + usize::from(matches!(s.get(i + 1), Some(b'+' | b'-')));
                    i = digits(i)?;
                }
                Some(i)
            }
        }
    }
    fn string(s: &[u8], mut i: usize) -> Option<usize> {
        if s.get(i) != Some(&b'"') {
            return None;
        }
        loop {
            i += 1;
            match s.get(i)? {
                b'"' => return Some(i + 1),
                b'\\' => {
                    i += 1;
                    match s.get(i)? {
                        b'"' | b'/' | b'\\' | b'b' | b'f' | b'n' | b'r' | b't' => {}
                        b'u' if s.get(i + 1..i + 5)?.iter().all(u8::is_ascii_hexdigit) => i += 4,
                        _ => return None,
                    }
                }
                ..32 => return None,
                _ => {}
            }
        }
    }
    fn blank(s: &[u8], mut i: usize) -> usize {
        while matches!(s.get(i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            i += 1;
        }
        i
    }
    value(s, blank(s, 0)).is_some_and(|i| blank(s, i) == s.len())
}

#[test]
fn json_is_read_as_an_independent_reader_does() {
    let seeds = [
        r#"{"a": [1, -0.5e+3, 20E7], "b\"": {}, "c": [[], [true, false], null]}"#,
        r#" [0, 10.25, "x\\", {"k":"v","l":{"m":[ ]}}] "#,
    ];
    let mut seed = 11u64;
    let mut draw = |n: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let mut texts = Vec::new();
    let mut expected = String::new();
    let mut valid = 0;
    for n in 0..400 {
        let mut text = seeds[n % 2].as_bytes().to_vec();
        for _ in 0..n % 4 {
            let (at, len) = (draw(text.len()), 1 + draw(6));
            let end = (at + len).min(text.len());
            match draw(3) {
                0 => drop(text.drain(at..end)),
                1 => text[at] = b" 0,:[]{}\"\\e.-x"[draw(14)],
                _ => {
                    let part = text[at..end].to_vec();
                    text.splice(at..at, part);
                }
            }
        }
        valid += usize::from(is_json(&text));
        let quoted = String::from_utf8(text.clone()).unwrap();
        let quoted = quoted.replace('\\', "\\\\").replace('"', "\\\"");
        let quoted = quoted.replace('{', "{{").replace('}', "}}");
        texts.push(format!("Text(Accepted(\"{quoted}\"))"));
        expected.push_str(if is_json(&text) { "True\n" } else { "False\n" });
    }
    assert!((100..300).contains(&valid), "{valid}");
    let program = format!(
        r#"Accepted = Bool

{}
Text -> Accepted
  Accepted = False when Json(Text) = MalformedJson
  Accepted = True when Json(Text) = Json
"#,
        printing(&texts)
    );
    run_both("json", &program, &expected);
}

#[test]
fn total_float_order_and_user_orders_work_in_both_generators() {
    let program = r#"
Float -> FloatCode
  FloatCode = "1" when Float < 2.0 & Float = Float
  FloatCode = "3" when (Float < 2.0) = False & Float = Float
  FloatCode = "N" when Float != Float

FloatCode = Text
Id = Int
Pair = Id & Rank

Pair 1 & Pair 2 -> Order
  Order = Greater when Order(Rank(Pair 1) & Rank(Pair 2)) = Greater
  Order = Less when Order(Rank(Pair 1) & Rank(Pair 2)) = Less
  Order = Order(Id(Pair 1) & Id(Pair 2)) when Order(Rank(Pair 1) & Rank(Pair 2)) = Equal

Rank = Int

Run -> 0 ! Output
  ! new Output
    = old Output
        then Folded(
          Sorted(Quotient(0.0 & 0.0) then 3.0 then 1.0 then Quotient(0.0 & 0.0))
          & ""
          & (Float & Text -> Text = "{Text}{FloatCode(Float)}")
        )
        then Folded(
          Sorted(Pair(Id = 2 & Rank = 1) then Pair(Id = 1 & Rank = 1) then Pair(Id = 3 & Rank = 0))
          & ""
          & (Pair & Text -> Text = "{Text}{Id(Pair)}")
        )
"#;
    run_both("orders", program, "13NN\n312\n");
}

// The plan checker reasons about abstract ranks. Exercise the emitter,
// cursor arithmetic and both Wasm backends with distinguishable ties.
#[test]
fn every_small_priority_list_is_stable() {
    let tickets = include_str!("runtime/stable_tickets.can");
    let sorted = |list: String| {
        format!(
            "Folded(Sorted({list}) & \"\" & (Text & Ticket -> Text = \"{{Text}}{{Id(Ticket)}}\"))"
        )
    };
    let ticket = |id: char, key: usize| format!("Ticket(Id = \"{id}\" & Priority = {key})");
    let mut texts = vec![sorted(format!("Taken(List({}) & 0)", ticket('A', 0)))];
    let mut expected = String::from("\n");
    for len in 1..=4 {
        for pattern in 0..3usize.pow(len) {
            let mut items = Vec::new();
            let mut ids = Vec::new();
            for i in 0..len {
                let key = pattern / 3usize.pow(i) % 3;
                let id = (b'A' + i as u8) as char;
                items.push(ticket(id, key));
                ids.push((key, id));
            }
            texts.push(sorted(match &items[..] {
                [one] => format!("List({one})"),
                _ => items.join(" then "),
            }));
            ids.sort_by_key(|&(key, _)| key);
            expected.extend(ids.iter().map(|&(_, id)| id));
            expected.push('\n');
        }
    }
    let defs = tickets.split("\n\n").filter(|b| !b.starts_with("Run "));
    let defs = defs.collect::<Vec<_>>().join("\n\n");
    let program = format!("{defs}\n{}", printing(&texts));
    run_both("priorities", &program, &expected);
}

#[test]
fn ordered_sets_and_lookups_on_both_backends() {
    let mut texts = Vec::new();
    let mut expected = String::new();
    for code in 0..81 {
        let mut items = std::collections::BTreeSet::new();
        let mut set = String::from("Set(Int)()");
        for k in 0..4 {
            let item = (code / 3_i32.pow(k)) % 3;
            items.insert(item);
            set = format!("Added({set} & {item})");
        }
        texts.push(format!("Json(Items({set}))"));
        let values = items.iter().map(i32::to_string).collect::<Vec<_>>();
        expected.push_str(&format!("[{}]\n", values.join(",")));
    }
    let map = [(3, 30), (1, 10), (5, 50)]
        .iter()
        .fold("Map(Int & Int)()".to_string(), |map, (key, value)| {
            format!("Inserted({map} & Key = {key} & Value = {value})")
        });
    for key in 0..=6 {
        texts.push(format!("Seen(Asked = {key} & {map})"));
        if key % 2 == 0 {
            expected.push_str("missing\n");
        } else {
            expected.push_str(&format!("{}\n", key * 10));
        }
    }
    let program = format!(
        r#"Asked = Int

Asked & Map(Int & Int) -> Seen
  Seen = "missing" when Value(Map & Key = Asked) = Nothing
  Seen = "{{Value}}" when Value(Map & Key = Asked) = Value

{}
Seen = Text
"#,
        printing(&texts)
    );
    run_both("ordered_collections", &program, &expected);
}

#[test]
fn generated_maps_preserve_entries_balance_and_cached_heights() {
    use std::collections::BTreeMap;

    let mut texts = Vec::new();
    let mut expected = Vec::new();
    // LL, RR, LR, RL, equal grandchildren on deletion, both inner
    // orientations below the pivot, replacement and successor removal.
    for edits in [
        &[3, 2, 1][..],
        &[1, 2, 3],
        &[3, 1, 2],
        &[1, 3, 2],
        &[2, 1, 4, 3, 5, -1],
        &[4, 5, 2, 3, 1, -5],
        &[2, 1, 5, 4, 6, 3],
        &[2, 1, 5, 3, 6, 4],
        &[5, 6, 2, 3, 1, 4],
        &[5, 6, 2, 4, 1, 3],
        &[4, 2, 6, 1, 3, 5, 7, 5, -4, -8, -6, -1, -2, -5, -3, -7],
    ] {
        let mut map = BTreeMap::new();
        let mut expr = String::from("Map(Int & Int)()");
        for (i, &key) in edits.iter().enumerate() {
            if key > 0 {
                let value = 100 + i as i32;
                map.insert(key, value);
                expr = format!("Inserted({expr} & Key = {key} & Value = {value})");
            } else {
                map.remove(&-key);
                expr = format!("Removed({expr} & {})", -key);
            }
            texts.push(format!("Shape({expr})"));
            expected.push(map.clone().into_iter().collect::<Vec<_>>());
        }
    }
    let program = format!(
        r#"Map(K & V) -> Shape
  Shape = "." when Map = Empty
  Shape = "{{Height(Node)}} {{Key(Node)}} {{Value(Node)}} {{Shape(Left(Node))}} {{Shape(Right(Node))}}"
    when Map = Node

{}
Shape = Text
"#,
        printing(&texts)
    );
    check_both("tree_edits", &program, |out| judge(out, &expected));
}

// Read a preorder dump back, checking the balance and every cached size.
fn visit(tokens: &mut std::str::SplitWhitespace<'_>, entries: &mut Vec<(i32, i32)>) -> i32 {
    let token = tokens.next().unwrap();
    if token == "." {
        return 0;
    }
    let height = token.parse::<i32>().unwrap();
    let key = tokens.next().unwrap().parse().unwrap();
    let value = tokens.next().unwrap().parse().unwrap();
    let left = visit(tokens, entries);
    entries.push((key, value));
    let right = visit(tokens, entries);
    assert!((left - right).abs() <= 1, "unbalanced at {key}");
    assert_eq!(height, left.max(right) + 1, "stale height at {key}");
    height
}

fn judge(out: &[u8], expected: &[Vec<(i32, i32)>]) {
    let mut lines = std::str::from_utf8(out).unwrap().lines();
    for want in expected {
        let mut tokens = lines.next().unwrap().split_whitespace();
        let mut entries = Vec::new();
        visit(&mut tokens, &mut entries);
        assert_eq!(&entries, want);
        assert_eq!(tokens.next(), None);
    }
    assert_eq!(lines.next(), None);
}

// The program that prints each of `texts`.
fn printing(texts: &[String]) -> String {
    let texts = texts.join(" then ");
    format!("Run -> 0 ! Output\n  ! new Output = old Output then {texts}\n")
}

fn run_both(name: &str, program: &str, expected: &str) {
    check_both(name, program, |out| {
        assert_eq!(out, expected.as_bytes(), "{name}")
    });
}

fn check_both(name: &str, program: &str, check: impl Fn(&[u8])) {
    let dir = &std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let program = canon::syntax::format(program).unwrap();
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("main.can"), program).unwrap();
    if std::env::var_os("CANON_REFERENCE").is_none() {
        let loaded = canon::loader::load_module(&dir.join("main.can")).unwrap();
        assert!(
            canon::codegen::canonc::generate(&loaded).is_some(),
            "unexpected fallback to reference for {}",
            dir.display()
        );
    }
    for reference in [false, true] {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_canon"));
        cmd.current_dir(dir).args(["run", "main.can"]);
        if reference {
            cmd.env("CANON_REFERENCE", "1");
        } else {
            cmd.env_remove("CANON_REFERENCE");
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        check(&out.stdout);
    }
}
