//! Local repair after one edit. Input children obey the requested gap,
//! and their heights differ by at most gap + 1. Heights are relative to
//! the shorter child: max, successor and differences commute with a shift.
use std::collections::BTreeMap;

const INPUT: &str = "<K, V>(Key<K> * Left<K, V> * Right<K, V> * Value<V>)";
const OPEN: &str =
    "<K, V>(Insert<K, V> * Key<K> * Left<K, V> * Map<K, V> * Right<K, V> * Value<V>)";

// Every parenthesization of an alternating word of subtrees and entries.
// Splitting at i consumes entry i exactly once, between its two intervals.
#[derive(Clone, Debug, PartialEq)]
enum Tree {
    Leaf(usize),
    Join(Box<Tree>, usize, Box<Tree>),
}

fn shapes(lo: usize, hi: usize) -> Vec<Tree> {
    if lo == hi {
        return vec![Tree::Leaf(lo)];
    }
    let mut trees = Vec::new();
    for i in lo..hi {
        for left in shapes(lo, i) {
            for right in shapes(i + 1, hi) {
                trees.push(Tree::Join(Box::new(left.clone()), i, Box::new(right)));
            }
        }
    }
    trees
}

impl Tree {
    fn height(&self, heights: &[i32], gap: i32) -> Option<i32> {
        match self {
            Self::Leaf(i) => Some(heights[*i]),
            Self::Join(l, _, r) => {
                let a = l.height(heights, gap)?;
                let b = r.height(heights, gap)?;
                ((a - b).abs() <= gap).then_some(a.max(b) + 1)
            }
        }
    }

    fn emit(&self, leaves: &[&str], entries: &[&str]) -> String {
        match self {
            Self::Leaf(i) => leaves[*i].to_string(),
            Self::Join(l, i, r) => {
                let child = |tree: &Tree, side: &str| {
                    let expr = tree.emit(leaves, entries);
                    match tree {
                        Self::Leaf(_) => expr,
                        Self::Join(..) => format!("{expr} -> {side}"),
                    }
                };
                let left = child(l, "Left");
                let right = child(r, "Right");
                let p = entries[*i];
                format!("{p}Key -> Rooted({left} * {right} * {p}Value)")
            }
        }
    }
}

// A repaired subtree can keep its height or shrink by one. This bound
// is needed by the caller one level up, even if all joins are balanced.
fn works(tree: &Tree, heights: &[i32], gap: i32) -> bool {
    matches!(tree.height(heights, gap), Some(h) if h == gap + 1 || h == gap + 2)
}

struct Plan {
    threshold: i32,
    shallow: Tree,
    deep: Tree,
}

// The taller child's height is gap + 1. Enumerate ALL possible pairs
// of child heights, including ties after deletion.
fn children(height: i32, gap: i32) -> impl Iterator<Item = (i32, i32)> {
    let top = height - 1;
    (top - gap..=top).flat_map(move |h| [(h, top), (top, h)])
}

fn search(gap: i32) -> Result<Plan, String> {
    // Work with the tall child on the right. Mirror the word for the
    // other side. Try opening only that child before opening its inner
    // subtree too. No key comparisons or rotations in the search space.
    let mut easy = Vec::new();
    let mut hard = Vec::new();
    let candidates = shapes(0, 2);
    for (inner, outer) in children(gap + 1, gap) {
        let heights = [0, inner, outer];
        if candidates.iter().any(|t| works(t, &heights, gap)) {
            easy.push(heights);
        } else {
            if inner <= 0 {
                return Err("cannot open a possibly empty subtree".into());
            }
            for (a, b) in children(inner, gap) {
                hard.push(([0, a, b, outer], inner - outer));
            }
        }
    }
    let threshold = (0..=gap)
        .find(|&k| easy.iter().all(|[_, a, b]| a - b <= k) && hard.iter().all(|(_, d)| *d > k))
        .ok_or("no separating height comparison")?;
    let shallow = candidates
        .into_iter()
        .find(|t| easy.iter().all(|h| works(t, h, gap)))
        .ok_or("no common shallow repair")?;
    let deep = shapes(0, 3)
        .into_iter()
        .find(|t| hard.iter().all(|(h, _)| works(t, h, gap)))
        .ok_or("no common deep repair")?;
    Ok(Plan {
        threshold,
        shallow,
        deep,
    })
}

impl Tree {
    fn mirror(&self, last: usize) -> Self {
        match self {
            Self::Leaf(i) => Self::Leaf(last - i),
            Self::Join(l, i, r) => Self::Join(
                Box::new(r.mirror(last)),
                last - 1 - i,
                Box::new(l.mirror(last)),
            ),
        }
    }
}

