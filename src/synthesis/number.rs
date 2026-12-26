//! Lists that write a number, one digit at an end and the rest at the
//! other. An operation is a polynomial over the values of its inputs.
//! A digit is what remains of the polynomial modulo the base. What is
//! left over must be the polynomial of a smaller call, or it asks for an
//! operation with one more input, the carry. Values are never bounded.
//! Every step is an identity between polynomials, every integer stays in
//! the range computed for it, and induction is on the length of a list
//! or on an integer that decreases to zero.
use crate::ast::{Expr as Core, FunctionDef, Item};
use crate::made::{arm, bodied, int, make, named, passage, ty, var};
use std::cell::RefCell;
use std::collections::BTreeMap;

pub type Range = (i128, i128);
pub const INF: i128 = 1 << 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Arith {
    Sum,
    Difference,
    Product,
    Quotient,
    Remainder,
}
use Arith::*;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Expr {
    Int(i128),
    Param(usize),
    // The digit at the open end of an input, and the others.
    Head(usize),
    Tail(usize),
    Nil,
    Cons(Box<Expr>, Box<Expr>),
    Math(Arith, Box<Expr>, Box<Expr>),
    Call(usize, Vec<Expr>),
    // Only in a law. No primitive computes it.
    Power(i128, Box<Expr>),
    Below(Box<Expr>, i128),
    Truth(bool),
}
use Expr::*;

fn math(op: Arith, a: Expr, b: Expr) -> Expr {
    Math(op, Box::new(a), Box::new(b))
}

/// A sum of products of atoms, with their coefficients.
pub type Poly = BTreeMap<Vec<Expr>, i128>;

fn add(p: &mut Poly, atoms: Vec<Expr>, n: i128) {
    let sum = p.get(&atoms).copied().unwrap_or(0) + n;
    if sum == 0 {
        p.remove(&atoms);
    } else {
        p.insert(atoms, sum);
    }
}

pub fn atom(e: Expr) -> Poly {
    match e {
        Int(0) => Poly::new(),
        Int(n) => Poly::from([(vec![], n)]),
        e => Poly::from([(vec![e], 1)]),
    }
}

pub fn plus(a: &Poly, b: &Poly, times: i128) -> Poly {
    let mut out = a.clone();
    for (atoms, n) in b {
        add(&mut out, atoms.clone(), n * times);
    }
    out
}

pub fn product(a: &Poly, b: &Poly) -> Poly {
    let mut out = Poly::new();
    for (x, m) in a {
        for (y, k) in b {
            let mut xy = [x.as_slice(), y].concat();
            xy.sort();
            add(&mut out, xy, m * k);
        }
    }
    out
}

// Replace every atom by a polynomial.
fn replace(p: &Poly, f: &impl Fn(&Expr) -> Poly) -> Poly {
    let mut out = Poly::new();
    for (atoms, n) in p {
        let mut term = atom(Int(*n));
        for a in atoms {
            term = product(&term, &f(a));
        }
        out = plus(&out, &term, 1);
    }
    out
}

fn divided(p: &Poly, n: i128) -> Option<Poly> {
    p.iter()
        .map(|(atoms, k)| (k % n == 0).then(|| (atoms.clone(), k / n)))
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub ty: String,
    pub list: bool,
    /// Of a number: a list may be worth anything.
    pub range: Range,
}

/// The value of the output, or whether that value is negative.
#[derive(Clone, Debug)]
pub struct Op {
    pub name: String,
    pub params: Vec<Param>,
    pub law: Poly,
    pub negative: bool,
}

#[derive(Clone, Debug)]
enum Code {
    // With the ranges of the first input of its self calls.
    Leaf(Expr, Vec<Range>),
    Split(usize, Box<Code>, Box<Code>),
    Test(Expr, Box<Code>, Box<Code>),
}
use Code::*;

pub struct Number {
    /// The digits go from 0 to the base, excluded.
    pub base: i128,
    /// Whether the digit of weight one comes first in the list.
    pub front: bool,
}

// What a branch knows. A tested expression has a smaller range.
#[derive(Clone, Default)]
struct Known {
    ranges: BTreeMap<Expr, Range>,
    empty: Vec<usize>,
    split: Vec<usize>,
}

impl Known {
    fn with(&self, e: &Expr, range: Range) -> Known {
        let mut out = self.clone();
        out.ranges.insert(e.clone(), range);
        out
    }
}

// Induct on the length of the lists, or on an integer input.
#[derive(Clone, Copy)]
enum Measure {
    Length,
    Value(usize),
}

struct Solver<'a> {
    number: &'a Number,
    // The unknown comes last.
    ops: &'a [Op],
    measure: Measure,
    // Polynomials left after a digit that no operation accepts as is.
    residues: RefCell<Vec<(Poly, Range)>>,
    // Lists already found in the current branch.
    memo: RefCell<BTreeMap<(Poly, bool, usize), Vec<Expr>>>,
}

fn times(a: i128, b: i128) -> i128 {
    if a.abs() >= INF || b.abs() >= INF {
        return a.signum() * b.signum() * INF;
    }
    let ab = a.checked_mul(b).unwrap_or(a.signum() * b.signum() * INF);
    ab.clamp(-INF, INF)
}

fn small((lo, hi): Range) -> bool {
    lo >= i64::MIN.into() && hi <= i64::MAX.into()
}

fn hull(of: impl Iterator<Item = Range>) -> Range {
    of.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))).unwrap()
}

impl<'a> Solver<'a> {
    fn new(number: &'a Number, ops: &'a [Op], measure: Measure) -> Self {
        Solver {
            number,
            ops,
            measure,
            residues: Default::default(),
            memo: Default::default(),
        }
    }

