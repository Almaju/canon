//! Exercise the exact solver used by build.rs, including rejected inputs.
#[path = "../src/synthesis/mod.rs"]
mod synthesis;
use canon::formatter;
use synthesis::derive;

const SORT: &str = include_str!("../packages/canon/src/sort.eq");
const ORD: &str = include_str!("../packages/canon/src/ord.eq");

// Count declarations, not files, types or synthesized helpers. Read
// the entire shipped wrapper tier through the same parser as the loader.
#[test]
fn prelude_inventory() {
    use canon::{ast::Item, lexer::Scanner, parser::Parser};
    let pkg = canon::loader::bundled_package("canon").unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("packages/canon/src");
    let mut generated = 0;
    let mut handwritten = 0;
    for file in pkg.files {
        let path = root.join(file.path);
        if let Some(spec) = file.equations {
            let source = derive(spec).unwrap();
            assert_eq!(source, file.source, "{}", file.path);
            assert_eq!(formatter::format(&source).unwrap(), source);
            let count = spec.lines().filter(|line| line.ends_with(" {")).count();
            generated += count;
            println!(
                "equations {count:3} {}",
                path.with_extension("eq").display()
            );
        }
        if path.is_file() {
            let source = std::fs::read_to_string(&path).unwrap();
            let module = Parser::new(Scanner::new(&source).scan_tokens().unwrap())
                .parse()
                .unwrap();
            let count = module
                .items
                .iter()
                .filter(|item| matches!(item, Item::Function(_)))
                .count();
            if count > 0 {
                assert!(file.path.starts_with("wasi/"), "{}", file.path);
                handwritten += count;
                println!("Canon     {count:3} {}", path.display());
            }
        }
    }
    println!(
        "equations {generated}, handwritten {handwritten}, total {}",
        generated + handwritten
    );
    assert_eq!((generated, handwritten), (234, 12));
}

