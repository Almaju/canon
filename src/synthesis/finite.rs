//! A relation over a finite partition of the bytes: which of several sets a
//! byte is in, found by a small decision tree.
use crate::ast::Expr;
use crate::made::var;
use std::collections::{BTreeMap, BTreeSet};

type Mask = u64;

/// A primitive test, and the rows on which it is true.
struct Test {
    asks: &'static str,
    than: i64,
    rows: Mask,
}

/// What a `Byte` in each of `sets`, which share none, gives, and `other`
/// what any other does.
pub fn decided(sets: &[(Vec<(u8, u8)>, Expr)], other: &Expr) -> Result<Expr, String> {
    // Membership is constant between successive endpoints.
    let mut cuts = BTreeSet::from([i64::MIN]);
    for (from, to) in sets.iter().flat_map(|(set, _)| set) {
        cuts.extend([i64::from(*from), i64::from(*to) + 1]);
    }
    if cuts.len() > 63 {
        return Err("more than 63 integer cells".into());
    }
    let cuts = cuts.into_iter().collect::<Vec<_>>();
    let mut tests = Vec::new();
    for (i, &than) in cuts.iter().enumerate().skip(1) {
        let mut test = |asks, rows| tests.push(Test { asks, than, rows });
        if cuts.get(i + 1) == Some(&(than + 1)) {
            test("Eq", 1 << i);
        }
        test("Lt", (1 << i) - 1);
    }
    let holds = |cut: i64, set: &[(u8, u8)]| {
        let within = |(from, to): &(u8, u8)| (i64::from(*from)..=i64::from(*to)).contains(&cut);
        set.iter().any(within)
    };
    let answer = |cut: &i64| sets.iter().position(|(set, _)| holds(*cut, set));
    let answers = cuts.iter().map(answer).collect::<Vec<_>>();
    let all = (1 << answers.len()) - 1;
    let (_, plan) = best(&tests, &answers, all, &mut BTreeMap::new());
    Ok(plan.emit(&tests, &|set| set.map_or(other, |i| &sets[i].1).clone()))
}

#[derive(Clone)]
enum Plan {
    Value(Option<usize>),
    Branch(usize, Box<Plan>, Box<Plan>),
}

impl Plan {
    fn emit(&self, tests: &[Test], value: &dyn Fn(Option<usize>) -> Expr) -> Expr {
        match self {
            Self::Value(set) => value(*set),
            Self::Branch(i, no, yes) => {
                let test = var("Byte").by(tests[*i].asks, tests[*i].than);
                test.choosing(no.emit(tests, value), yes.emit(tests, value))
            }
        }
    }
}

type Choice = ((usize, usize), Plan);

// Split only on a test that strictly reduces both subproblems.
fn best(
    tests: &[Test],
    answers: &[Option<usize>],
    rows: Mask,
    cache: &mut BTreeMap<Mask, Choice>,
) -> Choice {
    if let Some(hit) = cache.get(&rows) {
        return hit.clone();
    }
    let answer = answers[rows.trailing_zeros() as usize];
    let mut inside = (0..answers.len()).filter(|i| rows & (1 << i) != 0);
    if inside.all(|i| answers[i] == answer) {
        return ((0, 0), Plan::Value(answer));
    }
    let mut winner: Option<Choice> = None;
    for (i, test) in tests.iter().enumerate() {
        let (left, right) = (rows & !test.rows, rows & test.rows);
        if left == 0 || right == 0 {
            continue;
        }
        let ((a, x), no) = best(tests, answers, left, cache);
        let ((b, y), yes) = best(tests, answers, right, cache);
        let cost = (1 + a + b, 1 + x.max(y));
        if winner.as_ref().is_none_or(|(old, _)| cost < *old) {
            winner = Some((cost, Plan::Branch(i, Box::new(no), Box::new(yes))));
        }
    }
    let result = winner.expect("primitive tests distinguish every row");
    cache.insert(rows, result.clone());
    result
}