fn helper(plan: &Plan, name: &str, result: &str, tall_right: bool) -> String {
    let (outer, inner, shallow, args) = if tall_right {
        (
            "Right",
            "Left",
            plan.shallow.emit(
                &["Left", "Node.Left -> Right", "Node.Right"],
                &["", "Node."],
            ),
            "Key * Left * Node.Key -> Insert(Node.Value) * Node.Right * Value",
        )
    } else {
        (
            "Left",
            "Right",
            plan.shallow.mirror(2).emit(
                &["Node.Left", "Node.Right -> Left", "Right"],
                &["Node.", ""],
            ),
            "Key -> Insert(Value) * Node.Key * Node.Left * Node.Value * Right",
        )
    };
    let k = plan.threshold;
    format!(
        "{INPUT} => {name}<K, V> {{
            {outer} -> (
                * Empty {{ Key -> Rooted(Left * Right * Value) }}
                * Node {{
                    Node.{inner} -> Height -> Gt(Node.{outer} -> Height -> Sum({k})) -> (
                        * False {{ {shallow} }}
                        * True {{ Node.{inner}.Map -> {result}({args}) }}
                    )
                }}
            )
        }}\n\n"
    )
}

pub(super) fn derive(
    input: &str,
    output: &str,
    laws: &[(&str, &str)],
    types: &BTreeMap<&str, &str>,
) -> Result<String, String> {
    let result = output.strip_suffix("<K, V>").ok_or("expected map result")?;
    let spec: BTreeMap<_, _> = laws.iter().copied().collect();
    if input != INPUT
        || laws.len() != 3
        || spec.get("Inorder") != Some(&"Left ++ [Key * Value] ++ Right")
    {
        return Err("expected map input, inorder preservation, gap and helpers".into());
    }
    let gap = match spec.get("MaxGap") {
        Some(&"1") => 1,
        Some(&"2") => 2,
        _ => return Err("expected MaxGap of 1 or 2".into()),
    };
    let (left, right) = spec
        .get("Helpers")
        .and_then(|s| s.split_once(" * "))
        .ok_or("expected two helper names")?;
    if left == right || left == result || right == result {
        return Err("duplicate map result".into());
    }
    for name in [left, right, result] {
        let alias = format!("{name}<K, V>");
        if !super::identifier(name) || types.get(alias.as_str()) != Some(&"Map<K, V>") {
            return Err(format!("expected map alias {name}"));
        }
    }
    let plan = search(gap)?;
    // Both directions pass the same inorder word to the deeper match.
    // Insert carries the second key/value pair without shadowing Node.
    // Project the middle child to Map explicitly. Otherwise two arguments
    // have the same Left (or Right) type when the backend assigns slots.
    let deep = plan.deep.emit(
        &["Left", "Node.Left -> Right", "Node.Right -> Left", "Right"],
        &["", "Node.", "Insert."],
    );
    let mut code = format!(
        "{INPUT} => {output} {{
            Left -> Height -> Gt(Right -> Height -> Sum({gap})) -> (
                * False {{
                    Right -> Height -> Gt(Left -> Height -> Sum({gap})) -> (
                        * False {{ Key -> Rooted(Left * Right * Value) }}
                        * True {{ Key -> {left}(Left * Right * Value) }}
                    )
                }}
                * True {{ Key -> {right}(Left * Right * Value) }}
            )
        }}\n\n{OPEN} => {output} {{
            Map -> (
                * Empty {{ Key -> Rooted(Left * Insert.Key -> Rooted(Empty() -> Left * Right * Insert.Value) -> Right * Value) }}
                * Node {{ {deep} }}
            )
        }}\n\n"
    );
    code.push_str(&helper(&plan, left, result, true));
    code.push_str(&helper(&plan, right, result, false));
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_every_height_class_in_both_directions() {
        for gap in [1, 2] {
            let plan = search(gap).unwrap();
            for inner in 0..=gap {
                for outer in 0..=gap {
                    if inner.max(outer) != gap {
                        continue;
                    }
                    if inner - outer > plan.threshold {
                        assert!(inner > 0);
                        for a in -1..inner {
                            for b in -1..inner {
                                if a.max(b) == inner - 1 {
                                    assert!(works(&plan.deep, &[0, a, b, outer], gap));
                                    assert!(works(&plan.deep, &[outer, a, b, 0], gap));
                                }
                            }
                        }
                    } else {
                        assert!(works(&plan.shallow, &[0, inner, outer], gap));
                        assert!(works(&plan.shallow.mirror(2), &[outer, inner, 0], gap));
                    }
                }
            }
        }
    }
}