// Signatures and type definitions shipped by main at 483eb898.
// Modules may be regrouped and identical aliases shared.
#[test]
fn preserves_the_entire_prelude_interface() {
    let mut api = std::collections::BTreeSet::new();
    let pkg = canon::loader::bundled_package("canon").unwrap();
    for file in pkg.files {
        for block in file.source.trim().split("\n\n") {
            let head = block.split(" {\n").next().unwrap();
            api.insert(head.split_whitespace().collect::<Vec<_>>().join(" "));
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

#[test]
fn map_repair_needs_the_invariants_and_responds_to_the_gap() {
    let spec = include_str!("../packages/canon/src/map.eq");
    for bad in [
        spec.replace("    Inorder = Left ++ [Key * Value] ++ Right\n", ""),
        spec.replace("[Key * Value]", "[Key]"),
        spec.replace("++ Right", "++ Left"),
        spec.replace("MaxGap = 1", "MaxGap = 0"),
        spec.replace("MaxGap = 1", "Helpers = A * B"),
        spec.replace("RotatedLeft * RotatedRight", "RotatedRight * RotatedRight"),
        spec.replace("RotatedLeft<K, V> = Map<K, V>", "RotatedLeft<K, V> = Bool"),
    ] {
        assert!(derive(&bad).is_err(), "{bad}");
    }
    let renamed = spec
        .replace("Balanced", "Repair")
        .replace("Rotated", "Turn");
    let strict = derive(&renamed).unwrap();
    let relaxed = derive(&renamed.replace("MaxGap = 1", "MaxGap = 2")).unwrap();
    assert!(strict.contains("TurnLeft"));
    assert!(strict.contains("Gt(Right -> Height -> Sum(1))"));
    assert!(relaxed.contains("Gt(Right -> Height -> Sum(2))"));
}

#[test]
fn composition_checks_dependencies_and_reconstructs_in_order() {
    let laws = "Int => Pair {\n    F = @X -> Sum(2)\n    @X = Int -> Product(3)\n}";
    let expected = formatter::format("Int => Pair { Int -> Product(3) -> Sum(2) }").unwrap();
    assert_eq!(derive(laws).unwrap(), expected);
    for bad in [
        laws.replace("@X ->", "@Y ->"),
        laws.replace("Int ->", "@X ->"),
        laws.replace("@X -> Sum", "Int -> Sum"),
        laws.replace("Sum(2)", "Sum(@X)"),
        laws.replace("Sum(2)", "Sum(2)\n    @X = Int"),
    ] {
        assert!(derive(&bad).is_err(), "{bad}");
    }
}

#[test]
fn projection_and_sequence_rules_reject_invalid_domains() {
    for bad in [
        "String => Code {\n    Whole = 21\n}",
        "Int => Digit {\n    Alphabet = \"0120\"\n}",
        "Int => Digit {\n    Digit = 0 mod 60\n}",
        "Int => Digit {\n    Digit = 1 mod 1\n}",
        "Int => Digit {\n    Digit = 9223372036854775807 mod 2\n}",
        "Int * String => Token {\n    Sequence = +1\n}",
        "Int * String => Token {\n    Sequence = Token\n}",
        "Int * String => Token {\n    Sequence = Ws +1\n}",
    ] {
        assert!(derive(bad).is_err(), "{bad}");
    }
    let src = "ParseStep * String => Tail {\n    Sequence = Ws Item\n}";
    let derived = derive(src).unwrap();
    assert!(derived.contains("ParseFail { ParseFail }"));
    assert_eq!(derived.matches("Ws(String)").count(), 1);
    assert_eq!(derived.matches("Item(String)").count(), 1);
}

#[test]
fn signed_digit_projection_matches_truncating_division() {
    let spec = "Part = Int\n\nInt => Part {\n    Digit = 60 mod 60\n}";
    let code = derive(spec).unwrap();
    let mut program = format!("{code}\nStdout => Run {{\n");
    let mut expected = String::new();
    for n in [0, 1, 59, 60, 61, 3599, 3600, 3601, 86400, i64::MAX] {
        program.push_str(&format!("    {n} -> Part -> Print(Stdout)\n"));
        let minus = format!("0 -> Difference({n})");
        program.push_str(&format!("    {minus} -> Part -> Print(Stdout)\n"));
        let value = n / 60 % 60;
        expected.push_str(&format!("{value}\n{}\n", -value));
    }
    program.push_str("    Ok()\n}\n");
    run_both("signed_digits", &program, &expected);
}

#[test]
fn case_partitions_require_complete_disjoint_rows() {
    let table = r#"Choice = Int

Bool^2 => Choice {
    Observe False + True = Bool.1
    Observe False + True = Bool.2
    False _ = 4
    True False = 5
    True True = 6
}"#;
    for missing in ["False", "Greater + Less", "Some<T>", "Ok<T>"] {
        let rows = missing
            .split(" + ")
            .map(|tag| format!("    {tag} = 4\n"))
            .collect::<String>();
        let spec = format!("Bool => Choice {{\n    Observe {missing} = Bool\n{rows}}}");
        assert!(derive(&spec).unwrap_err().contains("expected outcomes"));
    }
    let body = derive(table).unwrap();
    assert_eq!(body.matches("Bool.2").count(), 1);
    let swapped = table.replace(
        "True False = 5\n    True True = 6",
        "True True = 6\n    True False = 5",
    );
    assert_eq!(derive(&swapped).unwrap(), body);
    for bad in [
        table.replace("    True True = 6\n", ""),
        table.replace("True True = 6", "True False = 6"),
        table.replace("True True = 6", "True _ = 6"),
        table.replace("True True = 6", "True Maybe = 6"),
        table.replace("True True = 6", "True = 6"),
        table.replace("False + True", "False + False"),
        table.replace("Bool.1", "Bool.1\n    Observe False + True = Bool.1"),
    ] {
        assert!(derive(&bad).is_err(), "{bad}");
    }
    let program = format!(
        r#"{body}
Stdout => Run {{
    False() -> Choice(False()) -> Print(Stdout)
    False() -> Choice(True()) -> Print(Stdout)
    True() -> Choice(False()) -> Print(Stdout)
    True() -> Choice(True()) -> Print(Stdout)
    Ok()
}}
"#
    );
    run_both("choice", &program, "4\n4\n5\n6\n");
}

#[test]
fn finite_relations_reject_overlaps_holes_and_unknown_inputs() {
    let spec = "Letter = Bool\n\nInt => Letter {\n    True = 1..3\n    False = 3..5\n}";
    assert!(derive(spec).unwrap_err().contains("contradictory"));
    assert!(derive(&spec.replace("3..5", "4..5")).is_err());
    assert!(derive(&spec.replace("Int =>", "String =>")).is_err());
    assert!(derive("Int => String {\n    \"x\" = 0\n}").is_err());
    assert!(derive("Int => String {\n    \"x\" = 0\n    \"y\" = _\n}").is_ok());
}

#[test]
fn traversals_require_exactly_one_visit_to_every_child() {
    let spec = include_str!("../packages/canon/src/map-folds.eq");
    for bad in [
        "Left ++ [Node]",
        "Left ++ [Node] ++ Left",
        "Key ++ [Node] ++ Right",
        "Left ++ Right",
    ] {
        assert!(derive(&spec.replacen("Left ++ [Node] ++ Right", bad, 1)).is_err());
    }
    assert!(derive(&spec.replace("[Node.Key]", "[Node.Value]")).is_err());
    let word = include_str!("../packages/canon/src/reverse.eq");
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
    run_both(
        "fresh",
        &program,
        "False\nTrue\nFalse\nTrue\nTrue\nFalse\nFalse\nTrue\n54321\n",
    );
}

#[test]
fn scans_need_progress_and_an_unambiguous_continuation() {
    let spec = include_str!("../packages/canon/src/prefixes.eq");
    for bad in [
        spec.replace("IsDigit*", "IsDigit?"),
        spec.replace("IsDigit*", "IsWs*"),
        spec.replace("IsSign?", "IsSign+"),
        spec.replace("IsWs*", "*"),
        spec.replace("IsDigit+", "IsDigit**"),
        spec.replace("\"true\"", "\"\""),
        spec.replace("\"true\"", "\"a\\nb\""),
        spec.replace("    Failure = \"expected null\"\n", ""),
        spec.replace("AfterDigits = Int", "AfterDigits = ParseStep"),
    ] {
        assert!(derive(&bad).is_err(), "{bad}");
    }
}

#[test]
fn scans_follow_the_laws_at_every_byte_boundary() {
    let spec = r#"Backwards = Int

Many = Int

Mark = Bool

MaybeMark = Int

Nonempty = ParseStep

Token = ParseStep

Position * String => Backwards {
    Suffix = Mark*
}

Int => Mark {
    True = 97
}

Int * String => MaybeMark {
    Prefix = Mark?
}

Int * String => Nonempty {
    Prefix = Mark+
    Failure = "missing mark"
}

Int * String => Many {
    Prefix = Mark*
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
    run_both("scans", &program, &expected);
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
FloatCode = String

Id = Int

Pair = Id * Rank

Rank = Int

Float => FloatCode {
    Float -> Eq(Float) -> (
        * False { "N" }
        * True { Float -> Lt(2.0) -> (
            * False { "3" }
            * True { "1" }
        ) }
    )
}

Pair^2 => Ord {
    Pair.1.Rank -> Ord(Pair.2.Rank) -> (
        * Equal { Pair.1.Id -> Ord(Pair.2.Id) }
        * Greater { Greater() }
        * Less { Less() }
    )
}

Stdout => Run {
    List(0.0 -> Quotient(0.0) * 3.0 * 1.0 * 0.0 -> Quotient(0.0))
        -> Sort
        -> Folded("" * (Float * String) => String { `{String}{Float -> FloatCode}` })
        -> Print(Stdout)
    List(Id(2) -> Pair(Rank(1)) * Id(1) -> Pair(Rank(1)) * Id(3) -> Pair(Rank(0)))
        -> Sort
        -> Folded("" * (Pair * String) => String { `{String}{Pair.Id}` })
        -> Print(Stdout)
    Ok()
}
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
    run_both("ranking", &program, "3211\n");
}

// The plan checker reasons about abstract ranks. Exercise the emitter,
// cursor arithmetic and both Wasm backends with distinguishable ties.
#[test]
fn every_small_priority_list_is_stable() {
    let tickets = include_str!("runtime/stable_tickets.can");
    let (defs, run) = tickets.split_once("Stdout => Run {").unwrap();
    let (_, fold) = run.split_once("-> Sort").unwrap();
    let (fold, _) = fold.split_once("Ok()").unwrap();
    let mut program = format!("{defs}Stdout => Run {{\n");
    program.push_str(&format!(
        r#"List(Id("A") -> Ticket(Priority(0))) -> Take(0) -> Sort{fold}"#
    ));
    let mut expected = String::from("\n");
    for len in 1..=4 {
        for pattern in 0..3usize.pow(len) {
            let mut items = Vec::new();
            let mut ids = Vec::new();
            for i in 0..len {
                let key = pattern / 3usize.pow(i) % 3;
                let id = (b'A' + i as u8) as char;
                items.push(format!(r#"Id("{id}") -> Ticket(Priority({key}))"#));
                ids.push((key, id));
            }
            program.push_str(&format!("List({}) -> Sort{}\n", items.join(" * "), fold));
            ids.sort_by_key(|&(key, _)| key);
            expected.extend(ids.iter().map(|&(_, id)| id));
            expected.push('\n');
        }
    }
    program.push_str("    Ok()\n}\n");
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
        let spec = format!(
            r#"{name}<K, V> = Key<K> * Value<V>

<K: Ord, V>({name}<K, V> * Map<K, V>) => Map<K, V> {{
    F(Less ++ Greater) = Less ++ [{name}] ++ Greater
    F(Less ++ [Equal] ++ Greater) = {hit}
}}"#
        );
        program.push_str(&derive(&spec).unwrap());
        program.push('\n');
        for bad in [
            spec.replace("Less ++ Greater) =", "Less ++ [Equal] ++ Greater) ="),
            spec.replace("Key<K> * Value<V>", "Key<K>"),
            spec.replace(&format!("[{name}]"), "[Equal]"),
            spec.replace(&format!("[{name}]"), "[Other]"),
            spec.replace(&format!("[{name}]"), "[Equal] ++ [Equal]"),
        ] {
            assert!(derive(&bad).is_err(), "{bad}");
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
    run_both("ordered_laws", &program, "[10,20,30]\n[20]\n[11,20,31]\n");
}

#[test]
fn ordered_sets_and_lookups_on_both_backends() {
    let mut program = String::from("Stdout => Run {\n");
    let mut expected = String::new();
    for code in 0..81 {
        let mut items = std::collections::BTreeSet::new();
        program.push_str("    Set<Int>()");
        for k in 0..4 {
            let item = (code / 3_i32.pow(k)) % 3;
            items.insert(item);
            program.push_str(&format!(" -> Add({item})"));
        }
        program.push_str(" -> Items -> Json -> Print(Stdout)\n");
        let values = items.iter().map(i32::to_string).collect::<Vec<_>>();
        expected.push_str(&format!("[{}]\n", values.join(",")));
    }
    for key in 0..=6 {
        program.push_str(&format!(
            r#"    Map<Int, Int>()
        -> Insert(Key(3) * Value(30))
        -> Insert(Key(1) * Value(10))
        -> Insert(Key(5) * Value(50))
        -> Value({key}) -> (
            * None => Unit {{ "missing" -> Print(Stdout) }}
            * Some<Value> => Unit {{ Value -> Print(Stdout) }}
        )
"#
        ));
        if key % 2 == 0 {
            expected.push_str("missing\n");
        } else {
            expected.push_str(&format!("{}\n", key * 10));
        }
    }
    program.push_str("    Ok()\n}\n");
    run_both("ordered_collections", &program, &expected);
}

#[test]
fn deleting_through_the_other_endpoint_uses_complementary_projections() {
    let spec = r#"Extreme<K, V> = Key<K> * Value<V>

JoinedMap<K, V> = Map<K, V>

Rest<K, V> = Map<K, V>

<K, V>(Left<K, V> * Right<K, V>) => JoinedMap<K, V> {
    F(Left * Right) = Left ++ Right
}

<K, V>(Node<K, V>) => Extreme<K, V> {
    F(B ++ [A]) = A
}

<K, V>(Map<K, V>) => Rest<K, V> {
    F([]) = []
    F(B ++ [A]) = B
}"#;
    for bad in [
        spec.replacen("B ++ [A]", "[A] ++ B", 1),
        spec.replace("F([]) = []", "F([]) = B"),
        spec.replace("F(B ++ [A]) = B", "F(B ++ [A]) = A"),
        spec.replace("Left ++ Right", "Right ++ Left"),
        spec.replace("    F([]) = []\n", ""),
    ] {
        assert!(derive(&bad).is_err(), "{bad}");
    }
    let source = derive(spec).unwrap();
    assert!(source.contains("Node.Right -> ("));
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
    run_both("max_join", &program, "[10,20,30,50]\n");
}

#[test]
fn equality_scans_and_ordered_membership_keep_their_distinct_constraints() {
    let set = include_str!("../packages/canon/src/set.eq");
    for bad in [
        set.replace("F(A) = False()", "F(A) = A"),
        set.replace("F(A) = A", "F(A) = B"),
        set.replace("F(A ++ [Equal] ++ B) = A ++ B", "F(A ++ [Equal] ++ B) = B"),
        set.replace("F(A) = A", "F(A ++ [Equal] ++ B) = A ++ B"),
    ] {
        assert!(derive(&bad).is_err(), "{bad}");
    }
    let generated = derive(set).unwrap();
    assert_eq!(generated.matches("Entry.Item -> Eq(").count(), 2);
    assert_eq!(generated.matches("-> Ord(").count(), 1);
    let map = include_str!("../packages/canon/src/map.eq");
    assert!(derive(&map.replace("Some(Equal.Value)", "Some(Equal.Key)")).is_err());
    assert!(derive(&map.replace(
        "F(Less ++ Greater) = None()",
        "F(Less ++ Greater) = Some(Equal.Value)"
    ))
    .is_err());
}

// Check the actual Wasm result, independently of the synthesis model.
// A preorder dump includes every empty child and cached height.
#[test]
fn generated_maps_preserve_entries_balance_and_cached_heights() {
    use std::collections::BTreeMap;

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
    let verify = |out: &[u8], expected: &[Vec<(i32, i32)>]| {
        let mut lines = std::str::from_utf8(out).unwrap().lines();
        for want in expected {
            let mut tokens = lines.next().unwrap().split_whitespace();
            let mut entries = Vec::new();
            visit(&mut tokens, &mut entries);
            assert_eq!(&entries, want);
            assert_eq!(tokens.next(), None);
        }
        assert_eq!(lines.next(), None);
    };
    check_both("tree_edits", &program, |out| verify(out, &expected));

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
            "    {a} -> Left -> Merged({b} -> Right) -> Dump -> Print(Stdout)\n"
        ));
        expected.push(entries.clone());
        entries.insert(left as usize, (64, 164));
        program.push_str(&format!("    {a} -> Left -> Balanced(Key(64) * {b} -> Right * Value(164)) -> Dump -> Print(Stdout)\n"));
        expected.push(entries);
    }
    program.push_str("    Ok()\n}\n");
    check_both("tree_joins", &program, |out| verify(out, &expected));
}

fn run_both(name: &str, program: &str, expected: &str) {
    check_both(name, program, |out| assert_eq!(out, expected.as_bytes()));
}

fn check_both(name: &str, program: &str, check: impl Fn(&[u8])) {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("main.can"),
        canon::formatter::format(program).unwrap(),
    )
    .unwrap();
    if std::env::var_os("CANON_REFERENCE").is_none() {
        let loaded = canon::loader::load_module(&dir.join("main.can")).unwrap();
        assert!(
            canon::codegen::canonc::generate(&loaded).is_some(),
            "unexpected fallback to reference for {name}"
        );
    }
    for reference in [false, true] {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_canon"));
        cmd.current_dir(&dir).args(["run", "main.can"]);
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