    fn op(&self) -> &Op {
        self.ops.last().unwrap()
    }

    fn list(&self, e: &Expr) -> bool {
        match e {
            Param(i) => self.op().params[*i].list,
            Tail(_) => true,
            _ => false,
        }
    }

    fn range(&self, known: &Known, e: &Expr) -> Range {
        if let Some(range) = known.ranges.get(e) {
            return *range;
        }
        match e {
            Int(n) => (*n, *n),
            Param(i) => self.op().params[*i].range,
            Head(_) => (0, self.number.base - 1),
            Power(base, e) => {
                let (lo, hi) = self.range(known, e);
                let power = |n: i128| {
                    let n = n.clamp(0, 100) as u32;
                    base.checked_pow(n).map_or(INF, |n| n.min(INF))
                };
                (power(lo), power(hi))
            }
            Math(op, a, b) => {
                let (a, b) = (self.range(known, a), self.range(known, b));
                let clamp = |(lo, hi): Range| (lo.max(-INF), hi.min(INF));
                match op {
                    Sum => clamp((a.0 + b.0, a.1 + b.1)),
                    Difference => clamp((a.0 - b.1, a.1 - b.0)),
                    Product => {
                        let ends = [(a.0, b.0), (a.0, b.1), (a.1, b.0), (a.1, b.1)];
                        hull(ends.iter().map(|&(x, y)| (times(x, y), times(x, y))))
                    }
                    Quotient => (a.0 / b.0, a.1 / b.0),
                    Remainder if a.0 >= 0 && a.1 < b.0 => a,
                    Remainder => (0, b.0 - 1),
                }
            }
            _ => (0, INF),
        }
    }

    fn bounds(&self, known: &Known, p: &Poly) -> Range {
        let mut out = (0, 0);
        for (atoms, n) in p {
            let mut term = (*n, *n);
            for a in atoms {
                let a = self.range(known, a);
                let ends = [(term.0, a.0), (term.0, a.1), (term.1, a.0), (term.1, a.1)];
                term = hull(ends.iter().map(|&(x, y)| (times(x, y), times(x, y))));
            }
            out = ((out.0 + term.0).max(-INF), (out.1 + term.1).min(INF));
        }
        out
    }

    fn simple(&self, known: &Known, p: &Poly) -> Poly {
        replace(p, &|a| match self.range(known, a) {
            (lo, hi) if lo == hi => atom(Int(lo)),
            _ => atom(a.clone()),
        })
    }

    // An integer expression in which no step leaves 64 bits.
    fn scalar(&self, known: &Known, p: &Poly) -> Option<Expr> {
        let fits = |e: &Expr| small(self.range(known, e));
        let mut terms = p.iter().collect::<Vec<_>>();
        terms.sort_by_key(|(atoms, n)| (**n < 0, atoms.is_empty()));
        let mut out: Option<Expr> = None;
        for (atoms, n) in terms {
            let mut term = None;
            for a in atoms {
                if self.list(a) || matches!(a, Power(..)) {
                    return None;
                }
                term = Some(match term {
                    None => a.clone(),
                    Some(t) => math(Product, t, a.clone()),
                });
                term.as_ref().filter(|t| fits(t))?;
            }
            let term = match term {
                Some(t) if n.abs() == 1 => t,
                Some(t) => math(Product, t, Int(n.abs())),
                None => Int(n.abs()),
            };
            let sum = match out {
                None if *n > 0 => term.clone(),
                None => math(Difference, Int(0), term.clone()),
                Some(sum) => math(if *n > 0 { Sum } else { Difference }, sum, term.clone()),
            };
            if !fits(&term) || !fits(&sum) {
                return None;
            }
            out = Some(sum);
        }
        Some(out.unwrap_or(Int(0)))
    }

    // The part without lists.
    fn low(&self, p: &Poly) -> Poly {
        let own = |a: &Expr| self.list(a) || matches!(a, Power(..));
        let low = p.iter().filter(|(atoms, _)| !atoms.iter().any(own));
        low.map(|(atoms, n)| (atoms.clone(), *n)).collect()
    }

    // p = digit + base * rest, for the digit in 0..base.
    fn peel(&self, known: &Known, p: &Poly) -> Option<(Expr, Poly)> {
        let base = self.number.base;
        let low = self.low(p);
        let rest = divided(&plus(p, &low, -1), base)?;
        let low = self.scalar(known, &low)?;
        let (lo, hi) = self.range(known, &low);
        let k = lo.div_euclid(base);
        let (digit, left) = if k == hi.div_euclid(base) {
            let digit = match k {
                0 => low,
                k if k < 0 => math(Sum, low, Int(-k * base)),
                k => math(Difference, low, Int(k * base)),
            };
            (digit, Int(k))
        } else if lo >= 0 {
            let digit = math(Remainder, low.clone(), Int(base));
            (digit, math(Quotient, low, Int(base)))
        } else {
            return None;
        };
        let rest = plus(&rest, &atom(left.clone()), 1);
        if left != Int(0) {
            let range = self.range(known, &left);
            self.residues.borrow_mut().push((rest.clone(), range));
        }
        Some((digit, rest))
    }

    // Also p with a power of the law written as a multiple of a lower one.
    fn scaled(&self, known: &Known, p: &Poly) -> Vec<Poly> {
        let mut out = vec![p.clone()];
        for (base, i) in powers(p) {
            for step in self.steps(base) {
                if self.range(known, &Param(i)).0 < step {
                    continue;
                }
                let less = math(Difference, Param(i), Int(step));
                let less = Power(base, Box::new(less));
                let term = BTreeMap::from([(vec![less], base.pow(step as u32))]);
                out.push(replace(p, &|a| match a {
                    Power(b, e) if *b == base && **e == Param(i) => term.clone(),
                    a => atom(a.clone()),
                }));
            }
        }
        out
    }

