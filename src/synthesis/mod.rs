//! Closed build-time fragments for the prelude. An unsupported or
//! underdetermined specification must never turn into a default body.
use std::collections::BTreeMap;

mod cases;
mod finite;
mod formula;
mod grammar;
mod induct;
mod lists;
mod number;
mod order;
mod proof;
mod search;
mod trial;
mod view;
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
    let mut views = BTreeMap::new();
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
        let Some((input, output)) = head.split_once(" => ") else {
            if views.insert(head, laws).is_some() {
                return Err(format!("duplicate view {head}"));
            }
            continue;
        };
        if declarations.insert(head, (input, output, laws)).is_some() {
            return Err(format!("duplicate declaration {head}"));
        }
    }
    if declarations.is_empty() {
        return Err("missing equations".into());
    }
    let mut code = vec![code];
    for (carrier, view) in views {
        let sum = *types.get(carrier).ok_or("a view needs its type")?;
        let about = |s: &str| {
            let body = types.get(s).copied().unwrap_or_default();
            s == carrier || body == carrier || sum.split(" + ").any(|v| v == s)
        };
        let mut specs = Vec::new();
        declarations.retain(|head, (input, output, laws)| {
            let inputs = input.split_once(">(").map_or(*input, |(_, i)| i);
            let inputs = inputs.trim_end_matches(')').split(" * ");
            let mut inputs = inputs.map(|s| s.split('^').next().unwrap());
            let mine = laws
                .iter()
                .all(|(lhs, rhs)| *lhs == "F" || lhs.starts_with("F(") || rhs.contains(".."))
                && (about(output) || inputs.any(about));
            if mine {
                specs.push((*head, *input, *output, std::mem::take(laws)));
            }
            !mine
        });
        let derive = if sum == "List<Int>" {
            number::derive
        } else {
            view::derive
        };
        code.extend(derive(&types, carrier, &view, &specs)?);
    }
    let mut texts = Vec::new();
    declarations.retain(|head, (input, output, laws)| {
        let reads = laws
            .iter()
            .any(|(lhs, _)| matches!(*lhs, "Prefix" | "Suffix"));
        let whole = laws.len() > 1 && laws.iter().any(|(lhs, _)| *lhs == "Whole");
        if reads || whole {
            texts.push((*head, *input, *output, std::mem::take(laws)));
        }
        !reads && !whole
    });
    code.extend(grammar::derive(&types, &texts)?);
    for (head, (input, output, laws)) in declarations {
        let ty = types.get(output).copied().unwrap_or(output);
        let body = if output == "Ord" {
            finite::derive(input, output, ty, &laws)
        } else if laws.iter().any(|(lhs, _)| lhs.starts_with("Observe ")) {
            cases::derive(&laws)
        } else if laws.iter().any(|(lhs, _)| *lhs == "F") {
            formula::derive(&laws)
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
            if !input.contains("List<") && !input.contains("String") {
                return Err(format!(
                    "{head}: {input} is neither a list nor a text, so nothing can be said of its parts"
                ));
            }
            words::derive(input, output, &laws)
        } else {
            finite::derive(input, output, ty, &laws)
        }
        .map_err(|e| format!("{head}: {e}"))?;
        code.push(format!("{head} {{\n{body}\n}}\n\n"));
    }
    code[1..].sort();
    Ok(code.concat())
}
