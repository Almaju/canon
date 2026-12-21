//! Guess identities F(input) = expression. The samples only prune the
//! search. No candidate goes to the emitter on the strength of examples.
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Input,
    Apply(Op, Box<Expr>),
    Join(Box<Expr>, Box<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Call,
    Head,
    Tail,
    Take,
    Skip,
    Even,
    Odd,
}

use Expr::*;
use Op::*;

impl Op {
    fn apply(self, x: &[u8], i: usize, f: &impl Fn(&[u8]) -> Vec<u8>) -> Vec<u8> {
        match self {
            Call => f(x),
            Head => x[..1.min(x.len())].to_vec(),
            Tail => x[1.min(x.len())..].to_vec(),
            Take => x[..i.min(x.len())].to_vec(),
            Skip => x[i.min(x.len())..].to_vec(),
            Even => x.iter().step_by(2).copied().collect(),
            Odd => x.iter().skip(1).step_by(2).copied().collect(),
        }
    }
}

// The unknown function preserves length. Try observations at several
// cuts, including both endpoints. Keep one representative of each
// observed behavior, recording alternative derivations of the goal.
pub fn identities(f: impl Fn(&[u8]) -> Vec<u8>) -> Vec<Expr> {
    let probes: &[(&[u8], usize)] = &[
        (&[4, 1, 2, 0], 0),
        (&[3, 0, 2], 1),
        (&[4, 1, 2, 0], 2),
        (&[2, 1, 0, 3], 3),
        (&[1, 0, 3, 2], 4),
    ];
    let input: Vec<_> = probes.iter().map(|(xs, _)| xs.to_vec()).collect();
    let goal: Vec<_> = input.iter().map(|xs| f(xs)).collect();
    let mut seen = HashSet::from([input.clone()]);
    let mut terms = vec![vec![], vec![(Input, input)]];
    let mut found = Vec::new();
    for size in 2..=8 {
        let mut group = Vec::new();
        let mut record = |expr: Expr, values: Vec<Vec<u8>>| {
            if values == goal && size > 2 {
                found.push(expr.clone());
            }
            if seen.insert(values.clone()) {
                group.push((expr, values));
            }
        };
        for (arg, rows) in &terms[size - 1] {
            for op in [Call, Head, Tail, Take, Skip, Even, Odd] {
                let values = rows
                    .iter()
                    .zip(probes)
                    .map(|(x, (_, i))| op.apply(x, *i, &f))
                    .collect();
                record(Apply(op, Box::new(arg.clone())), values);
            }
        }
        for i in 1..size - 1 {
            for (a, x) in &terms[i] {
                for (b, y) in &terms[size - 1 - i] {
                    if x.iter()
                        .zip(y)
                        .zip(probes)
                        .any(|((l, r), (xs, _))| l.len() + r.len() > xs.len())
                    {
                        continue;
                    }
                    let values = x
                        .iter()
                        .zip(y)
                        .map(|(l, r)| [l.as_slice(), r].concat())
                        .collect();
                    record(Join(Box::new(a.clone()), Box::new(b.clone())), values);
                }
            }
        }
        terms.push(group);
    }
    found
}