    // One, and the most that one digit can take at once.
    fn steps(&self, base: i128) -> Vec<i128> {
        let fits = |n: &i128| {
            let power = base.checked_pow(*n as u32);
            power.is_some_and(|p| p <= self.number.base)
        };
        let most = (2..64).take_while(fits).last();
        [1].into_iter().chain(most).collect()
    }

    // Lists whose value is p. The caller of the unknown promises that
    // its own polynomial is not negative.
    fn lists(&self, known: &Known, p: &Poly, promised: bool, fuel: usize) -> Vec<Expr> {
        let p = self.simple(known, p);
        let key = (p, promised, fuel);
        if let Some(found) = self.memo.borrow().get(&key) {
            return found.clone();
        }
        let found = self.lists_of(known, &key.0, promised, fuel);
        self.memo.borrow_mut().insert(key, found.clone());
        found
    }

    fn lists_of(&self, known: &Known, p: &Poly, promised: bool, fuel: usize) -> Vec<Expr> {
        let (lo, hi) = self.bounds(known, p);
        if !promised && lo < 0 {
            return vec![];
        }
        if hi <= 0 {
            return vec![known.empty.first().map_or(Nil, |i| Param(*i))];
        }
        if let [(atoms, 1)] = p.iter().map(|(a, n)| (a, *n)).collect::<Vec<_>>()[..] {
            if let [a] = &atoms[..] {
                if self.list(a) {
                    return vec![a.clone()];
                }
            }
        }
        for i in &known.split {
            let whole = [(vec![Head(*i)], 1), (vec![Tail(*i)], self.number.base)];
            if *p == Poly::from(whole) {
                return vec![Param(*i)];
            }
        }
        if fuel == 0 {
            return vec![];
        }
        let mut out = vec![];
        for p in self.scaled(known, p) {
            for o in 0..self.ops.len() {
                out.extend(self.apply(known, o, &p, false, fuel - 1));
            }
            if let Some((digit, rest)) = self.peel(known, &p) {
                // The coefficients of the lists shrink. An integer alone
                // could go on.
                let fuel = fuel - (self.low(&p) == p) as usize;
                for rest in self.lists(known, &rest, true, fuel) {
                    out.push(Cons(Box::new(digit.clone()), Box::new(rest)));
                }
            }
        }
        out
    }

    // Ways to tell whether p is negative. A digit never decides alone.
    fn signs(&self, known: &Known, p: &Poly, fuel: usize) -> Vec<Expr> {
        let p = self.simple(known, p);
        let (lo, hi) = self.bounds(known, &p);
        if hi < 0 || lo >= 0 {
            return vec![Truth(hi < 0)];
        }
        if self.low(&p) == p {
            let low = self.scalar(known, &p);
            return low.map(|e| Below(Box::new(e), 0)).into_iter().collect();
        }
        if fuel == 0 {
            return vec![];
        }
        let mut out = vec![];
        for o in 0..self.ops.len() {
            out.extend(self.apply(known, o, &p, true, fuel - 1));
        }
        if let Some((_, rest)) = self.peel(known, &p) {
            out.extend(self.signs(known, &rest, fuel));
        }
        out
    }

    // Calls to an operation whose law gives p.
    fn apply(&self, known: &Known, o: usize, p: &Poly, sign: bool, fuel: usize) -> Vec<Expr> {
        let op = &self.ops[o];
        if op.negative != sign {
            return vec![];
        }
        let law = op.law.iter().filter(|(atoms, _)| !atoms.is_empty());
        let law = law.collect::<Vec<_>>();
        let fixed = op.law.get(&vec![]).copied().unwrap_or(0);
        let p = plus(p, &atom(Int(fixed)), -1);
        if p.is_empty() || law.is_empty() || p.len() > 5 {
            return vec![];
        }
        // Give every term of p to a term of the law.
        let mut out = vec![];
        for choice in 0..law.len().pow(p.len() as u32) {
            let mut groups = vec![Poly::new(); law.len()];
            let mut rest = choice;
            for (atoms, n) in &p {
                groups[rest % law.len()].insert(atoms.clone(), *n);
                rest /= law.len();
            }
            let mut found = vec![vec![None; op.params.len()]];
            for ((atoms, n), group) in law.iter().zip(&groups) {
                let Some(group) = divided(group, **n) else {
                    found.clear();
                    break;
                };
                // What is left once the integers are known is a list.
                let mut atoms = atoms.to_vec();
                atoms.sort_by_key(|a| matches!(a, Param(i) if op.params[*i].list));
                let step = |args| self.factor(known, op, &atoms, &group, args, fuel);
                found = found.into_iter().flat_map(step).collect();
            }
            for args in found {
                let args = args.into_iter().collect::<Option<Vec<_>>>();
                let Some(args) = args.filter(|a| self.allowed(known, o, a)) else {
                    continue;
                };
                out.push(Call(o, args));
            }
        }
        out
    }

