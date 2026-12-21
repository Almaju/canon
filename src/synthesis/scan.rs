//! Longest matching prefix or suffix at a one-based byte cursor.
//! A successful step removes exactly one byte from the remaining span.
//! A missing byte or failed predicate leaves the cursor untouched.
use super::identifier;

fn literal(s: &str) -> bool {
    s.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .is_some_and(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| matches!(b, b' '..=b'~') && !matches!(b, b'"' | b'\\'))
        })
}

pub fn derive(
    input: &str,
    output: &str,
    ty: &str,
    laws: &[(&str, &str)],
    runs: &std::collections::BTreeMap<&str, &str>,
) -> Result<String, String> {
    if !identifier(output) {
        return Err("expected a cursor result name".into());
    }
    let (cursor, stay, forward, backward) = match input {
        "Int * String" => ("Int", "Int".to_owned(), "Sum(1)", "Difference(1)"),
        "Position * String" => (
            "Position",
            format!("Position -> {output}"),
            "Sum(1) -> Position",
            "Difference(1) -> Position",
        ),
        _ => return Err("expected a byte cursor and string".into()),
    };
    let (test, yes, no) = match (ty, laws) {
        ("Int", [(dir @ ("Prefix" | "Suffix"), pattern)]) => {
            let delta = if *dir == "Prefix" { forward } else { backward };
            let (pred, next) = if let Some(p) = pattern.strip_suffix('*') {
                (p, format!("{cursor} -> {delta} -> {output}(String)"))
            } else if let Some(p) = pattern.strip_suffix('?') {
                (p, format!("{cursor} -> {delta} -> {output}"))
            } else {
                return Err("expected * or ? for an infallible scan".into());
            };
            (pred, next, stay)
        }
        ("ParseStep", [("Prefix", pattern), ("Failure", error)])
            if cursor == "Int" && literal(error) =>
        {
            let fail = format!("ParseFail({error})");
            if literal(pattern) {
                let n = pattern.len() - 2;
                return Ok(format!(
                    r#"Checked(0) -> Matches({pattern} -> Pattern * Int -> Position * String) -> (
                    * False {{ {fail} }}
                    * True {{ Int -> Sum({n}) -> ParsePos }}
                )"#
                ));
            }
            // P+ = P P*. Reuse a checked scan with the same predicate.
            let pred = pattern
                .strip_suffix('+')
                .ok_or("expected literal or nonempty run")?;
            let rest = runs.get(pred).ok_or("missing matching prefix star law")?;
            (
                pred,
                format!("Int -> Sum(1) -> {rest}(String) -> ParsePos"),
                fail,
            )
        }
        _ => return Err("incompatible cursor laws or result".into()),
    };
    if !identifier(test) {
        return Err("expected a byte predicate".into());
    }
    Ok(format!(
        r#"String -> ByteAt({cursor}) -> (
        * None {{ {no} }}
        * Some<Byte> {{ Byte -> {test} -> (
            * False {{ {no} }}
            * True {{ {yes} }}
        ) }}
    )"#
    ))
}

// A composition starts at the input cursor, the start of the string,
// or the cursor of a previous success. A previous failure is absorbing.
// Each stage receives the original string and the preceding result once.
pub fn sequence(input: &str, output: &str, spec: &str) -> Result<String, String> {
    let mut expr = match input {
        "ParseStep * String" => "ParsePos.Int",
        "Int * String" => "Int",
        "String" => "1",
        _ => return Err("expected a cursor or parser result and a string".into()),
    }
    .to_owned();
    let mut parts = spec.split_whitespace().peekable();
    if parts.peek() == Some(&"+1") {
        expr.push_str(" -> Sum(1)");
        parts.next();
    }
    if parts.peek().is_none() || !identifier(output) {
        return Err("empty sequence or invalid result".into());
    }
    for stage in parts {
        if !identifier(stage) || stage == output {
            return Err(format!("invalid sequence stage {stage}"));
        }
        expr.push_str(&format!(" -> {stage}(String)"));
    }
    if input == "ParseStep * String" {
        Ok(format!(
            "ParseStep -> (\n* ParseFail {{ ParseFail }}\n* ParsePos {{ {expr} }}\n)"
        ))
    } else {
        Ok(format!("{expr} -> {output}"))
    }
}
