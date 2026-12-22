//! Closed build-time fragments for the prelude. An unsupported or
//! underdetermined specification must never turn into a default body.
use std::collections::BTreeMap;

mod cases;
mod decompose;
mod ends;
mod finite;
mod formula;
mod lists;
mod order;
mod ordered;
mod scan;
mod search;
mod trees;
mod words;

fn identifier(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_uppercase()) && s.chars().all(|c| c.is_ascii_alphanumeric())
}

pub fn derive(source: &str) -> Result<String, String> {
    let source = source.replace("\r\n", "\n").replace("\n        ", " ");
    let raw = if source.starts_with("<T: Ord>(List<T>) => ") {
        lists::derive(&source)?
    } else {
        module(&source)?
    };
    crate::formatter::format(&raw).map_err(|e| format!("invalid synthesized Canon: {e:?}"))
}

fn module(source: &str) -> Result<String, String> {
    let mut types = BTreeMap::new();
    let mut code = String::new();
    let mut declarations = BTreeMap::new();
    let mut runs = BTreeMap::new();
    let mut ends = BTreeMap::new();
    for block in source.trim().split("\n\n") {
        if !block.contains('\n') {
            if block.contains(" <- ") {
                code.push_str(&format!("{block}\n\n"));
                continue;
            }
            let (name, ty) = block.split_once(" = ").ok_or("expected type definition")?;
            if types.insert(name, ty).is_some() {
                return Err(format!("duplicate type {name}"));
            }
            code.push_str(&format!("{block}\n\n"));
            continue;
        }
        let (head, body) = block.split_once(" {\n").ok_or("expected a constructor")?;
        let (input, output) = head.split_once(" => ").ok_or("expected an arrow")?;
        let laws = body
            .strip_suffix("\n}")
            .ok_or("expected closing brace")?
            .lines()
            .map(|line| {
                line.trim()
                    .split_once(" = ")
                    .ok_or("expected label = observation")
            })
            .collect::<Result<Vec<_>, _>>()?;
        if let ("Int * String", [("Prefix", pattern)]) = (input, laws.as_slice()) {
            if let Some(pred) = pattern.strip_suffix('*') {
                if runs.insert(pred, output).is_some() {
                    return Err(format!("ambiguous prefix scan for {pred}"));
                }
            }
        }
        if declarations.insert(head, (input, output, laws)).is_some() {
            return Err(format!("duplicate declaration {head}"));
        }
    }
    if declarations.is_empty() {
        return Err("missing equations".into());
    }
    // Validate all endpoint laws before resolving a join, even when
    // its complementary projections are declared later in the module.
    for (input, output, laws) in declarations.values() {
        if laws
            .iter()
            .any(|(lhs, _)| matches!(*lhs, "F([A] ++ B)" | "F(B ++ [A])"))
        {
            let end = ends::parse(input, output, laws, &types)?;
            if ends.insert(*output, end).is_some() {
                return Err("duplicate endpoint".into());
            }
        }
    }
    for (head, (input, output, laws)) in declarations {
        let ty = types.get(output).copied().unwrap_or(output);
        if laws
            .iter()
            .any(|(lhs, _)| *lhs == "Inorder" || *lhs == "MaxGap")
        {
            let family =
                trees::derive(input, output, &laws, &types).map_err(|e| format!("{head}: {e}"))?;
            code.push_str(&family);
            continue;
        }
        if let [("F(Left * Right)", "Left ++ Right")] = laws.as_slice() {
            code.push_str(&ends::merge(input, output, &types, &ends)?);
            continue;
        }
        let body = if output == "Ord" {
            finite::derive(input, output, ty, &laws)
        } else if laws.iter().any(|(lhs, _)| {
            lhs.starts_with("F(Less") || *lhs == "F(A)" || *lhs == "F(A ++ [Equal] ++ B)"
        }) {
            ordered::derive(input, output, &laws, &types)
        } else if let Some(end) = ends.get(output) {
            if !laws
                .iter()
                .any(|(lhs, _)| matches!(*lhs, "F([A] ++ B)" | "F(B ++ [A])"))
            {
                return Err("overloaded endpoint".into());
            }
            ends::derive(output, end)
        } else if laws.iter().any(|(lhs, _)| lhs.starts_with("Observe ")) {
            cases::derive(&laws)
        } else if laws.iter().any(|(lhs, _)| *lhs == "F") {
            formula::derive(&laws)
        } else if let [("Sequence", spec)] = laws.as_slice() {
            scan::sequence(input, output, spec)
        } else if let [("Digit", spec)] = laws.as_slice() {
            formula::digit(input, output, spec)
        } else if let [("Alphabet", spec)] = laws.as_slice() {
            formula::alphabet(input, spec)
        } else if let [("Whole", span)] = laws.as_slice() {
            if input != "String" || !identifier(span) {
                return Err("expected a byte span over a string".into());
            }
            Ok(format!(
                "String -> {span}(From(1) * String -> Length -> To)"
            ))
        } else if laws.iter().any(|(lhs, _)| lhs.starts_with("F(")) {
            words::derive(input, output, &laws, &types)
        } else if matches!(input, "Int * String" | "Position * String") {
            scan::derive(input, output, ty, &laws, &runs)
        } else {
            finite::derive(input, output, ty, &laws)
        }
        .map_err(|e| format!("{head}: {e}"))?;
        code.push_str(&format!("{head} {{\n{body}\n}}\n\n"));
    }
    Ok(code)
}
