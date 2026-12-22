//! Lists that write a number, one digit at an end and the rest at the
//! other. An operation is a polynomial over the values of its inputs.
//! A digit is what remains of the polynomial modulo the base. What is
//! left over must be the polynomial of a smaller call, or it asks for an
//! operation with one more input, the carry. Values are never bounded.
//! Every step is an identity between polynomials, every integer stays in
//! the range computed for it, and induction is on the length of a list
//! or on an integer that decreases to zero.
use super::view::Spec;
use std::cell::RefCell;
use std::collections::BTreeMap;

type Range = (i128, i128);
const INF: i128 = 1 << 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Arith {
    Sum,
    Difference,
    Product,
    Quotient,
    Remainder,
}
use Arith::*;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Expr {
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

// A sum of products of atoms, with their coefficients.
type Poly = BTreeMap<Vec<Expr>, i128>;

fn add(p: &mut Poly, atoms: Vec<Expr>, n: i128) {
    let sum = p.get(&atoms).copied().unwrap_or(0) + n;
    if sum == 0 {
        p.remove(&atoms);
    } else {
        p.insert(atoms, sum);
    }
}

fn atom(e: Expr) -> Poly {
    match e {
        Int(0) => Poly::new(),
        Int(n) => Poly::from([(vec![], n)]),
        e => Poly::from([(vec![e], 1)]),
    }
}

fn plus(a: &Poly, b: &Poly, times: i128) -> Poly {
    let mut out = a.clone();
    for (atoms, n) in b {
        add(&mut out, atoms.clone(), n * times);
    }
    out
}

// Replace every atom by a polynomial.
fn replace(p: &Poly, f: &impl Fn(&Expr) -> Poly) -> Poly {
    let mut out = Poly::new();
    for (atoms, n) in p {
        let mut term = atom(Int(*n));
        for a in atoms {
            let image = f(a);
            let mut next = Poly::new();
            for (x, m) in &term {
                for (y, k) in &image {
                    let mut xy = [x.as_slice(), y].concat();
                    xy.sort();
                    add(&mut next, xy, m * k);
                }
            }
            term = next;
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
struct Param {
    ty: String,
    list: bool,
    range: Range,
}

// The value of the output, or whether that value is negative.
#[derive(Clone, Debug)]
struct Op {
    name: String,
    params: Vec<Param>,
    law: Poly,
    negative: bool,
}

#[derive(Clone, Debug)]
enum Code {
    // With the ranges of the first input of its self calls.
    Leaf(Expr, Vec<Range>),
    Split(usize, Box<Code>, Box<Code>),
    Test(Expr, Box<Code>, Box<Code>),
}
use Code::*;

struct Number {
    base: i128,
    digit: Range,
    // Whether the digit of weight one comes first in the list.
    front: bool,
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
            Head(_) => self.number.digit,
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

    // The least powers divisible by the base of the number, and by one.
    fn steps(&self, base: i128) -> Vec<i128> {
        let mut out = vec![1];
        let whole = (1..64).find(|n| {
            let power = base.checked_pow(*n as u32);
            power.is_some_and(|p| p % self.number.base == 0)
        });
        out.extend(whole.filter(|n| *n > 1));
        out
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
                    let own = digits.iter().all(|d| (0..=self.number.digit.1).contains(d));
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

impl Number {
    fn parse(
        view: &[(&str, &str)],
        carrier: &str,
    ) -> Result<(Number, Vec<(String, Range)>), String> {
        let mut ranges = vec![];
        let mut open = None;
        let mut empty = false;
        for (lhs, rhs) in view {
            if rhs.contains("..") {
                ranges.push((lhs.to_string(), interval(rhs)?));
            } else if (*lhs, *rhs) == ("[]", "0") && !empty {
                empty = true;
            } else {
                let front = *lhs == format!("[Int] ++ {carrier}");
                if (!front && *lhs != format!("{carrier} ++ [Int]")) || open.is_some() {
                    return Err(format!("unknown or duplicate equation {lhs}"));
                }
                let base = rhs
                    .strip_prefix("Int + ")
                    .and_then(|s| s.strip_suffix(&format!(" * {carrier}")))
                    .and_then(|s| s.parse::<i128>().ok())
                    .filter(|b| (2..=1 << 32).contains(b))
                    .ok_or("expected Int + base * rest")?;
                open = Some((base, front));
            }
        }
        let (base, front) = open
            .filter(|_| empty)
            .ok_or("missing the value of a list")?;
        let digit = ranges.iter().find(|(name, _)| name == "Int");
        let digit = digit.ok_or("missing the range of a digit")?.1;
        if digit.0 != 0 || digit.1 < base - 1 {
            return Err("the digits must be 0 to the base, excluded".into());
        }
        Ok((Number { base, digit, front }, ranges))
    }
}

fn interval(source: &str) -> Result<Range, String> {
    let (lo, hi) = source.split_once("..").ok_or("expected a range")?;
    let end = |s: &str, default| match s {
        "" => Ok(default),
        s => s.parse().map_err(|_| format!("invalid range {source}")),
    };
    Ok((end(lo, i64::MIN.into())?, end(hi, i64::MAX.into())?))
}

fn law(source: &str, params: &[String]) -> Result<Poly, String> {
    let index = |name: &str| {
        let at = params.iter().position(|text| text == name);
        at.ok_or_else(|| format!("unknown value {name}"))
    };
    let mut out = Poly::new();
    for term in source.replace(" - ", " + -").split(" + ") {
        let (term, mut n) = match term.strip_prefix('-') {
            Some(term) => (term, -1),
            None => (term, 1),
        };
        let mut atoms = vec![];
        for factor in term.split(" * ") {
            if let Ok(k) = factor.parse::<i128>() {
                n *= k;
            } else if let Some((base, e)) = factor.split_once('^') {
                let base = base.parse::<i128>().ok().filter(|b| *b > 1);
                let base = base.ok_or("expected the power of an integer")?;
                atoms.push(Power(base, Box::new(Param(index(e)?))));
            } else {
                atoms.push(Param(index(factor)?));
            }
        }
        atoms.sort();
        add(&mut out, atoms, n);
    }
    Ok(out)
}

struct Emitter<'a> {
    number: &'a Number,
    plans: &'a [(Op, Code)],
    op: &'a Op,
    label: &'a str,
    names: Vec<String>,
}

// One name per input: a type, or a place in a repetition.
fn names(params: &[Param]) -> Vec<String> {
    let name = |(i, p): (usize, &Param)| {
        let same = params.iter().filter(|q| q.ty == p.ty).count();
        let at = params[..=i].iter().filter(|q| q.ty == p.ty).count();
        match same {
            1 => p.ty.clone(),
            _ => format!("{}.{at}", p.ty),
        }
    };
    params.iter().enumerate().map(name).collect()
}

impl Emitter<'_> {
    fn expr(&self, e: &Expr, heads: &[(usize, String)]) -> String {
        let end = |i: &usize| {
            let list = &self.names[*i];
            if self.number.front {
                format!("{list} -> Skip(1)")
            } else {
                format!("{list} -> Take({list} -> Length -> Difference(1))")
            }
        };
        match e {
            Int(n) => n.to_string(),
            Truth(true) => "True()".into(),
            Truth(false) => "False()".into(),
            Nil => "List()".into(),
            Param(i) => self.names[*i].clone(),
            Head(i) => heads.iter().find(|(j, _)| i == j).unwrap().1.clone(),
            Tail(i) => end(i),
            Cons(a, b) => {
                let (a, b) = (self.expr(a, heads), self.expr(b, heads));
                if self.number.front {
                    format!("List({a}) -> Joined({b})")
                } else {
                    format!("{b} -> Append({a})")
                }
            }
            Math(op, a, b) => {
                format!("{} -> {op:?}({})", self.expr(a, heads), self.expr(b, heads))
            }
            Below(a, n) => format!("{} -> Lt({n})", self.expr(a, heads)),
            Call(o, args) => {
                let op = &self.plans[*o].0;
                // A command takes its value first, then its message.
                if let Some(at) = op.params.iter().position(|p| p.ty == op.name) {
                    let (value, message) = (&args[at], &args[1 - at]);
                    let (value, message) = (self.expr(value, heads), self.expr(message, heads));
                    return format!("{value} -> {}({message})", op.params[1 - at].ty);
                }
                let args = args.iter().zip(&op.params).map(|(e, p)| {
                    let bare = matches!(e, Param(i) if self.op.params[*i].ty == p.ty);
                    let text = self.expr(e, heads);
                    if bare || p.ty == "Int" {
                        text
                    } else {
                        format!("{text} -> {}", p.ty)
                    }
                });
                let args = args.collect::<Vec<_>>();
                if args.len() == 1 {
                    return format!("{} -> {}", args[0], op.name);
                }
                format!("{} -> {}({})", args[0], op.name, args[1..].join(" * "))
            }
            Power(..) => unreachable!("no primitive computes a power"),
        }
    }

    fn code(&self, code: &Code, heads: &[(usize, String)], extra: &mut Vec<String>) -> String {
        match code {
            Leaf(e, _) => {
                let text = self.expr(e, heads);
                let tagged = match e {
                    Call(o, _) => self.plans[*o].0.name == self.op.name,
                    Param(i) => self.op.params[*i].ty == self.op.name,
                    _ => false,
                };
                if tagged || self.op.negative {
                    text
                } else {
                    format!("{text} -> {}", self.op.name)
                }
            }
            Test(e, a, b) => format!(
                "{} -> (\n* False {{ {} }}\n* True {{ {} }}\n)",
                self.expr(e, heads),
                self.code(a, heads, extra),
                self.code(b, heads, extra)
            ),
            Split(i, a, b) => {
                let list = &self.names[*i];
                let look = if self.number.front {
                    format!("{list} -> First")
                } else {
                    format!("{list} -> At({list} -> Length)")
                };
                let mut heads = heads.to_vec();
                // The pattern binds a digit as Int. Keep the previous one
                // under another name.
                let needed = |j: usize| b.any(&|e| *e == Head(j));
                let kept = heads
                    .iter_mut()
                    .find(|(j, name)| name == "Int" && needed(*j));
                let kept = kept.map(|(_, name)| {
                    let n = extra.len() + 1;
                    let n = if n == 1 { String::new() } else { n.to_string() };
                    let fresh = format!("{}Digit{n}", self.label);
                    extra.push(fresh.clone());
                    *name = fresh.clone();
                    fresh
                });
                let none = self.code(a, &heads, extra);
                heads.push((*i, "Int".into()));
                let some = self.code(b, &heads, extra);
                let out = format!("{look} -> (\n* None {{ {none} }}\n* Some<Int> {{ {some} }}\n)");
                match kept {
                    Some(name) => format!("Int -> {name} -> (\n* {name} {{ {out} }}\n)"),
                    None => out,
                }
            }
        }
    }
}

pub(super) fn derive(
    defs: &BTreeMap<&str, &str>,
    carrier: &str,
    view: &[(&str, &str)],
    specs: &[Spec],
) -> Result<Vec<String>, String> {
    let (number, ranges) = Number::parse(view, carrier)?;
    let list = |ty: &str| ty == carrier || defs.get(ty) == Some(&carrier);
    let mut pending = vec![];
    for (head, input, output, laws) in specs {
        let params = input.split(" * ").flat_map(|ty| {
            let (ty, n) = ty.split_once('^').unwrap_or((ty, "1"));
            let range = ranges.iter().find(|(name, _)| name == ty);
            let whole = (i64::MIN.into(), i64::MAX.into());
            let param = Param {
                ty: ty.into(),
                list: list(ty),
                range: match range {
                    _ if list(ty) => (0, INF),
                    Some((_, range)) if ty != "Int" => *range,
                    _ => whole,
                },
            };
            vec![param; n.parse().unwrap_or(0)]
        });
        let mut params = params.collect::<Vec<_>>();
        let texts = names(&params);
        let context = |e: String| format!("{head}: {e}");
        let Some((("F", source), domain)) = laws.split_first() else {
            return Err(context("expected F first".into()));
        };
        let value = |source: &str| law(source, &texts).map_err(context);
        // What the domain of the operation leaves above zero.
        let mut room = vec![Poly::new()];
        for (name, range) in domain {
            let at = texts.iter().position(|text| text == name);
            let at = at.ok_or_else(|| context(format!("unknown value {name}")))?;
            match range.split_once("..") {
                Some(("0", most)) if texts.iter().any(|text| text == most) => {
                    room.push(plus(&value(most)?, &value(name)?, -1));
                }
                _ if params[at].list => return Err(context(format!("invalid range {range}"))),
                _ => params[at].range = interval(range).map_err(context)?,
            }
        }
        let parts = source.split(" < ").collect::<Vec<_>>();
        let (value, negative) = match parts[1..] {
            [] if list(output) => (value(source)?, false),
            [right] if defs.get(output) == Some(&"Bool") => {
                (plus(&value(parts[0])?, &value(right)?, -1), true)
            }
            _ => return Err(context("expected a number or a comparison".into())),
        };
        let other = params.iter().find(|p| p.ty != *output);
        // The message names the operation when the output is the carrier.
        let name = match other {
            Some(p) if *output == carrier => p.ty.clone(),
            _ => output.to_string(),
        };
        let op = Op {
            name: output.to_string(),
            params,
            law: value,
            negative,
        };
        if !negative {
            let op = [op.clone()];
            let solver = Solver::new(&number, &op, Measure::Length);
            let above = |room| {
                let left = plus(&op[0].law, room, -1);
                solver.bounds(&Known::default(), &left).0 >= 0
            };
            if !room.iter().any(above) {
                return Err(context(
                    "the result can be negative, give the domain".into(),
                ));
            }
        }
        pending.push((*head, name, op));
    }
    // Search order: an operation on one value may serve the others.
    pending.sort_by_key(|(_, _, op)| (op.law.len(), op.params.len()));
    let mut plans = Plans::new();
    let mut heads = vec![];
    while !pending.is_empty() {
        let before = pending.len();
        let mut stuck = vec![];
        for (head, name, op) in pending {
            let Some(found) = solve(&number, &plans, &op, &name) else {
                stuck.push((head, name, op));
                continue;
            };
            plans = found;
            heads.resize(plans.len() - 1, None);
            heads.push(Some((head, name)));
        }
        if stuck.len() == before {
            return Err(format!(
                "{}: no derivation within the search bounds",
                stuck[0].0
            ));
        }
        pending = stuck;
    }
    let mut out = vec![];
    for ((op, code), head) in plans.iter().zip(&heads) {
        let mut extra = vec![];
        let emitter = Emitter {
            number: &number,
            plans: &plans,
            op,
            label: head.as_ref().map_or(&op.name, |(_, name)| name),
            names: names(&op.params),
        };
        let body = emitter.code(code, &[], &mut extra);
        let head = head.as_ref().map_or_else(
            || {
                let asked = op.name.trim_end_matches("Carried");
                let root = if op.negative { asked } else { carrier };
                out.push(format!("{} = {root}\n\n", op.name));
                out.push(format!("{} = Int\n\n", op.params[0].ty));
                let tys = op.params.iter().map(|p| p.ty.clone()).collect::<Vec<_>>();
                let mut inputs: Vec<(String, usize)> = vec![];
                for ty in tys {
                    match inputs.last_mut() {
                        Some((last, n)) if *last == ty => *n += 1,
                        _ => inputs.push((ty, 1)),
                    }
                }
                let inputs = inputs.into_iter().map(|(ty, n)| match n {
                    1 => ty,
                    n => format!("{ty}^{n}"),
                });
                let inputs = inputs.collect::<Vec<_>>().join(" * ");
                format!("{inputs} => {}", op.name)
            },
            |(head, _)| head.to_string(),
        );
        out.extend(extra.iter().map(|name| format!("{name} = Int\n\n")));
        out.push(format!("{head} {{\n{body}\n}}\n\n"));
    }
    Ok(out)
}
