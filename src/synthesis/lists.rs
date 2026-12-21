//! A small deductive synthesizer for lists. Search works on contiguous
//! slices and residual calls on their suffixes. The emitter only receives
//! a plan checked against the two observations.
use super::search::{
    identities,
    Expr::{self, *},
    Op::*,
};
use std::cmp::Ordering::{self, Equal, Greater, Less};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    Left,
    Right,
}
use Side::{Left, Right};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Bound {
    Start,
    One,
    Half,
    End,
}
use Bound::{End, Half, One, Start};

#[derive(Clone, Copy, Debug)]
struct Slice {
    start: Bound,
    end: Bound,
    recurse: bool,
}

#[derive(Debug)]
struct Plan {
    left: Slice,
    right: Slice,
    next: [Side; 3],
}

// A key is a rank in the total preorder. Distinct items may share a rank.
fn relation(descending: bool, x: u8, y: u8) -> Ordering {
    if descending {
        y.cmp(&x)
    } else {
        x.cmp(&y)
    }
}

impl Slice {
    fn ordered(self) -> bool {
        self.recurse || (self.start == Start && self.end == One)
    }
}

impl Plan {
    // Independent of tests on example lists. For n >= 2 both interior
    // bounds are strictly between 0 and n. A full, adjacent cover gives
    // Ties(input,k) = Ties(left,k) ++ Ties(right,k) for every k.
    fn check(&self, descending: bool) -> Result<(), String> {
        let (a, b) = (self.left, self.right);
        if a.start != Start || b.end != End || a.end != b.start || !matches!(a.end, One | Half) {
            return Err("slices must preserve every pivot's subsequence and decrease".into());
        }
        if !a.ordered() || !b.ordered() {
            return Err("a residual argument can contain an inversion".into());
        }
        // Induct on remaining length. Empty sides return the other.
        // Each step consumes exactly one head. Check it against an
        // arbitrary element z anywhere in the opposite suffix. All
        // possible comparison patterns on x, y, z have ranks in 0..3.
        let cmp = |x, y| relation(descending, x, y);
        for x in 0..3 {
            for y in 0..3 {
                let side = self.next[slot(x.cmp(&y))];
                let (first, other) = if side == Left { (x, y) } else { (y, x) };
                for z in 0..3 {
                    if cmp(other, z) == Greater {
                        continue;
                    }
                    match cmp(first, z) {
                        Greater => return Err(format!("inversion: {first} before {z}")),
                        Equal if side == Right => {
                            return Err(format!("unstable: right {first} crosses left {z}"))
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }
}

fn slot(order: Ordering) -> usize {
    match order {
        Less => 0,
        Equal => 1,
        Greater => 2,
    }
}

// On short inputs, find an example output from the observations alone.
// The low bit tags distinct elements with the same key.
fn example(input: &[u8], descending: bool) -> Vec<u8> {
    fn witness(xs: &[u8], ys: &mut [u8], i: usize, descending: bool) -> bool {
        if i == ys.len() {
            let ascending = ys
                .windows(2)
                .all(|w| relation(descending, w[0] / 2, w[1] / 2) != Greater);
            return ascending
                && xs.iter().all(|p| {
                    let same = |a: &&u8| **a / 2 == *p / 2;
                    xs.iter().filter(same).eq(ys.iter().filter(same))
                });
        }
        for j in i..ys.len() {
            ys.swap(i, j);
            if witness(xs, ys, i + 1, descending) {
                return true;
            }
            ys.swap(i, j);
        }
        false
    }
    let mut ys = input.to_vec();
    assert!(witness(input, &mut ys, 0, descending));
    ys
}

// Specialize an occurrence of F(a ++ b) to two independent cursors.
// Only slices with a known size bound can be certified here.
fn slice(term: &Expr) -> Option<Slice> {
    let (part, recurse) = match term {
        Apply(Call, x) => (x.as_ref(), true),
        x => (x, false),
    };
    let Apply(op, x) = part else { return None };
    if **x != Input {
        return None;
    }
    let (start, end) = match op {
        Head => (Start, One),
        Tail => (One, End),
        Take => (Start, Half),
        Skip => (Half, End),
        _ => return None,
    };
    Some(Slice {
        start,
        end,
        recurse,
    })
}

fn candidates(descending: bool) -> Vec<Plan> {
    let mut plans = Vec::new();
    for candidate in identities(|xs| example(xs, descending)) {
        let Apply(Call, body) = candidate else {
            continue;
        };
        let Join(a, b) = *body else { continue };
        let (Some(left), Some(right)) = (slice(&a), slice(&b)) else {
            continue;
        };
        for bits in 0..8 {
            let next = std::array::from_fn(|i| if bits & (1 << i) == 0 { Left } else { Right });
            let plan = Plan { left, right, next };
            if plan.check(descending).is_ok() {
                plans.push(plan);
            }
        }
    }
    plans
}

fn search(descending: bool) -> Result<Plan, String> {
    // Among certified programs prefer a balanced cut (logarithmic
    // recursion depth), then fewer calls.
    candidates(descending)
        .into_iter()
        .min_by_key(|p| {
            (
                p.left.end != Half,
                p.left.recurse as u8 + p.right.recurse as u8,
            )
        })
        .ok_or_else(|| "no decreasing plan satisfies both equations".into())
}

pub fn derive(source: &str) -> Result<String, String> {
    let mut lines = source.trim().lines().map(str::trim);
    let name = lines
        .next()
        .and_then(|s| s.strip_prefix("<T: Ord>(List<T>) => "))
        .and_then(|s| s.strip_suffix("<T> {"))
        .filter(|s| super::identifier(s))
        .ok_or("expected a list constructor over T: Ord")?;
    let mut direction = None;
    let mut ties = false;
    let mut closed = false;
    for line in lines {
        if closed {
            return Err("trailing input after list equations".into());
        }
        if line == "}" {
            closed = true;
        } else if line == format!("(Pivot<T>) => ({name} -> Ties(Pivot) = List -> Ties(Pivot))") {
            if ties {
                return Err("duplicate Ties equation".into());
            }
            ties = true;
        } else if let Some(obs) = line
            .strip_prefix(name)
            .and_then(|s| s.strip_prefix(" -> "))
            .and_then(|s| s.strip_suffix(" = True()"))
        {
            if direction.is_some() {
                return Err("multiple directions".into());
            }
            direction = Some(match obs {
                "Ascending" => false,
                "Descending" => true,
                _ => return Err(format!("unknown observation {obs}")),
            });
        } else {
            return Err(format!("unsupported equation {line}"));
        }
    }
    if !closed {
        return Err("missing closing brace".into());
    }
    if !ties {
        return Err("missing Ties: [] and [a] both satisfy the order for [a]".into());
    }
    let descending =
        direction.ok_or("missing direction: [a,b] and [b,a] both preserve distinct keys")?;
    let plan = search(descending)?;
    Ok(emit(name, &plan))
}

fn emit(name: &str, plan: &Plan) -> String {
    let step = |side| {
        let (a, b, value) = match side {
            Left => ("", "\n                                -> Sum(1)\n                                -> @scopeFrontAt", "@scopePlaced"),
            Right => ("\n                                -> Sum(1)\n                                -> @scopeBackAt", "", "T"),
        };
        format!(
            "@scopeMerging.@scopeBack
                        -> @scopeMerging(
                            @scopeMerging.@scopeBackAt{a}
                            * @scopeMerging.@scopeFront
                            * @scopeMerging.@scopeFrontAt{b}
                            * @scopeMerging.@scopeOrdered
                                -> Append({value})
                                -> @scopeOrdered
                        )
                        -> @operation"
        )
    };
    let cut = if plan.left.end == Half {
        "List -> Length -> Quotient(2)"
    } else {
        "1"
    };
    let call = |slice: Slice| if slice.recurse { "-> @operation" } else { "" };
    // The prelude exposes its helper types to existing users. Fresh
    // operations must be able to coexist with them in the same program.
    let scope = if name == "Sort" { "" } else { name };
    include_str!("cursors.can.in")
        .replace("@cut", cut)
        .replace("@left", call(plan.left))
        .replace("@right", call(plan.right))
        .replace("@less", &step(plan.next[slot(Less)]))
        .replace("@greater", &step(plan.next[slot(Greater)]))
        .replace("@equal", &step(plan.next[slot(Equal)]))
        .replace("@scope", scope)
        .replace("@operation", name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_laws_admit_insertion_and_balanced_recursion() {
        let plans = candidates(false);
        assert!(plans.iter().any(|p| p.left.end == One && !p.left.recurse));
        assert!(plans.iter().any(|p| p.left.end == Half && p.left.recurse));
        assert_eq!(search(false).unwrap().left.end, Half);
    }

    #[test]
    fn the_checker_rejects_bad_steps_independently_of_the_search() {
        let mut plan = search(false).unwrap();
        plan.next[slot(Equal)] = Right;
        assert!(plan.check(false).unwrap_err().contains("unstable"));
        plan.next[slot(Equal)] = Left;
        plan.next[slot(Less)] = Right;
        assert!(plan.check(false).unwrap_err().contains("inversion"));
        plan.right.start = Start;
        assert!(plan.check(false).unwrap_err().contains("slices"));
    }

    #[test]
    fn independent_observation_recovers_the_reverse_identity() {
        let terms = identities(|xs| xs.iter().rev().copied().collect());
        let part = |op| Box::new(Apply(Call, Box::new(Apply(op, Box::new(Input)))));
        assert!(terms.contains(&Join(part(Skip), part(Take))));
    }
}
