//! A chain of single-use intermediates. A definition may depend on
//! one predecessor, always in receiver position. Removing a definition
//! when it is used rules out cycles and copying an effectful call.
use super::identifier;
use std::collections::BTreeMap;

pub fn derive(laws: &[(&str, &str)]) -> Result<String, String> {
    let mut defs = BTreeMap::new();
    for &(name, expr) in laws {
        if name != "F" && !name.strip_prefix('@').is_some_and(identifier) {
            return Err(format!("invalid observation {name}"));
        }
        if expr.is_empty() || defs.insert(name, expr).is_some() {
            return Err(format!("missing or duplicate image for {name}"));
        }
    }
    let mut key = "F";
    let mut suffix = Vec::new();
    let mut result = loop {
        let expr = defs
            .remove(key)
            .ok_or_else(|| format!("missing or cyclic intermediate {key}"))?;
        if !expr.starts_with('@') {
            break expr.to_string();
        }
        let (prev, step) = expr.split_once(" -> ").ok_or("missing continuation")?;
        if !identifier(prev.trim_start_matches('@')) || step.is_empty() {
            return Err("invalid continuation".into());
        }
        suffix.push(step);
        key = prev;
    };
    if !defs.is_empty() {
        return Err("unreachable intermediate".into());
    }
    for step in suffix.into_iter().rev() {
        result.push_str(" -> ");
        result.push_str(step);
    }
    if result.contains('@') || result.contains(" -> (") {
        return Err("use a decision table for branching or a single receiver for a step".into());
    }
    Ok(result)
}

// A zero-based digit at a given weight in a mixed-radix representation.
// Reducing modulo the period first avoids multiplying the input.
pub fn digit(input: &str, output: &str, spec: &str) -> Result<String, String> {
    let (weight, radix) = spec
        .split_once(" mod ")
        .ok_or("expected weight mod radix")?;
    let positive = |s: &str| s.parse::<i64>().ok().filter(|n| *n > 0);
    let weight = positive(weight).ok_or("invalid weight")?;
    let radix = positive(radix).filter(|n| *n > 1).ok_or("invalid radix")?;
    let period = weight.checked_mul(radix).ok_or("period overflow")?;
    if !identifier(input) || !identifier(output) {
        return Err("expected a unary digit projection".into());
    }
    let mut expr = format!("{input} -> Remainder({period})");
    if weight > 1 {
        expr.push_str(&format!(" -> Quotient({weight})"));
    }
    // For Int => D, a final Int -> D would call this very constructor.
    // The arithmetic already returns the underlying integer.
    if input != "Int" {
        expr.push_str(&format!(" -> {output}"));
    }
    Ok(expr)
}

pub fn alphabet(input: &str, spec: &str) -> Result<String, String> {
    let chars = spec
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .ok_or("expected a quoted alphabet")?;
    if input != "Int" || chars.is_empty() || !chars.bytes().all(|c| c.is_ascii_alphanumeric()) {
        return Err("expected an ASCII digit alphabet".into());
    }
    for (i, ch) in chars.char_indices() {
        if chars[..i].contains(ch) {
            return Err("duplicate digit".into());
        }
    }
    Ok(format!(
        "{spec} -> Substring(Int -> Sum(1) -> From * Int -> Sum(1) -> To)"
    ))
}
