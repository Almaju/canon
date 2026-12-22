//! Split a nonempty word into a singleton and a remainder. Each
//! nonempty child exposes one endpoint and an opaque (possibly
//! empty) remainder. Search both fields and all ways of rebuilding once.
use super::decompose::{solve, Plan, Problem};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub(super) enum Side {
    Left,
    Right,
}
use Side::*;

impl Side {
    fn name(self) -> &'static str {
        match self {
            Left => "Left",
            Right => "Right",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Row {
    left: bool,
    right: bool,
}

pub(super) struct End {
    first: bool,
    entry: bool,
}

impl End {
    fn image(&self, word: &str) -> String {
        // Tokens are distinct ASCII symbols, one per exposed entry or
        // block. Nonempty children are [head] ++ rest or rest ++ [last].
        let cut = if self.first { 1 } else { word.len() - 1 };
        let (a, b) = word.split_at(cut);
        if self.first == self.entry {
            a.into()
        } else {
            b.into()
        }
    }

    fn candidates(&self, row: Row) -> Vec<&'static str> {
        let l = if row.left { "ab" } else { "" };
        let r = if row.right { "cd" } else { "" };
        let want = self.image(&format!("{l}x{r}"));
        let mut options = Vec::new();
        let mut try_expr = |expr, word: &str| {
            if want == word {
                options.push(expr);
            }
        };
        if self.entry {
            try_expr("Node.Key -> @(Node.Value)", "x");
            // The match binds the selected nonempty child as Node.
            // Record the required binding until we know which field
            // the decision plan actually inspected.
            if row.left {
                try_expr("Left", &self.image(l));
            }
            if row.right {
                try_expr("Right", &self.image(r));
            }
        } else {
            try_expr("Node.Left", l);
            try_expr("Node.Right", r);
            if row.left {
                try_expr(
                    "Node.Key -> Balanced(Node.Left -> @ -> Left * Node.Right * Node.Value)",
                    &format!("{}x{r}", self.image(l)),
                );
            }
            if row.right {
                try_expr(
                    "Node.Key -> Balanced(Node.Left * Node.Right -> @ -> Right * Node.Value)",
                    &format!("{l}x{}", self.image(r)),
                );
            }
        }
        options
    }
}

impl Problem for End {
    type Row = Row;
    type Probe = Side;
    type Action = &'static str;

    fn finish(&self, rows: &[Row]) -> Option<&'static str> {
        let choices = rows.iter().map(|&r| self.candidates(r)).collect::<Vec<_>>();
        choices[0]
            .iter()
            .copied()
            .find(|expr| choices.iter().all(|c| c.contains(expr)))
    }

    fn probes(&self, _: &[Row]) -> Vec<Side> {
        vec![Left, Right]
    }

    fn refine(&self, rows: &[Row], side: &Side) -> Option<Vec<Vec<Row>>> {
        let (full, empty) = rows.iter().copied().partition(|r| match side {
            Left => r.left,
            Right => r.right,
        });
        Some(vec![empty, full])
    }
}

pub fn parse(
    input: &str,
    output: &str,
    laws: &[(&str, &str)],
    types: &BTreeMap<&str, &str>,
) -> Result<End, String> {
    output
        .strip_suffix("<K, V>")
        .filter(|s| super::identifier(s))
        .ok_or("expected generic result")?;
    let entry = match (input, types.get(output).copied()) {
        ("<K, V>(Node<K, V>)", Some("Key<K> * Value<V>")) => true,
        ("<K, V>(Map<K, V>)", Some("Map<K, V>")) => false,
        _ => return Err("expected an entry on nonempty inputs or a map on all inputs".into()),
    };
    let spec: BTreeMap<_, _> = laws.iter().copied().collect();
    let complete = if entry {
        laws.len() == 1
    } else {
        laws.len() == 2 && spec.get("F([])") == Some(&"[]")
    };
    if !complete {
        return Err("incomplete or overlapping endpoint equations".into());
    }
    let image = if entry { "A" } else { "B" };
    let first = if spec.get("F([A] ++ B)") == Some(&image) {
        true
    } else if spec.get("F(B ++ [A])") == Some(&image) {
        false
    } else {
        return Err("expected one endpoint and its remainder".into());
    };
    Ok(End { first, entry })
}

pub fn derive(output: &str, end: &End) -> Result<String, String> {
    let name = output.split('<').next().unwrap();
    let rows = [false, true]
        .into_iter()
        .flat_map(|left| [false, true].map(|right| Row { left, right }))
        .collect();
    let plan = solve(end, rows, 1)?;
    let Plan::Inspect(side, arms) = plan else {
        return Err("missing child test".into());
    };
    let [Plan::Done(empty), Plan::Done(full)] = arms.as_slice() else {
        return Err("incomplete endpoint plan".into());
    };
    let field = side.name();
    let body = if end.entry {
        if *full != field {
            return Err("unbound endpoint".into());
        }
        format!("Node.{field} -> (\n* Empty {{ {empty} }}\n* Node {{ Node -> @ }}\n)")
    } else {
        // Do not shadow the parent Node in the recursive arm.
        format!("Map -> (\n* Empty {{ Empty() }}\n* Node {{ Node.{field} -> Height -> Eq(0) -> (\n* False {{ {full} }}\n* True {{ {empty} }}\n) }}\n)")
    };
    Ok(body.replace('@', name))
}

// Find two projections that, followed by a single join, give exactly
// Left ++ Right. The untouched child is the answer on an empty split.
// Both projections must take the same endpoint of the same subtree.
pub fn merge(
    input: &str,
    output: &str,
    types: &BTreeMap<&str, &str>,
    ends: &BTreeMap<&str, End>,
) -> Result<String, String> {
    if input != "<K, V>(Left<K, V> * Right<K, V>)" || types.get(output) != Some(&"Map<K, V>") {
        return Err("expected two map children and a map result".into());
    }
    let name = output
        .strip_suffix("<K, V>")
        .filter(|s| super::identifier(s))
        .ok_or("expected generic map")?;
    let mut plans = Vec::new();
    for (&entry, pick) in ends.iter().filter(|(_, e)| e.entry) {
        for (&rest, drop) in ends.iter().filter(|(_, e)| !e.entry) {
            for side in [Left, Right] {
                let (part, other) = match side {
                    Left => ("ab", "Right"),
                    Right => ("cd", "Left"),
                };
                let pivot = pick.image(part);
                let tail = drop.image(part);
                let word = match side {
                    Left => format!("{tail}{pivot}cd"),
                    Right => format!("ab{pivot}{tail}"),
                };
                if word != "abcd" {
                    continue;
                }
                let field = side.name();
                let pair = entry.split('<').next().unwrap();
                let remove = rest.split('<').next().unwrap();
                plans.push(format!(
                    "{input} => {output} {{
                        {field} -> (
                            * Empty {{ {other} }}
                            * Node {{ Node -> {pair} -> {name}(Left * Right) }}
                        )
                    }}\n\n<K, V>({entry} * Left<K, V> * Right<K, V>) => {output} {{
                        {other} -> Balanced({pair}.Key * {pair}.Value * {field} -> {remove} -> {field}) -> {name}
                    }}\n\n"
                ));
            }
        }
    }
    if plans.len() != 1 {
        return Err("expected a unique complementary endpoint pair".into());
    }
    Ok(plans.pop().unwrap())
}
