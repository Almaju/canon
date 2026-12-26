//! A small deductive synthesizer for lists. Search works on contiguous
//! slices and residual calls on their suffixes. The emitter only receives
//! a plan checked against the two observations.
use super::search::{
    identities,
    Expr::{self, *},
    Op::*,
};
use crate::ast::{Expr as Core, FunctionDef, Item, TypeExpr};
use crate::made::{arm, bodied, int, make, named, of, parts, ty, var};
use crate::packed::NOWHERE;
use crate::syntax::core::params;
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

impl Slice {
    fn ordered(self) -> bool {
        self.recurse || (self.start == Start && self.end == One)
    }
}

impl Plan {
    // Independent of tests on example lists. For n >= 2 both interior
    // bounds are strictly between 0 and n. A full, adjacent cover gives
    // Ties(input,k) = Ties(left,k) ++ Ties(right,k) for every k.
    fn check(&self) -> Result<(), String> {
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
        // possible comparison patterns on x, y, z have ranks in 0..3, and
        // distinct items may share a rank.
        for x in 0..3 {
            for y in 0..3 {
                let side = self.next[slot(x.cmp(&y))];
                let (first, other) = if side == Left { (x, y) } else { (y, x) };
                for z in 0..3 {
                    if other > z {
                        continue;
                    }
                    match first.cmp(&z) {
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
fn example(input: &[u8]) -> Vec<u8> {
    fn witness(xs: &[u8], ys: &mut [u8], i: usize) -> bool {
        if i == ys.len() {
            let ascending = ys.windows(2).all(|w| w[0] / 2 <= w[1] / 2);
            return ascending
                && xs.iter().all(|p| {
                    let same = |a: &&u8| **a / 2 == *p / 2;
                    xs.iter().filter(same).eq(ys.iter().filter(same))
                });
        }
        for j in i..ys.len() {
            ys.swap(i, j);
            if witness(xs, ys, i + 1) {
                return true;
            }
            ys.swap(i, j);
        }
        false
    }
    let mut ys = input.to_vec();
    assert!(witness(input, &mut ys, 0));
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

fn candidates() -> Vec<Plan> {
    let mut plans = Vec::new();
    for candidate in identities(example) {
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
            if plan.check().is_ok() {
                plans.push(plan);
            }
        }
    }
    plans
}

fn search() -> Result<Plan, String> {
    // Among certified programs prefer a balanced cut (logarithmic
    // recursion depth), then fewer calls.
    candidates()
        .into_iter()
        .min_by_key(|p| {
            (
                p.left.end != Half,
                p.left.recurse as u8 + p.right.recurse as u8,
            )
        })
        .ok_or_else(|| "no decreasing plan satisfies both equations".into())
}

/// The passage `head` that sorts, by what its laws say: whether it goes up,
/// and whether entries of one rank keep their order.
pub fn derive(head: &FunctionDef, ascending: bool, ties: bool) -> Result<Vec<Item>, String> {
    if !ties {
        return Err("missing Ties: [] and [a] both satisfy the order for [a]".into());
    }
    if !ascending {
        return Err("missing direction: [a,b] and [b,a] both preserve distinct keys".into());
    }
    Ok(emit(head, &search()?))
}

// Two cursors, one on each sorted slice, and what is in order so far.
fn emit(head: &FunctionDef, plan: &Plan) -> Vec<Item> {
    let name = super::stem(&head.return_ty);
    // The prelude exposes its helper types to existing users. Fresh
    // operations must be able to coexist with them in the same program.
    let scope = if name == "Sort" { "" } else { name };
    let called = |part: &str| format!("{scope}{part}");
    let [back, back_at, front, front_at] = ["Back", "BackAt", "Front", "FrontAt"].map(called);
    let [merging, ordered, placed] = ["Merging", "Ordered", "Placed"].map(called);
    let each = |name: &str| of(name, vec![ty("T")]);
    let over = |name: &str, body: TypeExpr| super::over(&["T"], named(name, body));
    let part = |name: &str| var(&merging).part(name);

    let cut = || match plan.left.end {
        Half => var("List").to("Length").by("Quotient", 2),
        _ => int(1),
    };
    let sorted = |slice: Slice, value: Core| match slice.recurse {
        true => value.to(name),
        false => value,
    };
    let left = sorted(plan.left, var("List").with("Take", [cut()]));
    let right = sorted(plan.right, var("List").with("Skip", [cut()]));
    let start = [
        make(&back_at, [int(1)]),
        make(&front_at, [int(1)]),
        make("List", []).to(&ordered),
        right.to(&back),
    ];
    let start = left.to(&front).with(&merging, start).to(name);
    let whole = var("List").to("Length").by("Lt", 2);

    // What is left of one side when the other has no more.
    let rest = |side: &str, at: &str| {
        let rest = part(side).with("Skip", [part(at).by("Difference", 1)]);
        part(&ordered).with("Joined", [rest])
    };
    let first = part(&front).with("At", [part(&front_at)]);
    let placing = var("T").to(&placed).with(name, [var(&merging)]);
    let other = part(&back).with("At", [part(&back_at)]);
    let step = |order: Ordering| {
        let next = |at: &str| part(at).by("Sum", 1).to(at);
        let (a, b, value) = match plan.next[slot(order)] {
            Left => (part(&back_at), next(&front_at), &placed[..]),
            Right => (next(&back_at), part(&front_at), "T"),
        };
        let more = part(&ordered).with("Append", [var(value)]).to(&ordered);
        let next = part(&back).with(&merging, [a, part(&front), b, more]);
        arm(ty(&format!("{order:?}")), next.to(name))
    };
    let compared = var(&placed).with("Ord", [var("T")]);
    let compared = compared.told([Equal, Greater, Less].map(step).to_vec());

    let passage = |inputs: Vec<TypeExpr>, body: Core| {
        let params = params(inputs, NOWHERE);
        let head = head.clone();
        bodied(&FunctionDef { params, ..head }, body)
    };
    let all = [&back, &back_at, &front, &front_at, &ordered];
    let all = all.map(|n| if n.ends_with("At") { ty(n) } else { each(n) });
    vec![
        over(&back, each("List")),
        named(&back_at, ty("Int")),
        over(&merging, parts(all.to_vec())),
        over(&front, each("List")),
        named(&front_at, ty("Int")),
        over(&placed, ty("T")),
        over(&ordered, each("List")),
        bodied(head, whole.choosing(start, var("List"))),
        passage(
            vec![each(&merging)],
            first.holding(ty("T"), rest(&back, &back_at), placing),
        ),
        passage(
            vec![each(&placed), each(&merging)],
            other.holding(ty("T"), rest(&front, &front_at), compared),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_laws_admit_insertion_and_balanced_recursion() {
        let plans = candidates();
        assert!(plans.iter().any(|p| p.left.end == One && !p.left.recurse));
        assert!(plans.iter().any(|p| p.left.end == Half && p.left.recurse));
        assert_eq!(search().unwrap().left.end, Half);
    }

    #[test]
    fn the_checker_rejects_bad_steps_independently_of_the_search() {
        let mut plan = search().unwrap();
        plan.next[slot(Equal)] = Right;
        assert!(plan.check().unwrap_err().contains("unstable"));
        plan.next[slot(Equal)] = Left;
        plan.next[slot(Less)] = Right;
        assert!(plan.check().unwrap_err().contains("inversion"));
        plan.right.start = Start;
        assert!(plan.check().unwrap_err().contains("slices"));
    }

    #[test]
    fn independent_observation_recovers_the_reverse_identity() {
        let terms = identities(|xs| xs.iter().rev().copied().collect());
        let part = |op| Box::new(Apply(Call, Box::new(Apply(op, Box::new(Input)))));
        assert!(terms.contains(&Join(part(Skip), part(Take))));
    }
}