    // Inputs whose product is the group.
    fn factor(
        &self,
        known: &Known,
        op: &Op,
        atoms: &[Expr],
        group: &Poly,
        args: Vec<Option<Expr>>,
        fuel: usize,
    ) -> Vec<Vec<Option<Expr>>> {
        let (first, rest) = match atoms {
            [] if *group == atom(Int(1)) => return vec![args],
            [] => return vec![],
            [first, rest @ ..] => (first, rest),
        };
        let mut out = vec![];
        let mut set = |i: usize, e: Expr, left: &Poly| {
            let mut args = args.clone();
            if args[i].as_ref().is_some_and(|old| *old != e) {
                return;
            }
            args[i] = Some(e);
            out.extend(self.factor(known, op, rest, left, args, fuel));
        };
        // Atoms that divide the group, and what is left of it.
        let common = |fits: &dyn Fn(&Expr) -> bool| {
            let Some((atoms, _)) = group.first_key_value() else {
                return vec![];
            };
            let mut out: Vec<(Expr, Poly)> = vec![];
            for a in atoms.iter().filter(|a| fits(a)) {
                let left = group.iter().map(|(atoms, n)| {
                    let at = atoms.iter().position(|b| a == b)?;
                    let mut atoms = atoms.clone();
                    atoms.remove(at);
                    Some((atoms, *n))
                });
                if let Some(left) = left.collect() {
                    out.push((a.clone(), left));
                }
            }
            out.dedup();
            out
        };
        match first {
            Power(base, e) => {
                let Param(i) = **e else { return vec![] };
                for (a, left) in common(&|a| matches!(a, Power(b, _) if b == base)) {
                    let Power(_, e) = a else { continue };
                    set(i, *e, &left);
                }
            }
            Param(i) if op.params[*i].list => {
                if rest.is_empty() {
                    for e in self.lists(known, group, false, fuel) {
                        set(*i, e, &atom(Int(1)));
                    }
                } else {
                    for (a, left) in common(&|a| self.list(a)) {
                        set(*i, a, &left);
                    }
                }
            }
            Param(i) if rest.is_empty() => {
                if let Some(e) = self.scalar(known, group) {
                    set(*i, e, &atom(Int(1)));
                }
            }
            Param(i) if group.is_empty() => set(*i, Int(op.params[*i].range.0.max(0)), group),
            Param(i) => {
                let gcd = |a: i128, b: i128| {
                    let (mut a, mut b) = (a.abs(), b.abs());
                    while b > 0 {
                        (a, b) = (b, a % b);
                    }
                    a
                };
                let content = group.values().fold(0, |a, b| gcd(a, *b));
                let whole = divided(group, content).unwrap();
                set(*i, Int(content), &whole);
                for (a, left) in common(&|a| !self.list(a) && !matches!(a, Power(..))) {
                    if content != 1 {
                        let left = divided(&left, content).unwrap();
                        set(*i, math(Product, a.clone(), Int(content)), &left);
                    }
                    set(*i, a, &left);
                }
            }
            _ => {}
        }
        out
    }

    fn allowed(&self, known: &Known, o: usize, args: &[Expr]) -> bool {
        let own = o + 1 == self.ops.len();
        let fits = args.iter().zip(&self.ops[o].params).enumerate();
        let fits = fits.into_iter().all(|(i, (e, p))| {
            let (lo, hi) = self.range(known, e);
            // The range of a carry is not known yet.
            p.list || (own && i == 0) || (lo >= p.range.0 && hi <= p.range.1)
        });
        if !own || !fits {
            return fits;
        }
        match self.measure {
            // Each list is a different input or its tail, one at least
            // is shorter.
            Measure::Length => {
                let mut from = vec![];
                let mut shorter = false;
                for (e, p) in args.iter().zip(&self.op().params) {
                    match e {
                        _ if !p.list => {}
                        Nil => {}
                        Param(i) if known.empty.contains(i) => {}
                        Param(i) => from.push(*i),
                        Tail(i) => {
                            shorter = true;
                            from.push(*i);
                        }
                        _ => return false,
                    }
                }
                let n = from.len();
                from.sort();
                from.dedup();
                shorter && n == from.len()
            }
            Measure::Value(i) => match &args[i] {
                Math(op, a, b) if **a == Param(i) => {
                    let (lo, _) = self.range(known, a);
                    match (op, &**b) {
                        (Quotient, Int(b)) => lo >= 1 && *b > 1,
                        (Difference, Int(b)) => *b >= 1 && lo >= *b,
                        _ => false,
                    }
                }
                _ => false,
            },
        }
    }

    // The first input of the calls to the unknown.
    fn carries(&self, known: &Known, e: &Expr, out: &mut Vec<Range>) {
        match e {
            Cons(_, b) => self.carries(known, b, out),
            Call(o, args) => {
                if o + 1 == self.ops.len() {
                    out.push(self.range(known, &args[0]));
                }
                args.iter().for_each(|a| self.carries(known, a, out));
            }
            _ => {}
        }
    }

