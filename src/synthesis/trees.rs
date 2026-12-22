//! Join ordered subtrees around an entry. A bounded search handles local
//! repair after one edit. For arbitrary gaps, search for a smaller call
//! followed by a join that falls back inside that local domain.
use super::decompose::{solve, Plan, Problem};
use std::collections::BTreeMap;

const INPUT: &str = "<K, V>(Key<K> * Left<K, V> * Right<K, V> * Value<V>)";
const OPEN: &str =
    "<K, V>(Insert<K, V> * Key<K> * Left<K, V> * Right<K, V> * Rooted<K, V> * Value<V>)";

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

// A projected child can keep its tag only on the same side.
fn tagged(expr: &str, side: &str) -> String {
    if expr == side || expr.strip_prefix("Node.") == Some(side) {
        expr.into()
    } else {
        format!("{expr} -> {side}")
    }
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

    fn emit(&self, leaves: &[&str], entries: &[&str], join: &str) -> String {
        match self {
            Self::Leaf(i) => leaves[*i].to_string(),
            Self::Join(l, i, r) => {
                let child = |t: &Tree, side: &str| {
                    let expr = t.emit(leaves, entries, join);
                    tagged(&expr, side)
                };
                let left = child(l, "Left");
                let right = child(r, "Right");
                let p = entries[*i];
                format!("{p}Key -> {join}({left} * {right} * {p}Value)")
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Row {
    heights: Vec<i32>,
    before: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Probe {
    Open(usize),
    Greater(usize, usize, i32),
}
use Probe::{Greater, Open};

struct Repair {
    gap: i32,
    width: usize,
}

impl Repair {
    fn inputs(&self) -> Vec<Row> {
        (0..=self.gap + 1)
            .flat_map(|h| {
                [vec![0, h], vec![h, 0]].map(|heights| Row {
                    heights,
                    before: h + 1,
                })
            })
            .collect()
    }
}

impl Problem for Repair {
    type Row = Row;
    type Probe = Probe;
    type Action = Tree;

    fn finish(&self, rows: &[Row]) -> Option<Tree> {
        shapes(0, rows[0].heights.len() - 1)
            .into_iter()
            .find(|tree| {
                rows.iter().all(|row| {
                    tree.height(&row.heights, self.gap)
                        .is_some_and(|h| (0..=1).contains(&(row.before - h)))
                })
            })
    }

    fn probes(&self, rows: &[Row]) -> Vec<Probe> {
        let n = rows[0].heights.len();
        let mut probes = Vec::new();
        // Try all ordered pairs. Prefer adjacent fields on ties.
        for k in (0..=self.gap).rev() {
            for distance in 1..n {
                for a in 0..n - distance {
                    probes.extend([Greater(a, a + distance, k), Greater(a + distance, a, k)]);
                }
            }
        }
        if n < self.width {
            probes.extend((0..n).map(Open));
        }
        probes
    }

    fn refine(&self, rows: &[Row], probe: &Probe) -> Option<Vec<Vec<Row>>> {
        match *probe {
            Greater(a, b, k) => {
                let (yes, no): (Vec<_>, Vec<_>) = rows
                    .iter()
                    .cloned()
                    .partition(|r| r.heights[a] > r.heights[b] + k);
                (!yes.is_empty() && !no.is_empty()).then_some(vec![no, yes])
            }
            Open(i) => {
                let mut next = Vec::new();
                for row in rows {
                    let top = row.heights[i] - 1;
                    if top < 0 {
                        return None;
                    }
                    for h in top - self.gap..=top {
                        for pair in [[h, top], [top, h]] {
                            let mut sub = row.clone();
                            sub.heights.splice(i..=i, pair);
                            next.push(sub);
                        }
                    }
                }
                Some(vec![next])
            }
        }
    }
}

// For a gap > g+1, normalize the taller height to zero. The shorter
// input (None) can be arbitrarily low, but it is strictly below BOTH
// children of the taller input. Their exact offsets lie in [-g-1,-1].
//
// Try every ordered grouping after one opening. A successful inner join
// must decrease the maximum input height. Its contract by induction is
// [max, max+1]. The outer call must be local for BOTH possible results.
// In particular, termination does not rely on the outer call decreasing.
fn extends_local(tree: &Tree, heights: &[Option<i32>], gap: i32) -> bool {
    let Tree::Join(l, _, r) = tree else {
        return false;
    };
    let (pair, other) = match (&**l, &**r) {
        (pair, Tree::Leaf(i)) | (Tree::Leaf(i), pair) => (pair, heights[*i]),
        _ => return false,
    };
    let (Tree::Join(a, _, b), Some(outer)) = (pair, other) else {
        return false;
    };
    let (Tree::Leaf(i), Tree::Leaf(j)) = (&**a, &**b) else {
        return false;
    };
    let inner = match (heights[*i], heights[*j]) {
        (Some(h), None) | (None, Some(h)) if h < 0 && h >= -gap - 1 => h,
        _ => return false,
    };
    [inner, inner + 1].into_iter().all(|h| {
        let difference = (h - outer).abs();
        let before = 1 + h.max(outer);
        // Within the gap the local plan is a single join. Just outside,
        // it may also reduce the height by one.
        difference <= gap + 1 && before <= 1 && before - i32::from(difference > gap) >= 0
    })
}

fn extension(gap: i32, field: usize) -> Result<Tree, String> {
    let mut cases = Vec::new();
    for a in -gap - 1..=-1 {
        for b in -gap - 1..=-1 {
            if a.max(b) == -1 {
                let mut heights = vec![None];
                heights.splice(field..field, [Some(a), Some(b)]);
                cases.push(heights);
            }
        }
    }
    shapes(0, 2)
        .into_iter()
        .find(|t| cases.iter().all(|row| extends_local(t, row, gap)))
        .ok_or_else(|| "no decreasing join covers all child heights".into())
}

type Strategy = Plan<Probe, Tree>;

// The existing Canon ABI has two single-child entry points and one
// continuation carrying two entries. Share a continuation only if the
// independently synthesized bodies agree.
struct Emitter<'a> {
    gap: i32,
    names: [&'a str; 2],
    result: &'a str,
    bodies: BTreeMap<String, String>,
}

impl Emitter<'_> {
    fn bind(&mut self, head: String, expr: String) -> Result<(), String> {
        if let Some(old) = self.bodies.insert(head, expr.clone()) {
            if old != expr {
                return Err("conflicting map continuations".into());
            }
        }
        Ok(())
    }

    fn emit(
        &mut self,
        plan: &Strategy,
        leaves: &[&str],
        entries: &[&str],
    ) -> Result<String, String> {
        match plan {
            Plan::Done(tree) => Ok(tree.emit(leaves, entries, "Rooted")),
            Plan::Inspect(Greater(a, b, k), arms) => {
                let test = format!(
                    "{} -> Height -> Gt({} -> Height -> Sum({k}))",
                    leaves[*a], leaves[*b]
                );
                let no = self.emit(&arms[0], leaves, entries)?;
                let yes = self.emit(&arms[1], leaves, entries)?;
                Ok(format!(
                    "{test} -> (\n* False {{ {no} }}\n* True {{ {yes} }}\n)"
                ))
            }
            Plan::Inspect(Open(i), arms) if leaves.len() == 2 => {
                let name = self.names[*i];
                let mut parts = leaves.to_vec();
                parts.splice(*i..=*i, ["Node.Left", "Node.Right"]);
                let mut keys = entries.to_vec();
                keys.insert(*i, "Node.");
                let local = self.emit(&arms[0], &parts, &keys)?;
                let recursive = extension(self.gap, *i)?.emit(&parts, &keys, self.result);
                let subject = leaves[*i];
                let other = leaves[1 - *i];
                let limit = self.gap + 1;
                let next = format!(
                    "{subject} -> Height -> Gt({other} -> Height -> Sum({limit})) -> (
                        * False {{ {local} }}
                        * True {{ {recursive} }}
                    )"
                );
                let body = format!(
                    "{subject} -> (\n* Empty {{ Key -> Rooted(Left * Right * Value) }}\n* Node {{ {next} }}\n)"
                );
                self.bind(format!("{INPUT} => {name}<K, V>"), body)?;
                Ok(format!("Key -> {name}(Left * Right * Value)"))
            }
            Plan::Inspect(Open(i), arms) if leaves.len() == 3 => {
                let mut parts = vec!["Left", "Right"];
                parts.splice(*i..*i, ["Node.Left", "Node.Right"]);
                let mut keys = vec!["", "Insert."];
                keys.insert(*i, "Node.");
                let next = self.emit(&arms[0], &parts, &keys)?;
                let result = self.result;
                let body = format!(
                    "Rooted -> (
                        * Empty {{ Key -> Rooted(Left * Insert.Key -> Rooted(Empty() -> Left * Right * Insert.Value) -> Right * Value) }}
                        * Node {{ {next} }}
                    )"
                );
                self.bind(format!("{OPEN} => {result}<K, V>"), body)?;
                let (a, b) = (entries[0], entries[1]);
                let mut args = leaves.to_vec();
                let mid = args.remove(*i);
                let left = tagged(args[0], "Left");
                let right = tagged(args[1], "Right");
                // Keep slots distinct even when two inputs are Left or Right.
                Ok(format!("{mid} -> Rooted -> {result}({a}Key * {a}Value * {b}Key -> Insert({b}Value) * {left} * {right})"))
            }
            _ => Err("map continuation exceeds the available slots".into()),
        }
    }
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

    let repair = Repair { gap, width: 4 };
    let strategy = solve(&repair, repair.inputs(), 5)?;
    let mut emitter = Emitter {
        gap,
        names: [right, left],
        result,
        bodies: BTreeMap::new(),
    };
    let body = emitter.emit(&strategy, &["Left", "Right"], &[""])?;
    emitter.bind(format!("{INPUT} => {output}"), body)?;
    Ok(emitter
        .bodies
        .into_iter()
        .map(|(head, body)| format!("{head} {{\n{body}\n}}\n\n"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Replay the chosen observations independently. Enumerate pairs by
    // the definition of height and balance, without calling refine.
    fn check(plan: &Strategy, gap: i32, heights: &[i32], before: i32) {
        match plan {
            Plan::Done(tree) => {
                assert!(shapes(0, heights.len() - 1).contains(tree));
                let h = tree.height(heights, gap).unwrap();
                assert!(h == before || h + 1 == before);
            }
            Plan::Inspect(Greater(i, j, k), arms) => {
                check(
                    &arms[usize::from(heights[*i] > heights[*j] + k)],
                    gap,
                    heights,
                    before,
                );
            }
            Plan::Inspect(Open(i), arms) => {
                let h = heights[*i];
                assert!(h > 0);
                for a in h - 1 - gap..h {
                    for b in h - 1 - gap..h {
                        if 1 + a.max(b) == h {
                            let mut sub = heights.to_vec();
                            sub.splice(*i..=*i, [a, b]);
                            check(&arms[0], gap, &sub, before);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn recursive_join_rejects_rebuilding_the_original_tall_input() {
        for gap in [1, 2] {
            for side in 0..2 {
                let chosen = extension(gap, side).unwrap();
                let mut equal_children = vec![None];
                equal_children.splice(side..side, [Some(-1), Some(-1)]);
                for tree in shapes(0, 2) {
                    assert_eq!(tree == chosen, extends_local(&tree, &equal_children, gap));
                }
            }
        }
    }

    // This is outside the single-edit domain of the prelude. Moving
    // the budget alone should discover a third opening, with no new
    // probe, comparison or reconstruction rule. Test the search only:
    // the shipped Canon ABI carries at most four subtrees.
    #[test]
    fn an_extra_level_of_imbalance_discovers_a_deeper_plan() {
        for heights in [vec![3, 0], vec![0, 3]] {
            let rows = vec![Row {
                heights: heights.clone(),
                before: 4,
            }];
            let small = Repair { gap: 1, width: 4 };
            assert!(solve(&small, rows.clone(), 5).is_err());
            let larger = Repair { gap: 1, width: 5 };
            let plan = solve(&larger, rows, 5).unwrap();
            check(&plan, 1, &heights, 4);
        }
    }

    #[test]
    fn check_every_height_class_in_both_directions() {
        for gap in [1, 2] {
            let repair = Repair { gap, width: 4 };
            let plan = solve(&repair, repair.inputs(), 5).unwrap();
            for h in 0..=gap + 1 {
                check(&plan, gap, &[0, h], h + 1);
                check(&plan, gap, &[h, 0], h + 1);
            }
            let narrow = Repair { gap, width: 3 };
            assert!(solve(&narrow, narrow.inputs(), 5).is_err());
        }
    }
}
