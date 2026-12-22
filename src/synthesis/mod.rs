//! The solver of the laws `src/laws.rs` reads. An unsupported or
//! underdetermined specification must never turn into a default body.
use std::collections::BTreeMap;

mod induct;
mod lists;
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
        code.extend(view::derive(&types, carrier, &view, &specs)?);
    }
    for (head, (input, output, laws)) in declarations {
        let body = words::derive(input, output, &laws).map_err(|e| format!("{head}: {e}"))?;
        code.push(format!("{head} {{\n{body}\n}}\n\n"));
    }
    code[1..].sort();
    Ok(code.concat())
}