    // Programs with a bounded depth of cases, the short ones first.
    fn programs(&self, known: &Known, p: &Poly, fuel: usize) -> Vec<Code> {
        let p = self.simple(known, p);
        let leaves = |fuel| match self.op().negative {
            true => self.signs(known, &p, fuel),
            false => self.lists(known, &p, true, fuel),
        };
        self.memo.borrow_mut().clear();
        let mut depths = (1..=3).map(leaves);
        let mut leaves = depths.find(|found| !found.is_empty()).unwrap_or_default();
        leaves.sort_by_key(|e| (size(e), e.clone()));
        leaves.dedup();
        leaves.truncate(4);
        let leaf = |e: Expr| {
            let mut calls = vec![];
            self.carries(known, &e, &mut calls);
            Leaf(e, calls)
        };
        let mut out = leaves.into_iter().map(leaf).collect::<Vec<_>>();
        if fuel == 0 {
            return out;
        }
        let mut both =
            |no: (Known, Poly), yes: (Known, Poly), join: &dyn Fn(Code, Code) -> Code| {
                let yes = self.programs(&yes.0, &yes.1, fuel - 1);
                if yes.is_empty() {
                    return;
                }
                for a in self.programs(&no.0, &no.1, fuel - 1) {
                    out.extend(yes.iter().map(|b| join(a.clone(), b.clone())));
                }
            };
        let last = known.split.last().map_or(0, |i| i + 1);
        for i in last..self.op().params.len() {
            if !p.keys().any(|atoms| atoms.contains(&Param(i))) || !self.op().params[i].list {
                continue;
            }
            let mut empty = known.clone();
            empty.split.push(i);
            let full = empty.clone();
            empty.empty.push(i);
            let as_poly = |to: Poly| {
                replace(&p, &|a| match a {
                    Param(j) if *j == i => to.clone(),
                    a => atom(a.clone()),
                })
            };
            let mut open = atom(Head(i));
            add(&mut open, vec![Tail(i)], self.number.base);
            both(
                (empty, as_poly(Poly::new())),
                (full, as_poly(open)),
                &|a, b| Split(i, Box::new(a), Box::new(b)),
            );
        }
        let mut tests = vec![];
        for (base, i) in powers(&p) {
            tests.extend(self.steps(base).into_iter().map(|n| (Param(i), n)));
        }
        if let Some(low) = self.scalar(known, &self.low(&p)) {
            tests.push((low.clone(), 0));
            if self.low(&p) == p {
                tests.push((low, 1));
            }
        }
        for (e, n) in tests {
            let (lo, hi) = self.range(known, &e);
            if lo < n && hi >= n {
                both(
                    (known.with(&e, (n, hi)), p.clone()),
                    (known.with(&e, (lo, n - 1)), p.clone()),
                    &|a, b| {
                        let test = Below(Box::new(e.clone()), n);
                        Test(test, Box::new(a), Box::new(b))
                    },
                );
            }
        }
        out.truncate(64);
        out
    }
}

// The inputs that the law uses as an exponent.
fn powers(p: &Poly) -> Vec<(i128, usize)> {
    let mut out = vec![];
    for a in p.keys().flatten() {
        if let Power(base, e) = a {
            if let Param(i) = **e {
                out.push((*base, i));
            }
        }
    }
    out.dedup();
    out
}

fn size(e: &Expr) -> usize {
    1 + match e {
        Cons(a, b) | Math(_, a, b) => size(a) + size(b),
        Call(_, args) => args.iter().map(size).sum(),
        Below(a, _) => size(a),
        _ => 0,
    }
}

fn any(e: &Expr, f: &dyn Fn(&Expr) -> bool) -> bool {
    f(e) || match e {
        Cons(a, b) | Math(_, a, b) => any(a, f) || any(b, f),
        Call(_, args) => args.iter().any(|a| any(a, f)),
        Below(a, _) => any(a, f),
        _ => false,
    }
}

impl Code {
    // Whether a test or a result has such a part.
    fn any(&self, f: &dyn Fn(&Expr) -> bool) -> bool {
        match self {
            Leaf(e, _) => any(e, f),
            Split(_, a, b) => a.any(f) || b.any(f),
            Test(e, a, b) => any(e, f) || a.any(f) || b.any(f),
        }
    }

    fn size(&self) -> usize {
        match self {
            Leaf(e, _) => size(e),
            Split(_, a, b) => 1 + a.size() + b.size(),
            Test(e, a, b) => size(e) + a.size() + b.size(),
        }
    }

    fn carries(&self, out: &mut Vec<Range>) {
        match self {
            Leaf(_, ranges) => out.extend(ranges),
            Split(_, a, b) | Test(_, a, b) => {
                a.carries(out);
                b.carries(out);
            }
        }
    }
}

type Plans = Vec<(Op, Code)>;

// Runs a program on small and extreme inputs.
struct Trial<'a> {
    number: &'a Number,
    plans: &'a [(Op, Code)],
    steps: usize,
}

#[derive(Clone, Debug, PartialEq)]
enum Value {
    One(i128),
    Many(Vec<i128>),
}
use Value::*;

impl Trial<'_> {
    fn eval(&mut self, e: &Expr, args: &[Value]) -> Option<Value> {
        let list = |i: &usize| match &args[*i] {
            Many(digits) => Some(digits.clone()),
            One(_) => None,
        };
        Some(match e {
            Int(n) => One(*n),
            Truth(b) => One(*b as i128),
            Nil => Many(vec![]),
            Param(i) => args[*i].clone(),
            Head(i) => One(*list(i)?.first()?),
            Tail(i) => Many(list(i)?.get(1..)?.to_vec()),
            Cons(a, b) => {
                let (One(a), Many(mut b)) = (self.eval(a, args)?, self.eval(b, args)?) else {
                    return None;
                };
                b.insert(0, a);
                Many(b)
            }
            Math(op, a, b) => {
                let (One(a), One(b)) = (self.eval(a, args)?, self.eval(b, args)?) else {
                    return None;
                };
                let n = match op {
                    Sum => a + b,
                    Difference => a - b,
                    Product => a * b,
                    Quotient => a / b,
                    Remainder => a % b,
                };
                One(i64::try_from(n).ok()?.into())
            }
            Below(a, n) => {
                let One(a) = self.eval(a, args)? else {
                    return None;
                };
                One((a < *n) as i128)
            }
            Call(o, inner) => {
                let inner = inner.iter().map(|a| self.eval(a, args));
                let inner = inner.collect::<Option<Vec<_>>>()?;
                self.call(*o, &inner)?
            }
            Power(..) => return None,
        })
    }

    fn call(&mut self, o: usize, args: &[Value]) -> Option<Value> {
        let mut code = &self.plans[o].1;
        // Without cases it could be inlined.
        self.steps += !matches!(code, Leaf(..)) as usize;
        if self.steps > 20_000 {
            return None;
        }
        loop {
            if !matches!(code, Leaf(..)) {
                self.steps += 1;
            }
            code = match code {
                Leaf(e, _) => return self.eval(e, args),
                Split(i, a, _) if args[*i] == Many(vec![]) => a,
                Split(_, _, b) => b,
                Test(e, a, b) => match self.eval(e, args)? {
                    One(0) => a,
                    _ => b,
                },
            }
        }
    }

    // Cases and calls over all the samples, unless there are more than
    // the limit. A leading zero costs more, since every later call pays
    // for it. A wrong result would refute the identities of the search.
    fn cost(
        &mut self,
        samples: &[(Vec<Value>, i128)],
        limit: usize,
    ) -> Result<Option<usize>, String> {
        let plans = self.plans;
        let op = &plans.last().unwrap().0;
        let mut steps = 0;
        for (args, goal) in samples {
            self.steps = 0;
            let Some(out) = self.call(plans.len() - 1, args) else {
                return Ok(None);
            };
            let right = match &out {
                One(sign) => op.negative && (*sign == 1) == (*goal < 0),
                Many(digits) => {
                    steps += 16 * digits.iter().rev().take_while(|d| **d == 0).count();
                    let own = digits.iter().all(|d| (0..self.number.base).contains(d));
                    own && self.number.value(digits) == Some(*goal)
                }
            };
            if !right {
                return Err(format!("{}: {args:?} gives {out:?}", op.name));
            }
            steps += self.steps;
            if steps > limit {
                return Ok(None);
            }
        }
        Ok(Some(steps))
    }
}

