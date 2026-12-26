//! Exercise the exact solver used by build.rs, including rejected inputs.
#[path = "../src/synthesis/mod.rs"]
mod synthesis;
use canon::emit;

// As the prelude writes the bodies found.
fn derive(spec: &str) -> Result<String, String> {
    canon::laws::canonical(&[synthesis::derive(spec)?])
}

const SORT: &str = include_str!("synthesis/sort.eq");
const ORD: &str = include_str!("synthesis/ord.eq");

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
    assert_eq!(stated, 252);
}

// The laws written in Canon and those of the internal notation are the
// same statement: they give the same program.
#[test]
fn canon_laws_say_what_the_internal_notation_says() {
    let pkg = canon::loader::bundled_package("canon").unwrap();
    for (path, spec) in [
        ("filter.can", include_str!("synthesis/filter.eq")),
        ("list.can", include_str!("synthesis/list.eq")),
        ("map.can", include_str!("synthesis/map.eq")),
        ("reverse.can", include_str!("synthesis/reverse.eq")),
        ("set.can", include_str!("synthesis/set.eq")),
    ] {
        let blocks = |text: &str| {
            let blocks = text.trim().split("\n\n").map(str::to_string);
            blocks.collect::<std::collections::BTreeSet<_>>()
        };
        let file = pkg.files.iter().find(|f| f.path == path).unwrap();
        let laws = file.equations.expect("the laws of the file");
        let laws = canon::syntax::spans::numbered(canon::packed::unpacked(laws), 0);
        let found = canon::laws::expand(&laws, &|_| None).unwrap().unwrap();
        let same = derive(spec).unwrap();
        // `Test` is what the file calls its lambda: no body needs the name.
        let mut found = blocks(&canon::emit::emit_module(&found));
        found.remove("Test<T> = (T) => Bool");
        // Nor does the notation declare a case that holds nothing.
        found.retain(|block| !block.ends_with(" = Unit"));
        assert_eq!(found, blocks(&same), "{path}");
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

// The type and the view of map.eq with some of its operations, so that a
// changed law is judged alone.
fn map_with(operations: &[&str], more: &str) -> String {
    let spec = include_str!("synthesis/map.eq");
    let kept = spec.split("\n\n").filter(|block| {
        let head = block.lines().next().unwrap();
        let output = head
            .split_once(" => ")
            .map(|(_, o)| o.trim_end_matches(" {"));
        output.is_none_or(|o| operations.contains(&o.split('<').next().unwrap()))
    });
    format!("{}\n\n{more}", kept.collect::<Vec<_>>().join("\n\n"))
}

// What a specification adds to the map of the prelude.
fn beyond_map(spec: &str) -> String {
    let pkg = canon::loader::bundled_package("canon").unwrap();
    let map = pkg.files.iter().find(|f| f.path == "map.can").unwrap();
    let known = canon::emit::emit_module(&canon::packed::unpacked(map.tree));
    let known = known.trim().split("\n\n").collect::<Vec<_>>();
    let source = derive(spec).unwrap();
    let new = source.trim().split("\n\n").filter(|b| !known.contains(b));
    new.collect::<Vec<_>>().join("\n\n") + "\n\n"
}

#[test]
fn a_view_has_to_describe_every_part_of_the_type() {
    let fresh = "Fresh<K, V> = Map<K, V>\n\n\
                 <K, V>(Key<K> * Left<K, V> * Right<K, V> * Value<V>) => Fresh<K, V> {\n    \
                 F = Left ++ [Key * Value] ++ Right\n}";
    let spec = map_with(&["Height"], fresh);
    assert!(derive(&spec).is_ok());
    for (old, new) in [
        ("    Empty = []\n", ""),
        ("    Node = Left ++ [Key * Value] ++ Right\n", ""),
        ("Node = Left ++ [Key * Value]", "Node = Left ++ [Key]"),
        (
            "Node = Left ++ [Key * Value] ++ Right",
            "Node = Left ++ [Key * Value] ++ Left",
        ),
        ("Ascending = Key", "Ascending = Left"),
        ("Ascending = Key", "Descending = Key"),
        ("MaxGap = 1", "MaxGap = 0"),
        // The image of an operation is judged too.
        (
            "F = Left ++ [Key * Value] ++ Right",
            "F = Left ++ [Key] ++ Right",
        ),
        (
            "F = Left ++ [Key * Value] ++ Right",
            "F = Left ++ [Key * Value] ++ Left",
        ),
        ("F = Left ++ [Key * Value] ++ Right", "Helpers = Left"),
        // A size that forgets a child, or that no field caches.
        (
            "F(Node) = F(Left) -> Maximum(F(Right)) -> Sum(1)",
            "F(Node) = F(Left)",
        ),
        ("Node<K, V> = Height * Key", "Node<K, V> = Key"),
    ] {
        assert!(spec.contains(old), "{old}");
        assert!(derive(&spec.replace(old, new)).is_err(), "{new}");
    }
}

#[test]
fn finite_relations_reject_overlaps_holes_and_unknown_inputs() {
    let spec = "Letter = Bool\n\nInt => Letter {\n    True = 1..3\n    False = 3..5\n}";
    assert!(derive(spec).unwrap_err().contains("no equation"));
    assert!(derive(&spec.replace("3..5", "4..5")).is_err());
    assert!(derive(&spec.replace("Int =>", "String =>")).is_err());
    assert!(derive("Int => String {\n    \"x\" = 0\n}").is_err());
    assert!(derive("Int => String {\n    \"x\" = 0\n    \"y\" = _\n}").is_ok());
}

#[test]
fn folds_need_the_image_of_an_entry_and_of_a_concatenation() {
    let spec = map_with(&["Height", "Keys"], "");
    assert!(derive(&spec).is_ok());
    for (old, new) in [
        ("F(A) ++ F(B)", "F(A) ++ F(A)"),
        ("F([Key * Value]) = [Key]", "F([Key * Value]) = [Value]"),
        ("    F([Key * Value]) = [Key]\n", ""),
    ] {
        assert!(derive(&spec.replace(old, new)).is_err(), "{new}");
    }
    let word = include_str!("synthesis/reverse.eq");
    assert!(derive(&word.replace("F(B) ++ F(A)", "F(A) ++ F(A)")).is_err());
    assert!(derive(&word.replace("    F([T]) = [T]\n", "")).is_err());
}

// None of these names is known to the prelude or to a Wasm backend.
#[test]
fn fresh_names_and_changed_observations_run_on_both_backends() {
    let spec = r#"Band = Bool

Mirror<T> = List<T>

Outside = Bool

Parity = Bool

Int => Band {
    True = 2..5 + 8
}

<T>(List<T>) => Mirror<T> {
    F(A ++ B) = F(B) ++ F(A)
    F([T]) = [T]
}

Float^2 => Outside {
    False = Float.1 -> Eq(Float.2) + Float.1 -> Lt(Float.2) + Float.2 -> Lt(Float.1)
}

Bool^2 => Parity {
    True = False * True + True * False
}"#;
    let program = format!(
        r#"{}
Stdout => Run {{
    1 -> Band -> Print(Stdout)
    5 -> Band -> Print(Stdout)
    6 -> Band -> Print(Stdout)
    8 -> Band -> Print(Stdout)
    0.0 -> Quotient(0.0) -> Outside(1.0) -> Print(Stdout)
    1.0 -> Outside(2.0) -> Print(Stdout)
    True() -> Parity(True()) -> Print(Stdout)
    True() -> Parity(False()) -> Print(Stdout)
    List(1 * 2 * 3 * 4 * 5) -> Mirror -> Folded("" * (Int * String) => String {{ `{{String}}{{Int}}` }}) -> Print(Stdout)
    Ok()
}}
"#,
        derive(spec).unwrap()
    );
    run_core(
        "fresh",
        &program,
        "False\nTrue\nFalse\nTrue\nTrue\nFalse\nFalse\nTrue\n54321\n",
    );
}

#[test]
fn a_text_is_refused_unless_the_next_byte_decides() {
    let refuse = |laws: &str, why: &str| {
        let spec = format!("A = ParseStep\n\nB = Int\n\n{laws}");
        let error = derive(&spec).unwrap_err();
        assert!(error.contains(why), "{laws}\n{error}");
    };
    let one = |text: &str, why: &str| {
        let law = format!("Int * String => A {{\n    Prefix = {text}\n    Failure = \"no\"\n}}");
        refuse(&law, why);
    };
    one(
        "A \"x\" + \"y\"",
        "A would call itself before reading a byte",
    );
    one(
        "\"x\"? A + \"y\"",
        "A would call itself before reading a byte",
    );
    one("\"x\" A", "no text is finite");
    one("(\"x\"*)*", "a repetition of nothing never ends");
    one("\"ab\" + \"ac\"", "byte 97 may be read in two ways");
    one("(\"a\" + \"b\")* \"a\"", "byte 97 may be read in two ways");
    one("\"a\" + 98 + C", "no text is given for C");
    one("\"\"", "expected printable text");
    one("256", "not a byte");
    one("9..3", "empty range");
    one("(\"a\"", "expected a closing parenthesis");
    refuse(
        "Int * String => A {\n    Prefix = \"a\"\n}",
        "missing Failure",
    );
    refuse(
        "Int * String => B {\n    Prefix = \"a\"\n}",
        "a cursor alone cannot report a failure",
    );
    refuse(
        "Int * String => B {\n    Prefix = 97*\n}\n\n\
         Int * String => A {\n    Prefix = B \"a\"\n    Failure = \"no\"\n}",
        "byte 97 may continue B or follow it",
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
fn scans_follow_the_laws_at_every_byte_boundary() {
    let spec = r#"Backwards = Int

Many = Int

MaybeMark = Int

Nonempty = ParseStep

Token = ParseStep

Position * String => Backwards {
    Suffix = 97*
}

Int * String => MaybeMark {
    Prefix = 97?
}

Int * String => Nonempty {
    Prefix = 97+
    Failure = "missing mark"
}

Int * String => Many {
    Prefix = 97*
}

Int * String => Token {
    Prefix = "ab"
    Failure = "missing token"
}"#;
    let mut program = derive(spec).unwrap();
    program.push_str(
        r#"
Report = String

ParseStep => Report {
    ParseStep -> (
        * ParseFail { ParseFail.String }
        * ParsePos { ParsePos.Int -> String }
    )
}

Stdout => Run {
"#,
    );
    let mut expected = String::new();
    for s in ["", "a", "b", "aaab", "aaba", "éab"] {
        for i in 0..=s.len() {
            let at = i + 1;
            let tail = &s.as_bytes()[i..];
            let n = tail.iter().take_while(|&&b| b == b'a').count();
            let back = s.as_bytes()[..i]
                .iter()
                .rev()
                .take_while(|&&b| b == b'a')
                .count();
            program.push_str(&format!(
                r#"
    Position({i}) -> Backwards("{s}") -> Print(Stdout)
    {at} -> Many("{s}") -> Print(Stdout)
    {at} -> MaybeMark("{s}") -> Print(Stdout)
    {at} -> Nonempty("{s}") -> Report -> Print(Stdout)
    {at} -> Token("{s}") -> Report -> Print(Stdout)
"#
            ));
            let required = if n == 0 {
                "missing mark".into()
            } else {
                (at + n).to_string()
            };
            let token = if tail.starts_with(b"ab") {
                (at + 2).to_string()
            } else {
                "missing token".into()
            };
            expected.push_str(&format!(
                "{}\n{}\n{}\n{required}\n{token}\n",
                i - back,
                at + n,
                at + n.min(1)
            ));
        }
    }
    program.push_str("    Ok()\n}\n");
    run_core("scans", &program, &expected);
}

#[test]
fn the_name_cannot_supply_a_missing_law() {
    for (line, expected) in [("Ascending", "missing direction"), ("Ties", "missing Ties")] {
        let spec = SORT
            .lines()
            .filter(|s| !s.contains(line))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(derive(&spec).unwrap_err().contains(expected));
    }
    assert!(derive(&SORT.replace("Ascending", "SomethingElse")).is_err());
}

#[test]
fn order_needs_a_unique_lawful_answer() {
    let int = ORD.split("\n\nString").next().unwrap();
    let partial = int.replace("    Less = Int.1 -> Lt(Int.2)\n", "");
    assert!(derive(&partial).unwrap_err().contains("ambiguous"));
    let broken = int.replace("Int.1 -> Lt(Int.2)", "Int.2 -> Lt(Int.1)");
    assert!(derive(&broken).unwrap_err().contains("contradictory"));
    let ieee = int.replace("Int", "Float");
    let err = derive(&ieee).unwrap_err();
    assert!(err.contains("transitivity") && err.contains("NaN"), "{err}");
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

// Reuse the exact same grammar with a fresh name and the opposite
// direction. Run its emitted Canon with both code generators.
#[test]
fn changing_the_equation_changes_the_program() {
    let spec = SORT
        .replace("Sort", "Ranking")
        .replace("Ascending", "Descending");
    let code = derive(&spec).unwrap();
    let program = format!(
        r#"{code}
Stdout => Run {{
    List(1 * 3 * 2 * 1)
        -> Ranking
        -> Folded("" * (Int * String) => String {{ `{{String}}{{Int}}` }})
        -> Print(Stdout)
    Ok()
}}
"#
    );
    run_core("ranking", &program, "3211\n");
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

// The same payload and arrow give three different programs. None of
// the names below is a prelude operation or a backend intrinsic.
#[test]
fn ordered_laws_choose_replacement_retention_or_removal() {
    let mut program = String::new();
    for (name, hit) in [
        ("Offer", "Less ++ [Equal] ++ Greater"),
        ("Switch", "Less ++ Greater"),
        ("Write", "Less ++ [Write] ++ Greater"),
    ] {
        let law = format!(
            r#"{name}<K, V> = Key<K> * Value<V>

<K: Ord, V>({name}<K, V> * Map<K, V>) => Map<K, V> {{
    F(Less ++ Greater) = Less ++ [{name}] ++ Greater
    F(Less ++ [Equal] ++ Greater) = {hit}
}}"#
        );
        let known = &["Height"][..];
        program.push_str(&beyond_map(&map_with(known, &law)));
        for bad in [
            law.replace("Less ++ Greater) =", "Less ++ [Equal] ++ Greater) ="),
            law.replace("Key<K> * Value<V>", "Key<K>"),
            law.replace(&format!("[{name}]"), "[Equal]"),
            law.replace(&format!("[{name}]"), "[Other]"),
            law.replace(&format!("[{name}]"), "[Equal] ++ [Equal]"),
        ] {
            assert!(derive(&map_with(known, &bad)).is_err(), "{bad}");
        }
    }
    program.push_str("Stdout => Run {\n");
    for name in ["Offer", "Switch", "Write"] {
        program.push_str("    Map<Int, Int>()");
        for (key, value) in [(2, 20), (1, 10), (3, 30), (1, 11), (3, 31)] {
            program.push_str(&format!(" -> {name}(Key({key}) * Value({value}))"));
        }
        program.push_str(" -> Values -> Json -> Print(Stdout)\n");
    }
    program.push_str("    Ok()\n}\n");
    run_core("ordered_laws", &program, "[10,20,30]\n[20]\n[11,20,31]\n");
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
fn deleting_through_the_other_endpoint_uses_complementary_projections() {
    let laws = r#"Extreme<K, V> = Key<K> * Value<V>

JoinedMap<K, V> = Map<K, V>

Rest<K, V> = Map<K, V>

<K, V>(Left<K, V> * Right<K, V>) => JoinedMap<K, V> {
    F = Left ++ Right
}

<K, V>(Node<K, V>) => Extreme<K, V> {
    F(B ++ [A]) = A
}

<K, V>(Map<K, V>) => Rest<K, V> {
    F([]) = []
    F(B ++ [A]) = B
}"#;
    let known = &["Height"][..];
    for bad in [
        laws.replace("F([]) = []", "F([]) = B"),
        laws.replace("F(B ++ [A]) = B", "F(B ++ [A]) = A"),
        laws.replace("    F([]) = []\n", ""),
        // Without a repair no join keeps the balance.
        laws.replace("F(B ++ [A]) = A", "F(B ++ [A]) = B"),
    ] {
        assert!(derive(&map_with(known, &bad)).is_err(), "{bad}");
    }
    let source = beyond_map(&map_with(known, laws));
    // Only the end that is available decides which side is opened.
    assert!(source.contains("Left -> Rest -> Left"), "{source}");
    // The prelude found another join of the same trees.
    let source = source.replace("MapJoined", "Rejoined");
    let source = format!("Rejoined<K, V> = Map<K, V>\n\n{source}");
    let program = format!(
        r#"{source}
Stdout => Run {{
    Map<Int, Int>()
        -> Insert(Key(2) * Value(20))
        -> Insert(Key(1) * Value(10))
        -> Insert(Key(3) * Value(30))
        -> Left
        -> JoinedMap(Map<Int, Int>() -> Insert(Key(5) * Value(50)) -> Right)
        -> Values
        -> Json
        -> Print(Stdout)
    Ok()
}}
"#
    );
    run_core("max_join", &program, "[10,20,30,50]\n");
}

#[test]
fn equality_scans_and_ordered_membership_keep_their_distinct_constraints() {
    let set = include_str!("synthesis/set.eq");
    for bad in [
        set.replace("F(A) = False()", "F(A) = A"),
        set.replace("F(A) = A", "F(A) = B"),
        set.replace("F(A ++ [Equal] ++ B) = A ++ B", "F(A ++ [Equal] ++ B) = B"),
        set.replace("F(A) = A", "F(A ++ [Equal] ++ B) = A ++ B"),
    ] {
        assert!(derive(&bad).is_err(), "{bad}");
    }
    let generated = derive(set).unwrap();
    assert_eq!(generated.matches("Present.Item -> eq(").count(), 2);
    assert_eq!(generated.matches("-> Ord(").count(), 1);
    let map = map_with(&["Height", "Option"], "");
    assert!(derive(&map).is_ok());
    assert!(derive(&map.replace("Some(Equal.Value)", "Some(Equal.Key)")).is_err());
    assert!(derive(&map.replace(
        "F(Less ++ Greater) = None()",
        "F(Less ++ Greater) = Some(Equal.Value)"
    ))
    .is_err());
}

// What brackets surround is kept, two by two when an entry has two fields.
// `split` is the independent reader.
#[test]
fn a_text_gives_the_list_of_what_its_grammar_keeps() {
    let spec = r#"BadQuery = String

Pair = Asked * Given

Asked = String

Given = String

Pairs = List<Pair>

ReadWord = ParseStep

Int * String => ReadWord {
    Prefix = 97..122 97..122*
    Failure = "expected a word"
}

String => Result<Pairs, BadQuery> {
    Whole = [ReadWord] "=" [ReadWord] ("&" [ReadWord] "=" [ReadWord])*
    End = "too short"
    Failure = "unexpected byte"
}"#;
    for (old, new, reason) in [
        (
            "(\"&\" [ReadWord] \"=\" [ReadWord])*",
            "(\"&\" [ReadWord])*",
            "before Pair is complete",
        ),
        ("Pairs = List<Pair>", "Pairs = Pair", "expected a cursor"),
        (
            "[ReadWord] \"=\" [ReadWord] (",
            "[97] \"=\" [ReadWord] (",
            "one constructor reads",
        ),
    ] {
        assert!(spec.contains(old), "{old}");
        let error = derive(&spec.replace(old, new)).expect_err(new);
        assert!(error.contains(reason), "{error}");
    }
    let mut program = derive(spec).unwrap();
    program.push_str(
        r#"
Told = String

String => Told {
    String -> Pairs -> (
        * Err<BadQuery> { BadQuery }
        * Ok<Pairs> { Pairs -> List((Pair) => String { `{Pair.Given}<{Pair.Asked}` }) -> Json }
    )
}

Stdout => Run {
"#,
    );
    let mut expected = String::new();
    let word = |w: &str| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase());
    for query in [
        "a=b",
        "a=b&cd=ef&g=hij",
        "",
        "a",
        "a=",
        "a=b&",
        "a=b&c",
        "a=b;c=d",
        "a=b&c=D",
        "=a",
    ] {
        let pairs = query
            .split('&')
            .map(|p| p.split_once('=').filter(|(a, b)| word(a) && word(b)));
        let line = match pairs.collect::<Option<Vec<_>>>() {
            Some(pairs) => {
                let pairs = pairs.iter().map(|(a, b)| format!("\"{b}<{a}\""));
                format!("[{}]", pairs.collect::<Vec<_>>().join(","))
            }
            None => "refused".into(),
        };
        expected.push_str(&format!("{line}\n"));
        program.push_str(&format!("    \"{query}\" -> Told -> Print(Stdout)\n"));
    }
    program.push_str("    Ok()\n}\n");
    check_core("kept_pairs", &program, |out| {
        let messages = ["too short", "unexpected byte", "expected a word"];
        let lines = std::str::from_utf8(out).unwrap().lines();
        let lines = lines.map(|l| if messages.contains(&l) { "refused" } else { l });
        assert!(
            lines.eq(expected.lines()),
            "{}",
            String::from_utf8_lossy(out)
        );
    });
}

// Every way for laws to say nothing, too much or two things ends in a
// refusal that names the operation.
#[test]
fn laws_that_do_not_say_one_thing_are_refused() {
    let map = include_str!("synthesis/map.eq");
    let set = include_str!("synthesis/set.eq");
    let limbs = include_str!("synthesis/limbs.eq");
    let with = |text: &str, old: &str, new: &str| {
        assert!(text.contains(old), "{old}");
        text.replacen(old, new, 1)
    };
    let int = |laws: &str| format!("Kind = Bool\n\nInt => Kind {{\n{laws}\n}}\n");
    let list =
        |laws: &str| format!("Twice<T> = List<T>\n\n<T>(List<T>) => Twice<T> {{\n{laws}\n}}\n");
    let text = |law: &str| {
        format!("Read = ParseStep\n\nInt * String => Read {{\n    Prefix = {law}\n    Failure = \"no\"\n}}\n")
    };
    for (case, spec, reason) in [
        (
            "contradictory",
            int("    False = ..5\n    True = 3.."),
            "contradictory equations at 3",
        ),
        (
            "incomplete",
            int("    False = ..5\n    True = 7.."),
            "no equation at 6",
        ),
        (
            "incomplete list",
            list("    F([T]) = [T]"),
            "missing concatenation law",
        ),
        (
            "no result for an empty map",
            with(map, "    Empty = []\n", "Empty denotes no word"),
            "",
        ),
        (
            "ambiguous text",
            text("\"a\" + \"a\" \"b\"may be read in two ways"),
            "",
        ),
        (
            "circular text",
            text("Read \"a\" + \"b\"would call itself"),
            "",
        ),
        ("endless text", text("\"a\" Read"), "no text is finite"),
        (
            "duplicates",
            with(
                set,
                "Less ++ [Equal] ++ Greater\n",
                "Less ++ [Equal] ++ [Equal] ++ Greater\n",
            ),
            "breaks an invariant",
        ),
        (
            "out of order",
            with(
                set,
                "    F(A) = A\n    F(A ++ [Equal] ++ B) = A ++ B",
                "    F = Set ++ [Remove]",
            ),
            "out of order or hold a key twice",
        ),
        (
            "overflow",
            with(limbs, "1073741823", "9223372036854775807"),
            "within the search bounds",
        ),
        (
            "effect",
            "Loud = String\n\nStdout => Loud {\n    F(A) = A\n}\n".into(),
            "neither a list nor a text",
        ),
        (
            "too hard",
            with(
                map,
                "    F(Node) = F(Left) -> Maximum(F(Right)) -> Sum(1)",
                "    F(Node) = F(Left) -> Maximum(F(Right)) -> Sum(9)",
            ),
            "within the search bounds",
        ),
    ] {
        let error = derive(&spec).expect_err(case);
        assert!(error.contains(reason), "{case}: {error}");
    }
}

// Two trees with other names and another gap. The spec is the only thing
// they share with the prelude, so nothing can rest on a name.
#[test]
fn a_renamed_tree_with_a_wider_gap_is_still_balanced() {
    let map = include_str!("synthesis/map.eq").split("\n\n");
    let map = map.filter(|b| !b.contains("Entries") && !b.starts_with("Entry"));
    let mut spec = map.collect::<Vec<_>>().join("\n\n");
    for (old, new) in [
        ("MaxGap = 1", "MaxGap = 2"),
        ("Contains", "Holds"),
        ("Empty", "Bare"),
        ("Height", "Depth"),
        ("Insert", "Add"),
        ("Keys", "Names"),
        ("Key", "Label"),
        ("Left", "Lower"),
        ("Length", "Count"),
        ("Map", "Chart"),
        ("Node", "Knot"),
        ("Remove", "Drop"),
        ("Right", "Upper"),
        ("Values", "Loads"),
        ("Value", "Worth"),
    ] {
        spec = spec.replace(old, new);
    }
    let source = derive(&spec).unwrap();
    assert!(source.contains("sum(2)"));
    let mut program = source
        + r#"
Dump = String

<K, V>(Chart<K, V>) => Dump {
    Chart -> (
        * Bare { "." }
        * Knot { `{Knot.Depth} {Knot.Label} {Knot.Worth} {Knot.Lower -> Dump} {Knot.Upper -> Dump}` }
    )
}

Stdout => Run {
"#;
    let mut expected = Vec::new();
    let sample = "Chart<Int, Int>() -> Add(Label(2) * Worth(20)) -> Add(Label(1) * Worth(10))";
    for seen in [
        "Names -> Json",
        "Loads -> Json",
        "Count",
        "Holds(1)",
        "Holds(3)",
    ] {
        program.push_str(&format!("    {sample} -> {seen} -> Print(Stdout)\n"));
    }
    let mut seed = 1;
    for _ in 0..6 {
        let mut map = std::collections::BTreeMap::new();
        program.push_str("    Chart<Int, Int>()");
        for i in 0..24 {
            seed = (seed * 75 + 74) % 65537;
            let key = seed % 17;
            if i % 3 == 2 {
                map.remove(&key);
                program.push_str(&format!(" -> Drop({key})"));
            } else {
                map.insert(key, i);
                program.push_str(&format!(" -> Add(Label({key}) * Worth({i}))"));
            }
        }
        program.push_str(" -> Dump -> Print(Stdout)\n");
        expected.push(map.into_iter().collect::<Vec<_>>());
    }
    program.push_str("    Ok()\n}\n");
    check_core("renamed_tree", &program, |out| {
        let trees = out.strip_prefix(b"[1,2]\n[10,20]\n2\nTrue\nFalse\n");
        judge(trees.unwrap(), &expected, 2);
    });
}

// Structures the prelude does not have: a list that grows at its end, a
// tree without balance and a balanced tree whose entries are its leaves.
#[test]
fn unknown_structures_follow_from_their_views() {
    let line = derive(include_str!("synthesis/line.eq")).unwrap();
    run_core(
        "line",
        &format!(
            r#"{line}
Stdout => Run {{
    Line<Int>() -> Push(2) -> Push(3) -> Push(1) -> Push(2) -> Drop(3) -> Push(5) -> Lasts -> Json -> Print(Stdout)
    Line<Int>() -> Push(2) -> Push(3) -> Push(1) -> Total -> Print(Stdout)
    Line<Int>() -> Push(2) -> Push(3) -> Seen(3) -> Print(Stdout)
    Line<Int>() -> Push(2) -> Push(3) -> Seen(4) -> Print(Stdout)
    Ok()
}}
"#
        ),
        "[5,2,1]\n9\nTrue\nFalse\n",
    );
    let bush = derive(include_str!("synthesis/bush.eq")).unwrap();
    // Nothing asks for balance, so no size is ever compared.
    assert!(!bush.contains("Gt("));
    run_core(
        "bush",
        &format!(
            r#"{bush}
Dump = String

<K>(Bush<K>) => Dump {{
    Bush -> (
        * Bud {{ "." }}
        * Twig {{ `{{Twig.Lower -> Dump}} {{Twig.Item}} {{Twig.Upper -> Dump}}` }}
    )
}}

Stdout => Run {{
    Bush<Int>() -> Plant(2) -> Plant(1) -> Plant(4) -> Plant(3) -> Plant(4) -> Uproot(2) -> Dump -> Print(Stdout)
    Ok()
}}
"#
        ),
        ". 1 . 3 . 4 .\n",
    );
}

#[test]
fn a_rope_is_joined_without_losing_its_balance() {
    fn visit(tokens: &mut std::str::SplitWhitespace<'_>, items: &mut Vec<usize>) -> i32 {
        match tokens.next().unwrap() {
            "." => 0,
            "tip" => {
                items.push(tokens.next().unwrap().parse().unwrap());
                1
            }
            tall => {
                let left = visit(tokens, items);
                let right = visit(tokens, items);
                assert!((left - right).abs() <= 1, "unbalanced");
                assert_eq!(tall.parse(), Ok(left.max(right) + 1), "stale size");
                left.max(right) + 1
            }
        }
    }

    let mut program = derive(include_str!("synthesis/rope.eq")).unwrap()
        + r#"
Dump = String

<T>(Rope<T>) => Dump {
    Rope -> (
        * Fork { `{Fork.Tall} {Fork.Left -> Dump} {Fork.Right -> Dump}` }
        * Nil { "." }
        * Tip { `tip {Tip.Item}` }
    )
}

Stdout => Run {
"#;
    let row = |range: std::ops::Range<usize>| {
        let mut out = String::from("Rope<Int>()");
        for i in range {
            out.push_str(&format!(" -> Grow({i})"));
        }
        out
    };
    let splits = [(0, 9), (9, 9), (1, 30), (29, 30), (14, 40)];
    for (cut, end) in splits {
        let (a, b) = (row(0..cut), row(cut..end));
        program.push_str(&format!(
            "    {a} -> Left -> Glued({b} -> Right) -> Dump -> Print(Stdout)\n"
        ));
    }
    program.push_str(&format!(
        "    {} -> Items -> Json -> Print(Stdout)\n",
        row(1..4)
    ));
    program.push_str("    Ok()\n}\n");
    check_core("rope", &program, |out| {
        let trees = out.strip_suffix(b"[1,2,3]\n").unwrap();
        let lines = std::str::from_utf8(trees).unwrap().lines();
        assert_eq!(lines.clone().count(), splits.len());
        for (line, (_, end)) in lines.zip(splits) {
            let mut items = Vec::new();
            visit(&mut line.split_whitespace(), &mut items);
            assert_eq!(items, (0..end).collect::<Vec<_>>());
        }
    });
}

// Check the actual Wasm result, independently of the synthesis model.
// A preorder dump includes every empty child and cached height.
// Compare with the integers of Rust, in several bases and with the digit
// of weight one at either end.
#[test]
fn numbers_in_any_base_follow_from_the_value_of_a_digit() {
    let spec = include_str!("synthesis/digits.eq");
    let little = "[Int] ++ Digits = Int";
    let big = "Digits ++ [Int] = Int";
    for (name, base, front, spec) in [
        ("thousand", 1000, true, spec.to_string()),
        (
            "seven",
            7,
            false,
            spec.replace(little, big)
                .replace("1000", "7")
                .replace("999", "6"),
        ),
        (
            "binary",
            1 << 30,
            true,
            spec.replace("1000", "1073741824")
                .replace("999", "1073741823")
                .replace("10^", "2^"),
        ),
    ] {
        let power: i128 = if name == "binary" { 2 } else { 10 };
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
        let mut lines = String::new();
        let mut expected = vec![];
        for (i, a) in values.iter().enumerate() {
            let b = &values[(i * 5 + 2) % values.len()];
            let scale = i as i64 % 7;
            let shift = [0, 1, 2, 3, 9, 14][i % 6];
            let (a2, b2) = (i128::from(*a), i128::from(*b));
            let (low, high) = (a.min(b), a.max(b));
            for (call, value) in [
                (format!("Digits({a}) -> Plus(Digits({b}))"), a2 + b2),
                (
                    format!("Digits({high}) -> Minus(Digits({low}))"),
                    (a2 - b2).abs(),
                ),
                (
                    format!("Digits({a}) -> Scaled({scale})"),
                    a2 * i128::from(scale),
                ),
                (
                    format!("Digits({a}) -> Shifted({shift})"),
                    a2 * power.pow(shift),
                ),
                (format!("Digits({a}) -> Times(Digits({b}))"), a2 * b2),
            ] {
                lines.push_str(&format!("    {call} -> Json -> Print(Stdout)\n"));
                expected.push(value);
            }
            lines.push_str(&format!(
                "    Digits({a}) -> Less(Digits({b})) -> Flag -> Json -> Print(Stdout)\n"
            ));
            expected.push((a < b).into());
        }
        let program = derive(&spec).unwrap() + "Flag = List<Int>\n\nBool => Flag {\n    Bool -> (\n        * False { List() -> Flag }\n        * True { List(1) -> Flag }\n    )\n}\n\nStdout => Run {\n" + &lines + "    Ok()\n}\n";
        check_core(name, &program, |out| {
            let out = std::str::from_utf8(out).unwrap();
            assert_eq!(out.lines().count(), expected.len());
            for (line, want) in out.lines().zip(&expected) {
                let digits = line.trim_matches(['[', ']']).split(',');
                let digits = digits.filter(|d| !d.is_empty());
                let mut digits = digits.map(|d| d.parse().unwrap()).collect::<Vec<i128>>();
                assert!(digits.iter().all(|d| (0..base).contains(d)), "{line}");
                if front {
                    digits.reverse();
                }
                let value = digits.iter().fold(0, |v, d| v * base + d);
                assert_eq!(value, *want, "{line}");
            }
        });
    }
}

#[test]
fn numbers_are_refused_when_the_laws_do_not_hold() {
    let spec = include_str!("synthesis/digits.eq");
    for (from, to, message) in [
        ("    [] = 0\n", "", "missing the value of a list"),
        ("Int = 0..999", "Int = 0..998", "the digits must be"),
        ("    Int = 0..999\n", "", "missing the range of a digit"),
        ("    Minus = 0..Digits\n", "", "the result can be negative"),
        (
            "    F = Int\n    Int = 0..",
            "    F = Int",
            "the result can be negative",
        ),
        (
            "F = Digits + Plus",
            "F = Digits + Unknown",
            "unknown value Unknown",
        ),
        ("F = Digits + Plus", "F = Digits + 0.5", "unknown value 0.5"),
        // A product of 64 bits by a digit does not fit an Int.
        (
            "    Scaled = 0..999\n",
            "    Scaled = 0..\n",
            "no derivation",
        ),
        // Nothing divides a list.
        (
            "F = Digits * Scaled",
            "F = 0 - Digits * Scaled",
            "the result can be negative",
        ),
    ] {
        assert!(spec.contains(from), "{from}");
        let error = derive(&spec.replace(from, to)).unwrap_err();
        assert!(error.contains(message), "{to}: {error}");
    }
}

#[test]
fn generated_maps_preserve_entries_balance_and_cached_heights() {
    use std::collections::BTreeMap;

    let mut program = String::from(
        r#"Dump = String

<K, V>(Map<K, V>) => Dump {
    Map -> (
        * Empty { "." }
        * Node { `{Node.Height} {Node.Key} {Node.Value} {Node.Left -> Dump} {Node.Right -> Dump}` }
    )
}

Stdout => Run {
"#,
    );
    let preamble = program.clone();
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
        let mut expr = String::from("Map<Int, Int>()");
        for (i, &key) in edits.iter().enumerate() {
            if key > 0 {
                let value = 100 + i as i32;
                map.insert(key, value);
                expr.push_str(&format!(" -> Insert(Key({key}) * Value({value}))"));
            } else {
                map.remove(&-key);
                expr.push_str(&format!(" -> Remove({})", -key));
            }
            program.push_str(&format!("    {expr} -> Dump -> Print(Stdout)\n"));
            expected.push(map.clone().into_iter().collect::<Vec<_>>());
        }
    }
    program.push_str("    Ok()\n}\n");
    check_core("tree_edits", &program, |out| judge(out, &expected, 1));

    // Keep separate compilation units within the self-hosted compiler's
    // arena. Both programs must compile without a reference fallback.
    let mut program = preamble;
    expected.clear();
    // Build each side independently. These heights cannot occur on
    // the ordinary single-edit path. Exercise both directions, wrapping
    // a central entry and concatenating two nonempty maps.
    for (left, right) in [(0, 31), (31, 0), (1, 63), (63, 1), (3, 32), (32, 3)] {
        let mut entries = Vec::new();
        let mut build = |range: std::ops::Range<i32>| {
            let mut expr = String::from("Map<Int, Int>()");
            for key in range {
                let value = key + 100;
                entries.push((key, value));
                expr.push_str(&format!(" -> Insert(Key({key}) * Value({value}))"));
            }
            expr
        };
        let a = build(0..left);
        let b = build(65..65 + right);
        program.push_str(&format!(
            "    {a} -> Left -> MapJoined({b} -> Right) -> Dump -> Print(Stdout)\n"
        ));
        expected.push(entries.clone());
        entries.insert(left as usize, (64, 164));
        program.push_str(&format!("    {a} -> Left -> NodeBalanced(Key(64) * {b} -> Right * Value(164)) -> Dump -> Print(Stdout)\n"));
        expected.push(entries);
    }
    program.push_str("    Ok()\n}\n");
    check_core("tree_joins", &program, |out| judge(out, &expected, 1));
}

// Read a preorder dump back, checking the balance and every cached size.
fn visit(
    tokens: &mut std::str::SplitWhitespace<'_>,
    entries: &mut Vec<(i32, i32)>,
    gap: i32,
) -> i32 {
    let token = tokens.next().unwrap();
    if token == "." {
        return 0;
    }
    let height = token.parse::<i32>().unwrap();
    let key = tokens.next().unwrap().parse().unwrap();
    let value = tokens.next().unwrap().parse().unwrap();
    let left = visit(tokens, entries, gap);
    entries.push((key, value));
    let right = visit(tokens, entries, gap);
    assert!((left - right).abs() <= gap, "unbalanced at {key}");
    assert_eq!(height, left.max(right) + 1, "stale height at {key}");
    height
}

fn judge(out: &[u8], expected: &[Vec<(i32, i32)>], gap: i32) {
    let mut lines = std::str::from_utf8(out).unwrap().lines();
    for want in expected {
        let mut tokens = lines.next().unwrap().split_whitespace();
        let mut entries = Vec::new();
        visit(&mut tokens, &mut entries, gap);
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
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let program = canon::syntax::format(program).unwrap();
    run_in(&dir, &program, |out| {
        assert_eq!(out, expected.as_bytes(), "{name}")
    });
}

fn run_core(name: &str, program: &str, expected: &str) {
    check_core(name, program, |out| assert_eq!(out, expected.as_bytes()));
}

// What the solver writes is the core, which only a package may be.
fn check_core(name: &str, program: &str, check: impl Fn(&[u8])) {
    let name = format!("{name}@1.0.0");
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    // The internal notation capitalises a function.
    let mut program = program.replace(": Ord", ": ord");
    let prelude = [
        "Add", "Contains", "Filter", "Ge", "Gt", "Insert", "Le", "Maximum", "Minimum", "Ne", "Not",
        "Ord", "Remove",
    ];
    for name in canon::ast::builtin_pipe_vocabulary().chain(prelude) {
        let declared = |line: &str| {
            line.strip_prefix(name)
                .is_some_and(|rest| rest.starts_with([' ', '<']) && rest.contains(" = "))
        };
        if !program.lines().any(declared) {
            let written = canon::ast::lowercased(name);
            for end in ["(", ")", " ", "\n", "}"] {
                program =
                    program.replace(&format!("-> {name}{end}"), &format!("-> {written}{end}"));
            }
        }
    }
    run_in(&dir, &program, check);
}

fn run_in(dir: &std::path::Path, program: &str, check: impl Fn(&[u8])) {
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