impl Number {
    fn value(&self, digits: &[i128]) -> Option<i128> {
        let step = |v: i128, d: &i128| v.checked_mul(self.base)?.checked_add(*d);
        digits.iter().rev().try_fold(0, step)
    }

    // The value of a law, unless it is too large to tell.
    fn law(&self, p: &Poly, args: &[Value]) -> Option<i128> {
        let mut out = 0i128;
        for (atoms, n) in p {
            let mut term = *n;
            for a in atoms {
                let a = match a {
                    Param(i) => match &args[*i] {
                        One(n) => *n,
                        Many(digits) => self.value(digits)?,
                    },
                    Power(base, e) => {
                        let Param(i) = **e else { return None };
                        let One(n) = args[i] else { return None };
                        base.checked_pow(n.try_into().ok()?)?
                    }
                    _ => return None,
                };
                term = term.checked_mul(a)?;
            }
            out = out.checked_add(term)?;
        }
        Some(out)
    }

    // Small and extreme inputs, with the value of the law on them.
    fn samples(&self, op: &Op) -> Vec<(Vec<Value>, i128)> {
        let base = self.base;
        let mut digits = vec![0, 1, base / 2, base - 1];
        digits.sort();
        digits.dedup();
        let mut lists = vec![vec![]];
        lists.extend(digits.iter().map(|d| vec![*d]));
        let pairs = digits
            .iter()
            .flat_map(|a| digits.iter().map(|b| vec![*a, *b]));
        lists.extend(pairs);
        let mut inputs: Vec<Vec<Value>> = vec![vec![]];
        for p in &op.params {
            let values = if p.list {
                lists.iter().cloned().map(Many).collect::<Vec<_>>()
            } else {
                let (lo, hi) = p.range;
                let near = [0, 1, 2, 7, 29, 30, 31, 45, base - 1, base, base * base - 1];
                let near = near.into_iter().chain([lo, lo + 1, hi - 1, hi]);
                let mut near = near.filter(|n| lo <= *n && *n <= hi).collect::<Vec<_>>();
                near.sort();
                near.dedup();
                near.into_iter().map(One).collect()
            };
            let more = |xs: Vec<Value>| {
                let more = |v: &Value| [xs.as_slice(), std::slice::from_ref(v)].concat();
                values.iter().map(more).collect::<Vec<_>>()
            };
            inputs = inputs.into_iter().flat_map(more).collect();
        }
        let goal = |args: Vec<Value>| {
            let goal = self.law(&op.law, &args)?;
            (op.negative || goal >= 0).then_some((args, goal))
        };
        inputs.into_iter().filter_map(goal).collect()
    }
}

// Steps, size and program.
type Best = Option<((usize, usize), Plans)>;

// Steps are worth more code only by a clear margin.
fn better(new: (usize, usize), old: (usize, usize)) -> bool {
    let ratio = if new.1 < old.1 { (3, 4) } else { (4, 3) };
    new.0 * ratio.0 < old.0 * ratio.1 && new != old && (new.0 < old.0 || new.1 < old.1)
}

// What a search brings back.
#[derive(Default)]
struct Search {
    // The cheapest program for the last operation.
    best: Best,
    // If a call gives a carry out of its range, the least range that
    // some program needs.
    wider: Option<Range>,
    residues: Vec<(Poly, Range)>,
}

fn search(number: &Number, plans: &Plans, op: &Op, cases: usize) -> Search {
    let mut ops = plans.iter().map(|(op, _)| op.clone()).collect::<Vec<_>>();
    ops.push(op.clone());
    let values = (0..op.params.len()).filter(|i| !op.params[*i].list);
    let measures = values.map(Measure::Value).chain([Measure::Length]);
    let mut out = Search::default();
    let samples = number.samples(op);
    for measure in measures {
        let solver = Solver::new(number, &ops, measure);
        for code in solver.programs(&Known::default(), &op.law, cases) {
            let own = op.params[0].range;
            let mut ranges = vec![own];
            code.carries(&mut ranges);
            let range = hull(ranges.into_iter());
            if range != own {
                let width = |r: Range| r.1 - r.0;
                if out.wider.is_none_or(|old| width(range) < width(old)) {
                    out.wider = Some(range);
                }
                continue;
            }
            let size = code.size();
            let mut plans = plans.clone();
            plans.push((op.clone(), code));
            let limit = out.best.as_ref();
            let limit = limit.map_or(usize::MAX, |((steps, _), _)| steps * 4 / 3);
            let mut trial = Trial {
                number,
                plans: &plans,
                steps: 0,
            };
            let cost = trial.cost(&samples, limit);
            let cost = cost.unwrap_or_else(|e| panic!("{e}"));
            let Some(cost) = cost.map(|steps| (steps, size)) else {
                continue;
            };
            if out.best.as_ref().is_none_or(|(old, _)| better(cost, *old)) {
                out.best = Some((cost, plans));
            }
        }
        out.residues.extend(solver.residues.into_inner());
    }
    out.residues
        .sort_by_key(|(p, range)| (p.len(), p.clone(), *range));
    out.residues.dedup();
    out
}

// The operation that also takes what a digit leaves over: its law is
// the residue with a new input in place of everything but the lists.
fn carried(op: &Op, name: &str, residue: &Poly, range: Range) -> Option<Op> {
    let list = |a: &Expr| match a {
        Param(i) => op.params[*i].list,
        a => matches!(a, Tail(_)),
    };
    let place = |a: &Expr| match a {
        Param(i) | Tail(i) => Some(*i),
        _ => None,
    };
    let high = residue.iter().filter(|(atoms, _)| atoms.iter().any(list));
    let high = high.map(|(atoms, n)| {
        let places = atoms.iter().map(place).collect::<Option<Vec<_>>>()?;
        Some((places, *n))
    });
    let high = high.collect::<Option<Vec<_>>>()?;
    let mut used = high
        .iter()
        .flat_map(|(at, _)| at.clone())
        .collect::<Vec<_>>();
    used.sort();
    used.dedup();
    if used.is_empty() {
        return None;
    }
    let mut law = atom(Param(0));
    for (places, n) in high {
        let place = |i| Param(used.iter().position(|j| i == *j).unwrap() + 1);
        law.insert(places.into_iter().map(place).collect(), n);
    }
    let mut params = vec![Param {
        ty: format!("{name}Carry"),
        list: false,
        range: (range.0.min(0), range.1.max(0)),
    }];
    params.extend(used.iter().map(|i| op.params[*i].clone()));
    Some(Op {
        name: format!("{name}Carried"),
        params,
        law,
        negative: op.negative,
    })
}

// Nested cases to try.
const CASES: std::ops::RangeInclusive<usize> = 2..=3;

// Widen the range of the carry until some program never leaves it.
fn settle(number: &Number, plans: &Plans, mut op: Op) -> Option<Plans> {
    for _ in 0..70 {
        let mut found = CASES.map(|cases| search(number, plans, &op, cases));
        let found = found.find(|s| s.best.is_some() || s.wider.is_some())?;
        if let Some((_, plans)) = found.best {
            return Some(plans);
        }
        op.params[0].range = found.wider?;
    }
    None
}

fn solve(number: &Number, plans: &Plans, op: &Op, name: &str) -> Option<Plans> {
    let n = plans.len();
    for cases in CASES {
        let Search {
            mut best, residues, ..
        } = search(number, plans, op, cases);
        let mut laws: Vec<Poly> = vec![];
        for (residue, range) in residues {
            let carry = carried(op, name, &residue, range);
            let Some(carry) = carry.filter(|c| !laws.contains(&c.law)) else {
                continue;
            };
            laws.push(carry.law.clone());
            let Some(more) = settle(number, plans, carry) else {
                continue;
            };
            let Some((cost, found)) = search(number, &more, op, cases).best else {
                continue;
            };
            if best.as_ref().is_none_or(|(old, _)| better(cost, *old)) {
                best = Some((cost, found));
            }
        }
        if let Some((_, mut found)) = best {
            // Forget a carry that nothing calls.
            let last = found.last()?;
            if found.len() == n + 2 && !last.1.any(&|e| matches!(e, Call(o, _) if *o == n)) {
                found.remove(n);
            }
            return Some(found);
        }
    }
    None
}

/// An operation and what a caller has to respect.
pub struct Spec {
    pub head: FunctionDef,
    /// What a refusal calls it.
    pub label: String,
    pub op: Op,
    /// Polynomials that no input makes negative.
    pub room: Vec<Poly>,
}

struct Emitter<'a> {
    number: &'a Number,
    plans: &'a [(Op, Code)],
    op: &'a Op,
    label: &'a str,
}

type Heads = [(usize, Core)];

impl Emitter<'_> {
    // An input: a type, or a place in a repetition.
    fn input(&self, i: usize) -> Core {
        let params = &self.op.params;
        let ty = &params[i].ty;
        let same = |all: &[Param]| all.iter().filter(|p| p.ty == *ty).count();
        match same(params) {
            1 => var(ty),
            _ => var(ty).part(&same(&params[..=i]).to_string()),
        }
    }

    fn expr(&self, e: &Expr, heads: &Heads) -> Core {
        let say = |e: &Expr| self.expr(e, heads);
        match e {
            Int(n) => int(*n as i64),
            Truth(true) => make("True", []),
            Truth(false) => make("False", []),
            Nil => make("List", []),
            Param(i) => self.input(*i),
            Head(i) => heads.iter().find(|(j, _)| i == j).unwrap().1.clone(),
            Tail(i) if self.number.front => self.input(*i).by("Skip", 1),
            Tail(i) => {
                let last = self.input(*i).to("Length");
                self.input(*i).with("Take", [last.by("Difference", 1)])
            }
            Cons(a, b) if self.number.front => make("List", [say(a)]).with("Joined", [say(b)]),
            Cons(a, b) => say(b).with("Append", [say(a)]),
            Math(op, a, b) => say(a).with(&format!("{op:?}"), [say(b)]),
            Below(a, n) => say(a).by("Lt", *n as i64),
            Call(o, args) => {
                let op = &self.plans[*o].0;
                // A command takes its value first, then its message.
                if let Some(at) = op.params.iter().position(|p| p.ty == op.name) {
                    return say(&args[at]).with(&op.params[1 - at].ty, [say(&args[1 - at])]);
                }
                let args = args.iter().zip(&op.params).map(|(e, p)| {
                    let bare = matches!(e, Param(i) if self.op.params[*i].ty == p.ty);
                    match bare || p.ty == "Int" {
                        true => say(e),
                        false => say(e).to(&p.ty),
                    }
                });
                let mut args = args.collect::<Vec<_>>();
                args.remove(0).with(&op.name, args)
            }
            Power(..) => unreachable!("no primitive computes a power"),
        }
    }

    fn code(&self, code: &Code, heads: &Heads, extra: &mut Vec<String>) -> Core {
        match code {
            Leaf(e, _) => {
                let value = self.expr(e, heads);
                let tagged = match e {
                    Call(o, _) => self.plans[*o].0.name == self.op.name,
                    Param(i) => self.op.params[*i].ty == self.op.name,
                    _ => self.op.negative,
                };
                match tagged {
                    true => value,
                    false => value.to(&self.op.name),
                }
            }
            Test(e, a, b) => {
                let (a, b) = (self.code(a, heads, extra), self.code(b, heads, extra));
                self.expr(e, heads).choosing(a, b)
            }
            Split(i, a, b) => {
                let list = self.input(*i);
                let look = match self.number.front {
                    true => list.to("First"),
                    false => list.clone().with("At", [list.to("Length")]),
                };
                let mut heads = heads.to_vec();
                // The pattern binds a digit as Int. Keep the previous one
                // under another name.
                let needed = |j: usize| b.any(&|e| *e == Head(j));
                let bound = |(j, name): &&mut (usize, Core)| *name == var("Int") && needed(*j);
                let kept = heads.iter_mut().find(bound).map(|(_, name)| {
                    let n = extra.len() + 1;
                    let n = if n == 1 { String::new() } else { n.to_string() };
                    let fresh = format!("{}Digit{n}", self.label);
                    extra.push(fresh.clone());
                    *name = var(&fresh);
                    fresh
                });
                let none = self.code(a, &heads, extra);
                heads.push((*i, var("Int")));
                let some = self.code(b, &heads, extra);
                let out = look.holding(ty("Int"), none, some);
                match kept {
                    Some(name) => var("Int").to(&name).told(vec![arm(ty(&name), out)]),
                    None => out,
                }
            }
        }
    }
}

/// The passages that `specs` ask for, on the lists of digits `carrier`.
pub fn derive(number: &Number, carrier: &str, specs: Vec<Spec>) -> Result<Vec<Item>, String> {
    let mut pending = vec![];
    for spec in specs {
        let op = std::slice::from_ref(&spec.op);
        if !op[0].negative {
            let solver = Solver::new(number, op, Measure::Length);
            let above = |room: &Poly| {
                let left = plus(&op[0].law, room, -1);
                solver.bounds(&Known::default(), &left).0 >= 0
            };
            if !(spec.room.iter().chain([&Poly::new()])).any(above) {
                return Err(format!(
                    "{}: the result can be negative, give the domain",
                    spec.label
                ));
            }
        }
        // The message names the operation when the output is the carrier.
        let op = &op[0];
        let other = op.params.iter().find(|p| p.ty != op.name);
        let name = match other {
            Some(p) if op.name == carrier => p.ty.clone(),
            _ => op.name.clone(),
        };
        pending.push((spec, name));
    }
    // Search order: an operation on one value may serve the others.
    pending
        .sort_by_key(|(Spec { op, .. }, _)| (op.law.len(), op.params.len(), powers(&op.law).len()));
    let mut plans = Plans::new();
    let mut heads = vec![];
    while !pending.is_empty() {
        let before = pending.len();
        let mut stuck = vec![];
        for (spec, name) in pending {
            let Some(found) = solve(number, &plans, &spec.op, &name) else {
                stuck.push((spec, name));
                continue;
            };
            plans = found;
            heads.resize_with(plans.len() - 1, || None);
            heads.push(Some((spec.head, name)));
        }
        if stuck.len() == before {
            return Err(format!(
                "{}: no derivation within the search bounds",
                stuck[0].0.label
            ));
        }
        pending = stuck;
    }
    let mut out = vec![];
    for ((op, code), head) in plans.iter().zip(&heads) {
        let mut extra = vec![];
        let emitter = Emitter {
            number,
            plans: &plans,
            op,
            label: head.as_ref().map_or(&op.name, |(_, name)| name),
        };
        let body = emitter.code(code, &[], &mut extra);
        out.extend(extra.iter().map(|name| named(name, ty("Int"))));
        if let Some((head, _)) = head {
            out.push(bodied(head, body));
            continue;
        }
        let asked = op.name.trim_end_matches("Carried");
        out.push(named(
            &op.name,
            ty(if op.negative { asked } else { carrier }),
        ));
        out.push(named(&op.params[0].ty, ty("Int")));
        let same = op.params.chunk_by(|a, b| a.ty == b.ty);
        let inputs = same.map(|all| crate::made::times(ty(&all[0].ty), all.len()));
        out.push(passage(inputs.collect(), ty(&op.name), body));
    }
    Ok(out)
}
