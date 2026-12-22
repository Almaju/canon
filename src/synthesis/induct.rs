//! Synthesis by structural induction. A datatype is known only by its
//! variants and by the word each variant denotes. Operations are known
//! only by their laws on words. Nothing here names a map, a set, a
//! rotation or a traversal.
//!
//! A row stands for a class of inputs. Its words are made of exposed
//! entries and opaque nonempty blocks, so an equation between two such
//! words holds for every way of filling the blocks. Opening a field
//! replaces a block by all the ways of cutting it. Terms are built from
//! the constructors, the operations already derived and calls to the
//! unknown itself, whose law holds by induction on smaller arguments.
use super::view::{
    glue, plain, stem, Factor, Item, Law, Letter, Op, Rhs, Same, Types, Val, BACK, FAR, FRONT,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

type Mask = Vec<u64>;

// Bounds on the measure of a value. The word and the measure are kept
// apart: rows that differ only in sizes share one evaluation of words.
pub(super) type Size = (i32, i32);
const UNDEFINED: Size = (FAR, -FAR);

fn full(n: usize) -> Mask {
    mask(n, |_| true)
}

fn mask(n: usize, f: impl Fn(usize) -> bool) -> Mask {
    let mut m = vec![0; n.div_ceil(64)];
    for i in (0..n).filter(|&i| f(i)) {
        m[i / 64] |= 1 << (i % 64);
    }
    m
}

fn has(m: &Mask, i: usize) -> bool {
    m[i / 64] >> (i % 64) & 1 == 1
}

fn within(a: &Mask, b: &Mask) -> bool {
    a.iter().zip(b).all(|(a, b)| a & !b == 0)
}

fn both(a: &Mask, b: &Mask) -> Mask {
    a.iter().zip(b).map(|(a, b)| a & b).collect()
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Row {
    letters: Vec<Letter>,
    query: Option<usize>,
    args: Vec<Val>,
    env: Vec<Val>,
    from: usize,
}

const STEP: i64 = 1 << 40;

impl Row {
    fn replace(&mut self, block: usize, with: &[Item]) {
        for v in self.args.iter_mut().chain(&mut self.env) {
            v.replace(block, with);
        }
    }

    // Forget how the row was reached: number the letters by appearance
    // and keep only their relative order.
    fn normalize(&mut self) {
        let mut names = HashMap::new();
        let mut letters = Vec::new();
        let mut rename = |id: &mut usize| {
            let new = names.entry(plain(*id)).or_insert_with(|| {
                letters.push(self.letters[plain(*id)]);
                letters.len() - 1
            });
            *id = *new | *id & (FRONT | BACK);
        };
        let values = self.args.iter_mut().chain(&mut self.env);
        values.for_each(|v| v.letters(&mut rename));
        self.query.iter_mut().for_each(rename);
        let ranks = letters.iter().map(|l| l.rank).collect::<BTreeSet<_>>();
        for l in &mut letters {
            l.rank = STEP * (1 + ranks.range(..l.rank).count() as i64);
            l.span = STEP / 4;
        }
        self.letters = letters;
    }

    fn letter(&mut self, like: usize, shift: i64, same: Same) -> usize {
        let old = self.letters[like];
        self.letters.push(Letter {
            rank: old.rank + shift * old.span / 4,
            span: old.span / 16,
            same,
        });
        self.letters.len() - 1
    }
}

#[derive(Clone)]
struct Var {
    text: String,
    ty: String,
    // The record this field was projected from.
    of: Option<usize>,
    // Whether it is an input, or a proper part of one.
    part: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Fun {
    Var(usize),
    Lit(String),
    Op(usize),
    Call,
    Make(String),
    Some,
    One,
    Join,
    Sum,
}

enum Sizing<'a> {
    Step(&'a str, Vec<usize>),
    Learned(Vec<usize>),
    Number(i32),
    Word,
}

#[derive(Debug)]
pub(super) struct Term {
    pub fun: Fun,
    pub args: Vec<Rc<Term>>,
    pub ty: String,
    pub cost: usize,
}

#[derive(Clone, Debug)]
pub(super) enum Probe {
    // Field, and for each variant its name and the number of new variables.
    Open(usize),
    Bind(Rc<Term>),
    Order(usize, usize),
    Same(usize, usize),
    Above(usize, Option<usize>, i32),
}

#[derive(Clone, Debug)]
pub(super) enum Plan {
    // No input leads here. Canon still wants a value.
    Never,
    Done(Rc<Term>),
    Inspect(Probe, Vec<(String, usize, Plan)>),
}

impl Plan {
    pub fn operations(&self) -> Vec<usize> {
        let mut out = BTreeSet::new();
        self.calls(&mut out);
        let op = |f| match f {
            Fun::Op(i) => Some(i),
            _ => None,
        };
        out.into_iter().filter_map(op).collect()
    }

    fn calls(&self, out: &mut BTreeSet<Fun>) {
        fn term(t: &Term, out: &mut BTreeSet<Fun>) {
            if matches!(t.fun, Fun::Call | Fun::Op(_)) {
                out.insert(t.fun.clone());
            }
            t.args.iter().for_each(|t| term(t, out));
        }
        match self {
            Plan::Never => {}
            Plan::Done(t) => term(t, out),
            Plan::Inspect(probe, arms) => {
                if let Probe::Bind(t) = probe {
                    term(t, out);
                }
                arms.iter().for_each(|(_, _, p)| p.calls(out));
            }
        }
    }

    fn uses(&self, out: &mut BTreeSet<usize>) {
        fn term(t: &Term, out: &mut BTreeSet<usize>) {
            if let Fun::Var(i) = t.fun {
                out.insert(i);
            }
            t.args.iter().for_each(|t| term(t, out));
        }
        match self {
            Plan::Never => {}
            Plan::Done(t) => term(t, out),
            Plan::Inspect(probe, arms) => {
                match probe {
                    Probe::Open(i) => {
                        out.insert(*i);
                    }
                    Probe::Bind(t) => term(t, out),
                    Probe::Order(a, b) | Probe::Same(a, b) => out.extend([*a, *b]),
                    Probe::Above(a, b, _) => out.extend([*a].into_iter().chain(*b)),
                }
                arms.iter().for_each(|(_, _, p)| p.uses(out));
            }
        }
    }
}

// An outcome and the scope it leads to.
type Arm = (String, usize);

struct Scope {
    vars: Vec<Var>,
    rows: Vec<Row>,
    opened: BTreeSet<usize>,
    depth: usize,
    // Every candidate with the rows on which it meets the goal.
    good: Vec<(Rc<Term>, Mask)>,
    tests: Vec<(Probe, Vec<(String, Mask)>)>,
    next: Vec<(Probe, Mask, Vec<Arm>)>,
}

type Memo = HashMap<(usize, Mask, usize), Option<(usize, usize, Plan)>>;

// How a call to the unknown is known to be smaller. Either it receives
// fewer entries, or no more of them and a proper part of an input. Or
// its two collections are closer in size.
#[derive(Clone, Copy, PartialEq)]
enum Measure {
    Entries,
    Gap,
}

pub(super) struct Solver<'a> {
    pub types: &'a Types,
    pub ops: &'a [Op],
    op: &'a Op,
    measure: Measure,
    // Height of a result above its tallest argument, by the distance
    // between the arguments. Learned on closer arguments first.
    lifts: Vec<(i32, i32)>,
    nesting: usize,
    barred: &'a BTreeSet<usize>,
    scopes: Vec<Scope>,
}

const OPENINGS: usize = 2;

/// A plan, its text, and what it adds to the size of its tallest input
/// by the distance between the two.
pub(super) type Found = Option<(Plan, Vec<String>, Vec<Size>)>;

/// Look for a plan, smaller search spaces first. If some operations are
/// barred, the unknown may not call itself either.
pub(super) fn solve(
    types: &Types,
    ops: &[Op],
    op: &Op,
    barred: &BTreeSet<usize>,
    works: impl Fn(&Plan, &[Size]) -> bool,
) -> Result<Found, String> {
    let new = |measure, lifts, nesting| Solver {
        types,
        ops,
        op,
        barred,
        measure,
        lifts,
        nesting,
        scopes: vec![],
    };
    let rows = initial(types, op)?;
    let apart = op.carriers(types) == 2 && barred.is_empty();
    for nesting in [Some(1), None, Some(2), Some(3)] {
        let found = match (nesting, types.gap) {
            (Some(nesting), _) => {
                let mut s = new(Measure::Entries, vec![], nesting);
                let plan = s.run(rows.clone(), 3);
                plan.and_then(|plan| s.emit(plan))
            }
            (None, Some(gap)) if apart => closer(&rows, gap, new),
            _ => None,
        };
        // The symbolic sizes are bounded. A plan that only works below
        // the bound falls on a real collection.
        if let Some(found) = found.filter(|(plan, _, lift)| works(plan, lift)) {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// Look for a plan that leaves the work to other operations. Only worth
/// it when every step of the recursion pays for another one. A query has
/// to be compared on the way down, which nothing else does.
pub(super) fn delegate(
    types: &Types,
    ops: &[Op],
    plans: &[Plan],
    at: usize,
    works: impl Fn(&Plan, &[Size]) -> bool,
) -> Result<Found, String> {
    let calls = |plan: &Plan| {
        let mut out = BTreeSet::new();
        plan.calls(&mut out);
        out
    };
    let recurs = |plan: &Plan| calls(plan).contains(&Fun::Call);
    let nested = |f: &Fun| matches!(f, Fun::Op(i) if recurs(&plans[*i]));
    if ops[at].query() || !recurs(&plans[at]) || !calls(&plans[at]).iter().any(nested) {
        return Ok(None);
    }
    // Nothing that already rests on this operation may serve it.
    let mut barred = BTreeSet::from([at]);
    loop {
        let rests = |i: &usize| {
            barred
                .iter()
                .any(|b| calls(&plans[*i]).contains(&Fun::Op(*b)))
        };
        let more = (0..ops.len()).filter(|i| !barred.contains(i) && rests(i));
        let more = more.collect::<Vec<_>>();
        if more.is_empty() {
            break;
        }
        barred.extend(more);
    }
    solve(types, ops, &ops[at], &barred, works)
}

// Induct on the distance between the arguments. Learn the bounds one
// distance at a time until they settle, then ask for a single plan that
// meets them at every distance.
fn closer<'a>(
    all: &[Row],
    gap: i32,
    new: impl Fn(Measure, Vec<Size>, usize) -> Solver<'a>,
) -> Found {
    let far = all.iter().map(|r| distance(&r.args)).max().unwrap_or(0) as usize;
    let mut lifts: Vec<Size> = vec![];
    while lifts.len() <= far {
        let d = lifts.len() as i32;
        let mut s = new(Measure::Gap, lifts.clone(), 2);
        let near = all.iter().filter(|r| distance(&r.args) == d);
        let plan = s.run(near.cloned().collect(), 7)?;
        lifts.push(s.lift(&plan, d));
        if let [.., a, b, c] = lifts[..] {
            if a == b && b == c && d > gap {
                lifts.resize(far + 1, c);
            }
        }
    }
    let mut s = new(Measure::Gap, lifts, 2);
    let plan = s.run(all.to_vec(), 7)?;
    s.emit(plan)
}

fn heights(v: &Val) -> Option<(i32, i32)> {
    match v {
        Val::Word(_, h) => *h,
        _ => None,
    }
}

fn distance(args: &[Val]) -> i32 {
    spread(&args.iter().filter_map(heights).collect::<Vec<_>>())
}

fn size(v: &Val) -> Size {
    match v {
        Val::Word(_, Some(h)) => *h,
        Val::Num(lo, hi, _) => (*lo, *hi),
        _ => (0, 0),
    }
}

fn erased(v: &Val) -> Val {
    match v {
        Val::Word(w, _) => Val::Word(w.clone(), None),
        Val::Record(fields) => Val::Record(fields.iter().map(erased).collect()),
        // A cached measure. Counts of a fold are never held in a row.
        Val::Num(..) => Val::Num(-1, -1, vec![]),
        v => v.clone(),
    }
}

// The largest distance between two trees.
fn spread(sizes: &[Size]) -> i32 {
    match sizes {
        [a, b] => (a.1 - b.0).max(b.1 - a.0),
        _ => 0,
    }
}

fn tallest(args: &[Val]) -> (i32, i32) {
    let h = args.iter().filter_map(heights);
    h.fold((0, 0), |m, h| (m.0.max(h.0), m.1.max(h.1)))
}

fn initial(types: &Types, op: &Op) -> Result<Vec<Row>, String> {
    let mut rows = vec![Row {
        letters: vec![],
        query: None,
        args: vec![],
        env: vec![],
        from: 0,
    }];
    let gap = types.gap.unwrap_or(0);
    let two = op.carriers(types) == 2;
    for ty in &op.inputs {
        let mut next = Vec::new();
        for row in rows {
            if types.is_carrier(ty) {
                let mut words = vec![vec![]];
                let open = types.variant(ty).is_some();
                let runs: &[&[Same]] = match (op.query(), op.ordered) {
                    (false, _) => &[&[Same::No]],
                    (_, true) => &[
                        &[Same::No],
                        &[Same::Yes],
                        &[Same::No, Same::No],
                        &[Same::No, Same::Yes],
                        &[Same::Yes, Same::No],
                        &[Same::No, Same::Yes, Same::No],
                    ],
                    _ => &[
                        &[Same::No],
                        &[Same::Yes],
                        &[Same::Yes, Same::Any],
                        &[Same::No, Same::Yes],
                        &[Same::No, Same::Yes, Same::Any],
                    ],
                };
                // A single run may still lie on either side of the query.
                for run in runs {
                    let mut some = vec![vec![]];
                    for &same in *run {
                        // An entry equal to the query stands alone.
                        let shapes = if same == Same::Yes {
                            &[true][..]
                        } else {
                            &[false][..]
                        };
                        some = some
                            .iter()
                            .flat_map(|w: &Vec<(bool, Same)>| {
                                let more = |one: &bool| [&w[..], &[(*one, same)]].concat();
                                shapes.iter().map(more)
                            })
                            .collect();
                    }
                    words.extend(some);
                }
                let top = if two { 3 * gap + 6 } else { 3 };
                for word in words {
                    if open && word.is_empty() {
                        continue;
                    }
                    let hs = if types.measure.is_none() {
                        vec![None]
                    } else if word.is_empty() {
                        vec![Some((0, 0))]
                    } else {
                        (1..=top).map(|h| Some((h, h))).collect()
                    };
                    for h in hs {
                        let mut row = row.clone();
                        let base = row.letters.len();
                        let items = word.iter().enumerate().map(|(i, &(one, _))| {
                            if one {
                                Item::One(vec![base + i; types.entry.len()])
                            } else {
                                Item::Many(base + i)
                            }
                        });
                        let value = Val::Word(items.collect(), h);
                        row.letters.extend(word.iter().map(|&(_, same)| Letter {
                            rank: 0,
                            span: 0,
                            same,
                        }));
                        row.args.push(value);
                        next.push(row);
                    }
                }
            } else {
                let mut row = row;
                let id = row.letters.len();
                row.letters.push(Letter {
                    rank: 0,
                    span: 0,
                    same: Same::Yes,
                });
                row.query.get_or_insert(id);
                let value = types.fresh(ty, id).ok_or(format!("opaque input {ty}"))?;
                row.args.push(value);
                next.push(row);
            }
        }
        rows = next;
    }
    if two && types.gap.is_some() {
        rows.retain(|r| {
            distance(&r.args) <= 2 * gap + 4 && {
                let h = r.args.iter().filter_map(heights);
                h.map(|h| h.0).min().unwrap_or(0) <= gap + 2
            }
        });
    }
    // A bare constructor is meant only for fields that fit together.
    if matches!(op.law, Law::Whole(Rhs::Make(_))) {
        let fits = |r: &Row| {
            op.law
                .apply(types, op, &r.args, &r.letters, r.query)
                .is_ok()
        };
        rows.retain(fits);
        if rows.is_empty() {
            return Err("the constructor accepts none of these fields".into());
        }
    }
    let mut out = Vec::new();
    for row in rows {
        // Lay the letters out in order. When two collections meet, the
        // only inputs in the domain are those whose image is ordered.
        let whole = matches!(op.law, Law::Whole(_));
        let word = if whole {
            match op
                .law
                .apply(types, op, &row.args, &row.letters, row.query)?
            {
                Val::Word(w, _) => w,
                _ => vec![],
            }
        } else {
            row.args.iter().find_map(Val::word).unwrap_or_default()
        };
        let mut seen = BTreeSet::new();
        let mut base = row.clone();
        let sort = types.sort.unwrap_or(0);
        let ids = word.iter().map(|item| match item {
            Item::One(atoms) => atoms[sort],
            Item::Many(id) => *id,
        });
        let ids = ids.collect::<Vec<_>>();
        for (i, &id) in ids.iter().enumerate() {
            if !seen.insert(id) {
                return Err("the image repeats an entry".into());
            }
            base.letters[id].rank = (i as i64 + 1) * STEP;
            base.letters[id].span = STEP / 4;
        }
        let Some(q) = row.query.filter(|_| op.query() && op.ordered) else {
            out.push(base);
            continue;
        };
        let hit = ids.iter().find(|&&id| row.letters[id].same == Same::Yes);
        let slots = match hit {
            Some(&id) => vec![base.letters[id].rank],
            // With no equal entry, two runs mean one on each side.
            None if ids.is_empty() => vec![STEP],
            None => (0..=ids.len() as i64)
                .map(|i| i * STEP + STEP / 2)
                .collect(),
        };
        for rank in slots {
            let mut row = base.clone();
            row.letters[q].rank = rank;
            out.push(row);
        }
    }
    // The laws must cover each input exactly once and stay in the type.
    for row in &out {
        let value = op
            .law
            .apply(types, op, &row.args, &row.letters, row.query)?;
        if !types.valid(&value, &row.letters) {
            return Err("the image breaks an invariant".into());
        }
    }
    Ok(out)
}

impl Solver<'_> {
    fn goal(&self, row: &Row) -> Val {
        self.op
            .law
            .apply(self.types, self.op, &row.args, &row.letters, row.query)
            .expect("checked on every input")
    }

    fn run(&mut self, rows: Vec<Row>, depth: usize) -> Option<Plan> {
        let mut vars = Vec::new();
        let mut rows = rows;
        for (i, ty) in self.op.inputs.iter().enumerate() {
            // An input that is itself a variant arrives already open.
            if self.types.variant(ty).is_some() {
                let mut open = Vec::new();
                for row in &rows {
                    for (tag, mut row, value) in self.cut(row, &row.args[i].clone()) {
                        if tag == stem(ty) {
                            row.env.push(value.unwrap());
                            open.push(row);
                        }
                    }
                }
                rows = open;
            } else {
                for row in &mut rows {
                    row.env.push(row.args[i].clone());
                }
            }
            vars.push(Var {
                text: stem(ty).into(),
                ty: ty.clone(),
                of: None,
                part: Some(false),
            });
            self.project(&mut vars, &mut rows);
        }
        let start = self.scope(vars, rows, BTreeSet::new(), 0);
        let all = full(self.scopes[start].rows.len());
        let mut memo = Memo::new();
        (0..=depth)
            .find_map(|d| self.decide(start, all.clone(), d, &mut memo))
            .map(|p| p.2)
    }

    // Expose the fields of the last variable, if it is a record.
    fn project(&self, vars: &mut Vec<Var>, rows: &mut [Row]) {
        let of = vars.len() - 1;
        let Some(fields) = self.types.fields(&vars[of].ty) else {
            return;
        };
        for (i, ty) in fields.iter().enumerate() {
            vars.push(Var {
                text: format!("{}.{}", vars[of].text, stem(ty)),
                ty: ty.clone(),
                of: Some(of),
                part: vars[of].part.map(|_| true),
            });
            for row in rows.iter_mut() {
                let Val::Record(values) = &row.env[of] else {
                    unreachable!("a record type holds records")
                };
                let value = values[i].clone();
                row.env.push(value);
            }
        }
    }

    // All ways a collection can be one of its variants. Each comes with
    // the sizes of the children that the invariant allows.
    fn cut(&self, row: &Row, value: &Val) -> Vec<(String, Row, Option<Val>)> {
        let Val::Word(word, h) = value else {
            return vec![];
        };
        let mut out = Vec::new();
        for (tag, factors) in &self.types.views {
            let Some(factors) = factors else {
                if word.is_empty() {
                    out.push((tag.clone(), row.clone(), None));
                }
                continue;
            };
            let mut partial = vec![(row.clone(), word.clone(), Vec::<Val>::new())];
            for (k, factor) in factors.iter().enumerate() {
                let last = k + 1 == factors.len();
                let mut next = Vec::new();
                for (row, rest, done) in partial {
                    if factor.is_none() {
                        next.extend(self.take(&row, &rest, &done));
                    } else if last {
                        let mut done = done;
                        done.push(Val::Word(rest, None));
                        next.push((row, vec![], done));
                    } else {
                        next.extend(self.split(&row, &rest, &done));
                    }
                }
                partial = next;
            }
            for (row, rest, parts) in partial {
                if !rest.is_empty() {
                    continue;
                }
                for value in self.types.assemble(tag, factors, &parts, *h) {
                    out.push((tag.clone(), row.clone(), Some(value)));
                }
            }
        }
        out
    }

    // Remove one entry from the front.
    fn take(&self, row: &Row, rest: &[Item], done: &[Val]) -> Vec<(Row, Vec<Item>, Vec<Val>)> {
        let mut out = Vec::new();
        match rest.first() {
            Some(Item::One(atoms)) => {
                let mut done = done.to_vec();
                done.push(Val::Entry(atoms.clone()));
                out.push((row.clone(), rest[1..].to_vec(), done));
            }
            Some(&Item::Many(block)) => {
                for (row, with) in self.pieces(row, block, false) {
                    let mut row = row;
                    let mut whole = Val::Word(rest.to_vec(), None);
                    whole.replace(block, &with);
                    row.replace(block, &with);
                    let mut done = done.to_vec();
                    done.iter_mut().for_each(|v| v.replace(block, &with));
                    let word = whole.word().unwrap();
                    out.extend(self.take(&row, &word, &done));
                }
            }
            None => {}
        }
        out
    }

    // Give a child any prefix, cutting inside a block if need be.
    fn split(&self, row: &Row, rest: &[Item], done: &[Val]) -> Vec<(Row, Vec<Item>, Vec<Val>)> {
        let mut out = Vec::new();
        for i in 0..=rest.len() {
            let mut done = done.to_vec();
            done.push(Val::Word(rest[..i].to_vec(), None));
            out.push((row.clone(), rest[i..].to_vec(), done));
        }
        for (i, item) in rest.iter().enumerate() {
            let Item::Many(block) = *item else { continue };
            for (mut row, with) in self.pieces(row, block, true) {
                let mut done = done.to_vec();
                done.iter_mut().for_each(|v| v.replace(block, &with));
                row.replace(block, &with);
                done.push(Val::Word([&rest[..i], &with[..1]].concat(), None));
                let tail = [&with[1..], &rest[i + 1..]].concat();
                out.push((row, tail, done));
            }
        }
        out
    }

    // Two nonempty pieces of a block, or its first entry and the rest.
    fn pieces(&self, row: &Row, block: usize, inner: bool) -> Vec<(Row, Vec<Item>)> {
        let mut out = Vec::new();
        let old = row.letters[block].same;
        if inner {
            let mut row = row.clone();
            let a = row.letter(block, -1, old);
            let b = row.letter(block, 1, old);
            out.push((row, vec![Item::Many(a), Item::Many(b)]));
            return out;
        }
        let sames = if old == Same::Any {
            vec![Same::No, Same::Yes]
        } else {
            vec![old]
        };
        for same in sames {
            for more in [false, true] {
                let mut row = row.clone();
                let a = row.letter(block, -1, same);
                let mut with = vec![Item::One(vec![a; self.types.entry.len()])];
                if more {
                    with.push(Item::Many(row.letter(block, 1, old)));
                }
                out.push((row, with));
            }
        }
        out
    }

    fn scope(
        &mut self,
        vars: Vec<Var>,
        mut rows: Vec<Row>,
        opened: BTreeSet<usize>,
        depth: usize,
    ) -> usize {
        rows.iter_mut().for_each(Row::normalize);
        let mut seen = HashSet::new();
        rows.retain(|r| seen.insert(r.clone()));
        let layouts = Layouts::new(&rows);
        let goals = layouts.reps.iter().map(|&r| match self.goal(&rows[r]) {
            v @ Val::Num(..) if !matches!(self.op.law, Law::Measure) => v,
            v => erased(&v),
        });
        let goals = goals.collect::<Vec<_>>();
        let all = self.terms(&vars, &rows, &layouts);
        let root = self.types.root(&self.op.output);
        let mut good = Vec::new();
        let mut next = Vec::new();
        for (i, var) in vars.iter().enumerate() {
            let fresh = self.types.is_open(&var.ty) && !opened.contains(&i);
            if fresh && opened.len() < OPENINGS {
                next.push((Probe::Open(i), full(rows.len()), vec![]));
            }
        }
        for (term, shape, sizes) in all.all {
            let (ty, words) = &all.shapes[shape];
            if *ty == root {
                let ok = mask(rows.len(), |r| {
                    let l = layouts.of[r];
                    let word = words[l].as_ref().is_some_and(|w| w.agrees(&goals[l]));
                    word && sizes[r] != UNDEFINED && self.meets(sizes[r], &rows[r])
                });
                if ok.iter().any(|w| *w != 0) {
                    good.push((term.clone(), ok));
                }
            }
            let record = self.types.fields(&term.ty).is_some();
            if record && depth < OPENINGS && !matches!(term.fun, Fun::Var(_)) {
                let known = mask(rows.len(), |r| sizes[r] != UNDEFINED);
                next.push((Probe::Bind(term), known, vec![]));
            }
        }
        good.sort_by_key(|(term, _)| term.cost);
        let tests = self.tests(&vars, &rows);
        self.scopes.push(Scope {
            vars,
            rows,
            opened,
            depth,
            good,
            tests,
            next,
        });
        self.scopes.len() - 1
    }

    // Beyond its word, a result may have to respect a learned bound.
    fn meets(&self, size: Size, row: &Row) -> bool {
        if matches!(self.op.law, Law::Measure) {
            return self.goal(row) == Val::Num(size.0, size.1, vec![]);
        }
        if self.measure == Measure::Entries {
            return true;
        }
        let top = tallest(&row.args).0;
        match self.lifts.get(distance(&row.args) as usize) {
            Some(&(a, b)) => top + a <= size.0 && size.1 <= top + b,
            // Never learn an unbounded result.
            None => size.1 < FAR,
        }
    }

    fn lift(&self, plan: &Plan, d: i32) -> (i32, i32) {
        let mut range = (FAR, -FAR);
        self.replay(0, plan, &full(self.scopes[0].rows.len()), &mut |row, v| {
            if distance(&row.args) == d {
                let (lo, hi) = heights(v).unwrap();
                let top = tallest(&row.args).0;
                range = (range.0.min(lo - top), range.1.max(hi - top));
            }
        });
        range
    }

    // Follow the plan on every row, from the values of its own terms.
    fn replay(&self, scope: usize, plan: &Plan, rows: &Mask, see: &mut impl FnMut(&Row, &Val)) {
        let s = &self.scopes[scope];
        match plan {
            Plan::Never => assert!(rows.iter().all(|w| *w == 0)),
            Plan::Done(term) => {
                for i in (0..s.rows.len()).filter(|&i| has(rows, i)) {
                    let value = self
                        .value(term, &s.rows[i])
                        .expect("a chosen term is defined");
                    assert!(
                        value.agrees(&self.goal(&s.rows[i]))
                            && self.meets(size(&value), &s.rows[i])
                    );
                    see(&s.rows[i], &value);
                }
            }
            Plan::Inspect(probe, arms) => {
                if let Some((_, masks)) = s.tests.iter().find(|(p, _)| same_probe(p, probe)) {
                    for ((_, m), (_, _, plan)) in masks.iter().zip(arms) {
                        self.replay(scope, plan, &both(m, rows), see);
                    }
                } else {
                    for (_, child, plan) in arms {
                        let c = &self.scopes[*child];
                        let m = mask(c.rows.len(), |i| has(rows, c.rows[i].from));
                        self.replay(*child, plan, &m, see);
                    }
                }
            }
        }
    }

    fn value(&self, term: &Term, row: &Row) -> Option<Val> {
        if let Fun::Var(i) = term.fun {
            return Some(row.env[i].clone());
        }
        let args = term.args.iter().map(|t| self.value(t, row));
        let args = args.collect::<Option<Vec<_>>>()?;
        let sizes = args.iter().map(size).collect::<Vec<_>>();
        let flat = args.iter().map(erased).collect::<Vec<_>>();
        let word = self.shape(&term.fun, &flat.iter().collect::<Vec<_>>(), row, true)?;
        if sizes.contains(&UNDEFINED) {
            return None;
        }
        let sizing = self.sizing(&term.fun);
        let size = self.size(&sizing, |i| sizes[i], &word, distance(&row.args));
        (size != UNDEFINED).then(|| match word {
            Val::Word(w, _) if self.types.measure.is_some() => Val::Word(w, Some(size)),
            Val::Num(-1, ..) => Val::Num(size.0, size.1, vec![]),
            v => v,
        })
    }

    // The denotation of a term from those of its parts, sizes aside.
    fn shape(&self, fun: &Fun, args: &[&Val], row: &Row, parts: bool) -> Option<Val> {
        let owned = |inputs: &[String]| {
            let all = inputs.iter().zip(args);
            all.map(|(ty, v)| self.types.whole(ty, v))
                .collect::<Vec<_>>()
        };
        let apply = |op: &Op, args: &[Val]| {
            let law = &op.law;
            law.apply(self.types, op, args, &row.letters, row.query)
                .ok()
        };
        let value = match fun {
            Fun::Var(i) => erased(&row.env[*i]),
            Fun::Lit(_) if matches!(self.op.law, Law::Measure) => Val::Num(-1, -1, vec![]),
            Fun::Lit(s) => self.types.literal(s, &self.op.output),
            Fun::Some => Val::Maybe(Some(Box::new(args[0].clone()))),
            Fun::One => Val::List(vec![Item::One(args[0].atoms()?)]),
            Fun::Join | Fun::Sum => args[0].join(args[1])?,
            Fun::Make(name) => {
                let args = args.iter().map(|v| (*v).clone()).collect::<Vec<_>>();
                self.types.make(name, &args)?
            }
            Fun::Op(i) => apply(&self.ops[*i], &owned(&self.ops[*i].inputs))?,
            Fun::Call => {
                let args = owned(&self.op.inputs);
                if self.measure == Measure::Entries && !parts && !fewer(&args, &row.args) {
                    return None;
                }
                apply(self.op, &args)?
            }
        };
        let kept = self.types.valid(&value, &row.letters).then_some(value);
        kept.map(|value| match value {
            Val::Word(w, _) => Val::Word(w, None),
            v => v,
        })
    }

    // How the size of a term follows from those of its arguments.
    fn sizing(&self, fun: &Fun) -> Sizing<'_> {
        let step = |tag: &'_ str, inputs: &[String]| {
            let view = self.types.views.iter().find(|(t, _)| t == tag);
            let (tag, factors) = view.expect("a variant");
            let children = factors.iter().flatten().flatten();
            let at = children.map(|c| inputs.iter().position(|ty| ty == c).unwrap());
            Sizing::Step(tag, at.collect())
        };
        let sized = self.types.measure.is_some();
        match fun {
            Fun::Make(tag) if sized && self.types.variant(tag).is_some() => {
                step(stem(tag), &self.types.given(tag))
            }
            Fun::Op(i) => match &self.ops[*i].law {
                Law::Whole(Rhs::Make(tag)) if sized => step(tag, &self.ops[*i].inputs),
                _ => Sizing::Word,
            },
            Fun::Lit(s) if matches!(self.op.law, Law::Measure) => {
                Sizing::Number(s.parse().expect("a numeral"))
            }
            Fun::Call if self.measure == Measure::Gap => {
                let trees = self.op.inputs.iter().enumerate();
                let trees = trees.filter(|(_, ty)| self.types.is_open(ty));
                Sizing::Learned(trees.map(|(i, _)| i).collect())
            }
            _ => Sizing::Word,
        }
    }

    fn size(&self, sizing: &Sizing, arg: impl Fn(usize) -> Size, word: &Val, near: i32) -> Size {
        let pick = |at: &[usize]| at.iter().map(|&i| arg(i)).collect::<Vec<_>>();
        match sizing {
            Sizing::Step(tag, at) => self.types.step(tag, &pick(at)).unwrap_or(UNDEFINED),
            Sizing::Learned(at) => {
                let trees = pick(at);
                let closer = spread(&trees) < near;
                self.predict(&trees).filter(|_| closer).unwrap_or(UNDEFINED)
            }
            Sizing::Number(n) => (*n, *n),
            Sizing::Word => self.types.free_size(word),
        }
    }

    // By induction every closer pair already meets the learned bounds.
    fn predict(&self, trees: &[Size]) -> Option<Size> {
        let [a, b] = trees else { return None };
        if a.1.max(b.1) >= FAR {
            return None;
        }
        let mut out = UNDEFINED;
        for x in a.0..=a.1 {
            for y in b.0..=b.1 {
                let (lo, hi) = *self.lifts.get((x - y).unsigned_abs() as usize)?;
                out = (out.0.min(x.max(y) + lo), out.1.max(x.max(y) + hi));
            }
        }
        Some(out)
    }

    // The arguments of a pure concatenation, in the order of the word.
    // An entry gathers one argument per field.
    fn concat(&self, fun: &Fun) -> Option<Vec<Vec<usize>>> {
        let (op, tag) = match fun {
            Fun::Make(tag) => (None, Some(stem(tag))),
            Fun::Op(i) => (Some(&self.ops[*i]), None),
            Fun::Call => (Some(self.op), None),
            _ => return None,
        };
        let inputs = op.map_or_else(|| self.types.given(tag.unwrap()), |op| op.inputs.clone());
        let at = |name: &str| inputs.iter().position(|ty| stem(ty) == name);
        let entry = || self.types.entry.iter().map(|e| at(stem(e))).collect();
        let tag = match op.map(|op| &op.law) {
            Some(Law::Whole(Rhs::Word(word))) => {
                let parts = word.iter().map(|f| match f {
                    Factor::Name(name) => Some(vec![at(name)?]),
                    Factor::Entry(names) => names.iter().map(|n| at(n)).collect(),
                });
                return parts.collect();
            }
            Some(Law::Whole(Rhs::Make(tag))) => tag,
            Some(_) => return None,
            None => tag?,
        };
        let part = |f: &Option<String>| match f {
            Some(child) => Some(vec![at(stem(child))?]),
            None => entry(),
        };
        self.types.variant(tag)?.iter().map(part).collect()
    }

    fn signatures(&self) -> Vec<(Fun, Vec<String>, String, usize)> {
        let out = &self.op.output;
        let mut all = Vec::new();
        for s in self.types.literals(out, &self.op.law) {
            all.push((Fun::Lit(s), vec![], out.clone(), 1));
        }
        for (tag, fields, ty) in self.types.makers(out, self.ops) {
            all.push((Fun::Make(tag), fields, ty, 1));
        }
        if let Some(inner) = out
            .strip_prefix("Option<")
            .and_then(|s| s.strip_suffix('>'))
        {
            all.push((Fun::Some, vec![inner.into()], out.clone(), 1));
        }
        if let Law::List { .. } = &self.op.law {
            let root = self.types.root(out);
            let inner = &root["List<".len()..root.len() - 1];
            if let Some(fields) = self.types.fields(inner) {
                all.push((Fun::Make(inner.into()), fields, inner.into(), 1));
            }
            all.push((Fun::One, vec![inner.into()], out.clone(), 1));
            all.push((Fun::Join, vec![out.clone(); 2], out.clone(), 1));
        }
        if let Law::Weight(_) = &self.op.law {
            all.push((Fun::Sum, vec![out.clone(); 2], out.clone(), 1));
        }
        for (i, op) in self.ops.iter().enumerate() {
            if self.barred.contains(&i) || op.inputs.is_empty() {
                continue;
            }
            // An unconstrained parameter cannot satisfy a bound.
            if op.ordered && !self.op.ordered {
                continue;
            }
            let direct = matches!(op.law, Law::Whole(Rhs::Make(..)));
            let cost = if direct { 1 } else { 3 };
            all.push((Fun::Op(i), op.inputs.clone(), op.output.clone(), cost));
        }
        let call = (Fun::Call, self.op.inputs.clone(), out.clone(), 4);
        if self.barred.is_empty() && !self.op.inputs.is_empty() {
            all.push(call);
        }
        all
    }

    // Enumerate well-typed terms by nesting. A partial collection that
    // is no factor of the goal or of an available word is a detour. Of
    // two terms with the same words, one that is defined less often or
    // known less precisely is dropped if it is no cheaper.
    fn terms(&self, vars: &[Var], rows: &[Row], layouts: &Layouts) -> Terms {
        let mut t = Terms::default();
        for (i, var) in vars.iter().enumerate() {
            let term = Term {
                fun: Fun::Var(i),
                args: vec![],
                ty: var.ty.clone(),
                cost: 1,
            };
            let words = layouts.reps.iter().map(|&r| Some(erased(&rows[r].env[i])));
            let sizes = rows.iter().map(|r| size(&r.env[i])).collect();
            let shape = t.shape(self.types.root(&var.ty), words.collect());
            t.add(Rc::new(term), shape, sizes);
        }
        let env = |l: usize| {
            let row = &rows[layouts.reps[l]];
            let goal = self.goal(row).word();
            goal.into_iter().chain(row.env.iter().filter_map(Val::word))
        };
        let near = (0..layouts.reps.len()).map(|l| env(l).collect::<Vec<_>>());
        let near = near.collect::<Vec<_>>();
        let spreads = rows.iter().map(|r| distance(&r.args)).collect::<Vec<_>>();
        let signatures = self.signatures();
        let mut old = 0;
        for round in 0..=self.nesting {
            let end = t.all.len();
            for (fun, inputs, ty, cost) in &signatures {
                // Constants come first, then calls on what is known.
                if inputs.is_empty() != (round == 0) {
                    continue;
                }
                let root = self.types.root(ty);
                let pools = inputs.iter().map(|slot| {
                    let root = self.types.root(slot);
                    let known = |i: &usize| {
                        t.shapes[*i].0 == root && t.members[*i].first().is_some_and(|m| *m < end)
                    };
                    (0..t.shapes.len()).filter(known).collect::<Vec<_>>()
                });
                let pools = pools.collect::<Vec<_>>();
                let sizing = self.sizing(fun);
                // Choose the arguments of a concatenation from left to
                // right. It can only reach a known word while what is
                // chosen so far is a factor of one.
                let all = |parts: &Vec<Vec<usize>>| {
                    let used = parts.iter().flatten().collect::<BTreeSet<_>>();
                    used.len() == inputs.len() && parts.concat().len() == inputs.len()
                };
                let parts = self.concat(fun).filter(all).unwrap_or_default();
                let order = if parts.is_empty() {
                    (0..inputs.len()).collect()
                } else {
                    parts.concat()
                };
                let grows = |pick: &[usize]| {
                    parts.is_empty()
                        || (0..layouts.reps.len()).any(|l| {
                            let mut run = Vec::new();
                            let mut rest = pick;
                            for part in &parts {
                                if rest.len() < part.len() {
                                    break;
                                }
                                let (now, later) = rest.split_at(part.len());
                                rest = later;
                                let mut atoms = Vec::new();
                                for &s in now {
                                    match &t.shapes[s].1[l] {
                                        Some(Val::Word(w, _)) => run.extend_from_slice(w),
                                        Some(Val::Atom(a)) => atoms.push(*a),
                                        _ => return false,
                                    }
                                }
                                if !atoms.is_empty() {
                                    run.push(Item::One(atoms));
                                }
                            }
                            fits(&near[l], &glue(run))
                        })
                        || rows.is_empty()
                };
                let pools = order.iter().map(|&i| pools[i].clone()).collect::<Vec<_>>();
                for chosen in product_where(&pools, grows) {
                    let mut pick = chosen.clone();
                    order.iter().zip(chosen).for_each(|(&i, s)| pick[i] = s);
                    // A part of an input is smaller even with every entry.
                    let part = |&s: &usize| {
                        let vars = t.members[s].iter().filter_map(|&m| match t.all[m].0.fun {
                            Fun::Var(v) => vars[v].part.map(|p| (m, p)),
                            _ => None,
                        });
                        let open = !self.types.is_carrier(&t.shapes[s].0);
                        vars.max_by_key(|v| v.1)
                            .filter(|v| v.1 || open || inputs.len() > 1)
                    };
                    let smaller = pick.iter().map(part).collect::<Option<Vec<_>>>();
                    let smaller = smaller.filter(|vars| {
                        let proper = |(s, v): (&usize, &(usize, bool))| {
                            v.1 && self.types.is_carrier(&t.shapes[*s].0)
                        };
                        *fun == Fun::Call
                            && self.measure == Measure::Entries
                            && pick.iter().zip(vars).any(proper)
                    });
                    for parts in [false, true] {
                        if parts && smaller.is_none() {
                            continue;
                        }
                        let words = (0..layouts.reps.len()).map(|l| {
                            let args = pick.iter().map(|&i| t.shapes[i].1[l].as_ref());
                            let args = args.collect::<Option<Vec<_>>>()?;
                            let value = self.shape(fun, &args, &rows[layouts.reps[l]], parts)?;
                            let kept = value.word().is_none_or(|w| fits(&near[l], &w));
                            kept.then_some(value)
                        });
                        let words = words.collect::<Vec<_>>();
                        if !rows.is_empty() && words.iter().all(Option::is_none) {
                            continue;
                        }
                        let shape = t.shape(root.clone(), words);
                        let known = |&i: &usize| {
                            let known = t.members[i].iter().copied().filter(|&m| m < end);
                            known.collect::<Vec<_>>()
                        };
                        let picks = match &smaller {
                            Some(vars) if parts => vec![vars.iter().map(|v| v.0).collect()],
                            _ => product(&pick.iter().map(known).collect::<Vec<_>>()),
                        };
                        for pick in picks {
                            if round > 1 && pick.iter().all(|&m| m < old) {
                                continue;
                            }
                            let sizes = (0..rows.len()).map(|r| {
                                let word = t.shapes[shape].1[layouts.of[r]].as_ref();
                                let known = pick.iter().all(|&m| t.all[m].2[r] != UNDEFINED);
                                word.filter(|_| known).map_or(UNDEFINED, |word| {
                                    self.size(&sizing, |i| t.all[pick[i]].2[r], word, spreads[r])
                                })
                            });
                            let sizes = sizes.collect::<Vec<_>>();
                            let args = pick.iter().map(|&m| t.all[m].0.clone());
                            let args = args.collect::<Vec<_>>();
                            let cost = cost + args.iter().map(|t| t.cost).sum::<usize>();
                            let term = Term {
                                fun: fun.clone(),
                                args,
                                ty: ty.clone(),
                                cost,
                            };
                            t.add(Rc::new(term), shape, sizes);
                        }
                    }
                }
            }
            old = if round == 0 { 0 } else { end };
        }
        t
    }

    fn tests(&self, vars: &[Var], rows: &[Row]) -> Vec<(Probe, Vec<(String, Mask)>)> {
        let mut out = Vec::new();
        let atom = |r: &Row, i: usize| match r.env[i] {
            Val::Atom(a) => a,
            _ => unreachable!("an atomic type holds atoms"),
        };
        let bools = |f: &dyn Fn(&Row) -> bool| {
            vec![
                ("False".to_string(), mask(rows.len(), |i| !f(&rows[i]))),
                ("True".to_string(), mask(rows.len(), |i| f(&rows[i]))),
            ]
        };
        if self.op.query() {
            for a in 0..vars.len() {
                for b in 0..vars.len() {
                    let key = self.types.sort_type();
                    if a == b
                        || !self.types.same(&vars[a].ty, &key)
                        || !self.types.same(&vars[b].ty, &key)
                        || !rows.iter().all(|r| Some(atom(r, a)) == r.query)
                    {
                        continue;
                    }
                    if self.op.ordered {
                        use std::cmp::Ordering::*;
                        let arm = |tag: &str, o| {
                            let m = mask(rows.len(), |i| {
                                let r = &rows[i];
                                let rank = |v| r.letters[plain(atom(r, v))].rank;
                                rank(a).cmp(&rank(b)) == o
                            });
                            (tag.to_string(), m)
                        };
                        let arms = vec![
                            arm("Equal", Equal),
                            arm("Greater", Greater),
                            arm("Less", Less),
                        ];
                        out.push((Probe::Order(a, b), arms));
                    } else {
                        let test = |r: &Row| r.letters[plain(atom(r, b))].same == Same::Yes;
                        out.push((Probe::Same(a, b), bools(&test)));
                    }
                }
            }
        }
        if self.types.measure.is_some() {
            let sized = (0..vars.len()).filter(|&i| self.types.is_open(&vars[i].ty));
            let sized = sized.collect::<Vec<_>>();
            let h = |r: &Row, i: usize| heights(&r.env[i]).unwrap().0;
            for &a in &sized {
                for k in 0..=self.types.gap.unwrap_or(0) + 1 {
                    for &b in sized.iter().filter(|&&b| b != a) {
                        let test = |r: &Row| h(r, a) > h(r, b) + k;
                        out.push((Probe::Above(a, Some(b), k), bools(&test)));
                    }
                }
                out.push((Probe::Above(a, None, 0), bools(&|r: &Row| h(r, a) > 0)));
            }
        }
        out
    }

    // Inspect a variable or a result. Children are built on first use.
    fn enter(&mut self, at: usize, k: usize) -> Vec<Arm> {
        let s = &self.scopes[at];
        if !s.next[k].2.is_empty() {
            return s.next[k].2.clone();
        }
        let mut arms: Vec<(String, Vec<Var>, Vec<Row>)> = Vec::new();
        let mut opened = s.opened.clone();
        let depth = s.depth + 1;
        match s.next[k].0.clone() {
            Probe::Open(i) => {
                opened.insert(i);
                for (tag, view) in &self.types.views {
                    let mut vars = s.vars.clone();
                    if view.is_some() {
                        vars.push(Var {
                            text: tag.clone(),
                            ty: self.types.full(tag),
                            of: None,
                            part: s.vars[i].part,
                        });
                    }
                    arms.push((tag.clone(), vars, vec![]));
                }
                for (from, row) in s.rows.iter().enumerate() {
                    for (tag, mut row, value) in self.cut(row, &row.env[i].clone()) {
                        row.from = from;
                        row.env.extend(value);
                        let arm = arms.iter_mut().find(|a| a.0 == tag).unwrap();
                        arm.2.push(row);
                    }
                }
            }
            Probe::Bind(term) => {
                let mut vars = s.vars.clone();
                vars.push(Var {
                    text: stem(&term.ty).into(),
                    ty: term.ty.clone(),
                    of: None,
                    part: None,
                });
                let mut rows = Vec::new();
                for (from, row) in s.rows.iter().enumerate() {
                    if let Some(value) = self.value(&term, row) {
                        let mut row = row.clone();
                        row.from = from;
                        row.env.push(value);
                        rows.push(row);
                    }
                }
                arms.push((String::new(), vars, rows));
            }
            _ => unreachable!("tests keep their scope"),
        }
        let before = s.vars.len();
        let mut out = Vec::new();
        for (tag, mut vars, mut rows) in arms {
            if vars.len() > before {
                self.project(&mut vars, &mut rows);
            }
            out.push((tag, self.scope(vars, rows, opened.clone(), depth)));
        }
        self.scopes[at].next[k].2 = out.clone();
        out
    }

    // An AND/OR search. Any observation may be picked, and then each of
    // its outcomes has to be solved. Prefer few observations.
    fn decide(
        &mut self,
        at: usize,
        rows: Mask,
        depth: usize,
        memo: &mut Memo,
    ) -> Option<(usize, usize, Plan)> {
        let s = &self.scopes[at];
        if rows.iter().all(|w| *w == 0) {
            return Some((0, 0, Plan::Never));
        }
        if let Some((t, _)) = s.good.iter().find(|(_, ok)| within(&rows, ok)) {
            return Some((0, t.cost, Plan::Done(t.clone())));
        }
        if depth == 0 {
            return None;
        }
        let key = (at, rows, depth);
        if let Some(hit) = memo.get(&key) {
            return hit.clone();
        }
        // No plan is smaller than the depths already ruled out.
        let failed = |d: &usize| matches!(memo.get(&(at, key.1.clone(), *d)), Some(None));
        let least = 1 + (1..depth).rev().find(failed).unwrap_or(0);
        let rows = &key.1;
        let mut best: Option<(usize, usize, Plan)> = None;
        let mut tried = HashSet::new();
        for k in 0..s_len(&self.scopes[at]) {
            if best.as_ref().is_some_and(|b| b.0 <= least) {
                break;
            }
            let s = &self.scopes[at];
            let (probe, arms) = if k < s.tests.len() {
                let (probe, masks) = &s.tests[k];
                let parts = masks.iter().map(|(_, m)| both(m, rows)).collect::<Vec<_>>();
                if parts.iter().any(|p| p == rows) || !tried.insert(parts.clone()) {
                    continue;
                }
                let tags = masks.iter().map(|(t, _)| t.clone());
                let arms = tags.zip(parts).map(|(t, m)| (t, at, m)).collect::<Vec<_>>();
                (probe.clone(), arms)
            } else {
                let k = k - s.tests.len();
                if !within(rows, &s.next[k].1) {
                    continue;
                }
                let probe = s.next[k].0.clone();
                let arms = self.enter(at, k);
                let arms = arms.into_iter().map(|(tag, child)| {
                    let c = &self.scopes[child].rows;
                    let m = mask(c.len(), |i| has(rows, c[i].from));
                    (tag, child, m)
                });
                (probe, arms.collect())
            };
            let mut size = 1;
            let mut cost = 0;
            let mut plans = Vec::new();
            for (tag, child, m) in arms {
                let Some((n, c, plan)) = self.decide(child, m, depth - 1, memo) else {
                    break;
                };
                size += n;
                cost += c;
                plans.push((tag, child, plan));
            }
            let total = match &probe {
                Probe::Open(_) => self.types.views.len(),
                Probe::Bind(_) => 1,
                Probe::Order(..) => 3,
                _ => 2,
            };
            if plans.len() == total && best.as_ref().is_none_or(|b| (size, cost) < (b.0, b.1)) {
                best = Some((size, cost, Plan::Inspect(probe, plans)));
            }
        }
        memo.insert(key, best.clone());
        best
    }
}

fn s_len(s: &Scope) -> usize {
    s.tests.len() + s.next.len()
}

fn same_probe(a: &Probe, b: &Probe) -> bool {
    match (a, b) {
        (Probe::Order(a, b), Probe::Order(c, d)) | (Probe::Same(a, b), Probe::Same(c, d)) => {
            (a, b) == (c, d)
        }
        (Probe::Above(a, b, k), Probe::Above(c, d, l)) => (a, b, k) == (c, d, l),
        _ => false,
    }
}

// Rows with equal words, whatever their sizes.
struct Layouts {
    reps: Vec<usize>,
    of: Vec<usize>,
}

impl Layouts {
    fn new(rows: &[Row]) -> Self {
        let mut ids = HashMap::new();
        let mut reps = Vec::new();
        let of = rows.iter().enumerate().map(|(i, row)| {
            let args = row.args.iter().map(erased).collect::<Vec<_>>();
            let env = row.env.iter().map(erased).collect::<Vec<_>>();
            *ids.entry((args, env, &row.letters)).or_insert_with(|| {
                reps.push(i);
                reps.len() - 1
            })
        });
        let of = of.collect();
        Self { reps, of }
    }
}

// Candidates share their words, one per layout, and keep their sizes.
#[derive(Default)]
struct Terms {
    shapes: Vec<(String, Vec<Option<Val>>)>,
    ids: HashMap<(String, Vec<Option<Val>>), usize>,
    members: Vec<Vec<usize>>,
    all: Vec<(Rc<Term>, usize, Vec<Size>)>,
}

impl Terms {
    fn shape(&mut self, root: String, words: Vec<Option<Val>>) -> usize {
        let key = (root, words);
        *self.ids.entry(key).or_insert_with_key(|key| {
            self.shapes.push(key.clone());
            self.members.push(vec![]);
            self.shapes.len() - 1
        })
    }

    fn add(&mut self, term: Rc<Term>, shape: usize, sizes: Vec<Size>) {
        let covered = |&m: &usize| {
            let (old, _, known) = &self.all[m];
            let mut pairs = known.iter().zip(&sizes);
            old.cost <= term.cost
                && pairs
                    .all(|(a, b)| *b == UNDEFINED || b.0 <= a.0 && a.1 <= b.1 && *a != UNDEFINED)
        };
        let vacuous = !sizes.is_empty() && sizes.iter().all(|s| *s == UNDEFINED);
        if !vacuous && !self.members[shape].iter().any(covered) {
            self.members[shape].push(self.all.len());
            self.all.push((term, shape, sizes));
        }
    }
}

fn product<T: Clone>(pools: &[Vec<T>]) -> Vec<Vec<T>> {
    product_where(pools, |_| true)
}

fn product_where<T: Clone>(pools: &[Vec<T>], keep: impl Fn(&[T]) -> bool) -> Vec<Vec<T>> {
    let mut out = vec![vec![]];
    for pool in pools {
        let more = |p: &Vec<T>| {
            let p = p.clone();
            pool.iter()
                .map(move |x| [&p[..], std::slice::from_ref(x)].concat())
        };
        out = out.iter().flat_map(more).filter(|p| keep(p)).collect();
    }
    out
}

// Whether a word is a factor of a known one. Its first item may be the
// end of a block and its last item the start of one.
fn fits(near: &[Vec<Item>], word: &[Item]) -> bool {
    let whole = |item: &Item| match item {
        Item::One(atoms) => plain(atoms[0]),
        Item::Many(id) => plain(*id),
    };
    let part = |i: usize, known: &Item| {
        let side = match (&word[i], known) {
            (a, b) if a == b => return true,
            (Item::Many(id), Item::Many(_)) => *id,
            (Item::One(atoms), Item::Many(_)) => atoms[0] ^ (FRONT | BACK),
            _ => return false,
        };
        let first = i == 0 && side & FRONT != 0;
        let last = i + 1 == word.len() && side & BACK != 0;
        whole(&word[i]) == whole(known) && (first || last)
    };
    let within = |n: &Vec<Item>| {
        n.windows(word.len())
            .any(|x| x.iter().enumerate().all(|(i, known)| part(i, known)))
    };
    word.is_empty() || near.iter().any(within)
}

// Every block stands for at least one entry, so losing a letter and
// gaining none leaves strictly fewer entries. So does losing an end.
fn fewer(new: &[Val], old: &[Val]) -> bool {
    let count = |vals: &[Val]| {
        let mut n = BTreeMap::new();
        for item in vals.iter().filter_map(Val::word).flatten() {
            let (id, whole) = match item {
                Item::One(atoms) => (plain(atoms[0]), true),
                Item::Many(id) => (plain(id), plain(id) == id),
            };
            let n = n.entry(id).or_insert((0, true));
            *n = (n.0 + 1, n.1 && whole);
        }
        n
    };
    let (new, old) = (count(new), count(old));
    new != old
        && new
            .iter()
            .all(|(k, n)| old.get(k).is_some_and(|m| n.0 <= m.0))
}

// Canon has no local names. A step whose arms still need a value that
// the match would hide becomes a further constructor of the same result,
// told apart by the type of its first input.
struct Emitter<'a> {
    solver: &'a Solver<'a>,
    bodies: Vec<(Vec<String>, String)>,
}

impl Solver<'_> {
    fn emit(&self, plan: Plan) -> Found {
        let mut e = Emitter {
            solver: self,
            bodies: vec![(self.op.inputs.clone(), String::new())],
        };
        let vars = &self.scopes[0].vars;
        let names = vars
            .iter()
            .map(|v| Some(v.text.clone()))
            .collect::<Vec<_>>();
        e.bodies[0].1 = e.plan(0, &plan, &names)?;
        let code = e.bodies.iter().map(|(inputs, body)| {
            let head = self.op.head(inputs);
            format!("{head} {{\n{body}\n}}\n\n")
        });
        let code = code.collect();
        let mut lift = self.lifts.clone();
        while matches!(lift[..], [.., a, b] if a == b) {
            lift.pop();
        }
        Some((plan, code, lift))
    }
}

type Names = Vec<Option<String>>;

impl Emitter<'_> {
    fn plan(&mut self, at: usize, plan: &Plan, names: &Names) -> Option<String> {
        let s = self.solver;
        let name = |i: usize| names[i].clone();
        let (probe, arms) = match plan {
            Plan::Done(term) => return self.term(term, names),
            Plan::Never => {
                let out = &s.op.output;
                let vars = names.iter().zip(&s.scopes[at].vars);
                let mut same = vars.filter(|(n, v)| n.is_some() && s.types.same(&v.ty, out));
                let literal = || s.types.literals(out, &s.op.law).into_iter().next();
                let found = same.next().and_then(|(n, _)| n.clone()).or_else(literal);
                return found;
            }
            Plan::Inspect(probe, arms) => (probe, arms),
        };
        let height = |i: usize| {
            let measure = &s.types.measure.as_ref().unwrap().name;
            Some(format!("{} -> {measure}", name(i)?))
        };
        let subject = match probe {
            Probe::Order(a, b) => format!("{} -> Ord({})", name(*a)?, name(*b)?),
            Probe::Same(a, b) => format!("{} -> Eq({})", name(*b)?, name(*a)?),
            Probe::Above(a, None, _) => format!("{} -> Gt(0)", height(*a)?),
            Probe::Above(a, Some(b), 0) => format!("{} -> Gt({})", height(*a)?, height(*b)?),
            Probe::Above(a, Some(b), k) => {
                format!("{} -> Gt({} -> Sum({k}))", height(*a)?, height(*b)?)
            }
            Probe::Open(i) => {
                let mut used = BTreeSet::new();
                arms.iter().for_each(|(_, _, p)| p.uses(&mut used));
                let hides = |(tag, _, plan): &(String, usize, Plan)| {
                    let mut used = BTreeSet::new();
                    plan.uses(&mut used);
                    s.types.variant(tag).is_some()
                        && used
                            .iter()
                            .filter_map(|v| names.get(*v)?.as_deref())
                            .any(|n| n.split('.').next() == Some(tag))
                };
                if arms.iter().any(hides) {
                    let mut keep = used.clone();
                    keep.retain(|v| *v < s.scopes[at].vars.len());
                    keep.insert(*i);
                    let bar = arms.iter().map(|(t, ..)| t.clone()).collect::<Vec<_>>();
                    return self.defer(at, plan, names, &keep, &bar, None);
                }
                name(*i)?
            }
            Probe::Bind(term) => {
                let [(_, child, next)] = arms.as_slice() else {
                    unreachable!("a result has one shape")
                };
                let mut keep = BTreeSet::new();
                next.uses(&mut keep);
                keep.retain(|v| *v < s.scopes[at].vars.len());
                let call = self.term(term, names)?;
                let new = (s.scopes[at].vars.len(), call);
                return self.defer(*child, next, names, &keep, &[], Some(new));
            }
        };
        let mut out = format!("{subject} -> (\n");
        for (tag, child, plan) in arms {
            let mut names = names.clone();
            let vars = &s.scopes[*child].vars;
            names.extend(vars[names.len()..].iter().map(|v| Some(v.text.clone())));
            out.push_str(&format!(
                "* {tag} {{ {} }}\n",
                self.plan(*child, plan, &names)?
            ));
        }
        out.push(')');
        Some(out)
    }

    // Pass what the rest still needs, under pairwise distinct types.
    fn defer(
        &mut self,
        at: usize,
        plan: &Plan,
        names: &Names,
        keep: &BTreeSet<usize>,
        bar: &[String],
        new: Option<(usize, String)>,
    ) -> Option<String> {
        let s = self.solver;
        let types = s.types;
        let vars = &s.scopes[at].vars;
        let mut params: Vec<(String, String)> = Vec::new();
        let mut inner: Names = vec![None; vars.len()];
        let bind = |inner: &mut Names, record: usize, ty: &str| {
            inner[record] = Some(stem(ty).into());
            for (i, v) in vars.iter().enumerate() {
                if v.of == Some(record) {
                    inner[i] = Some(format!("{}.{}", stem(ty), stem(&v.ty)));
                }
            }
        };
        if let Some((i, call)) = new {
            params.push((vars[i].ty.clone(), call));
            bind(&mut inner, i, &vars[i].ty);
        }
        let name = |i: usize| names[i].clone();
        let taken = |params: &[(String, String)], ty: &str| params.iter().any(|(t, _)| t == ty);
        for &i in keep {
            if inner[i].is_some() {
                continue;
            }
            // A whole record costs one parameter.
            let record = if types.fields(&vars[i].ty).is_some() {
                Some(i)
            } else {
                vars[i].of
            };
            if let Some(r) = record {
                let ty = &vars[r].ty;
                if names[r].is_some() && !bar.iter().any(|b| b == stem(ty)) && !taken(&params, ty) {
                    params.push((ty.clone(), name(r)?));
                    bind(&mut inner, r, ty);
                    continue;
                }
            }
            // Pack the atoms of one record into another product when one
            // of them cannot keep its own type.
            let group = (0..vars.len())
                .filter(|&j| vars[j].of == vars[i].of && types.is_atom(&vars[j].ty))
                .collect::<Vec<_>>();
            let clash = group.iter().any(|&j| taken(&params, &vars[j].ty));
            let product = types.products().into_iter().find(|(ty, fields)| {
                clash
                    && !taken(&params, ty)
                    && !bar.iter().any(|b| b == stem(ty))
                    && fields.len() == group.len()
                    && fields.iter().zip(&group).all(|(f, &j)| f == &vars[j].ty)
            });
            let product = product.filter(|_| vars[i].of.is_some() && types.is_atom(&vars[i].ty));
            if product.is_none() {
                let aliases = types.aliases(&vars[i].ty);
                // An input of the result's own type would make a command.
                let free = |t: &&String| !taken(&params, t) && **t != s.op.output;
                let ty = aliases.iter().find(free);
                let ty = ty?;
                params.push((ty.clone(), tag(&name(i)?, &vars[i].ty, ty)));
                inner[i] = Some(stem(ty).into());
                continue;
            }
            let (ty, _) = product.unwrap();
            let parts = group.iter().map(|&j| name(j)).collect::<Option<Vec<_>>>()?;
            params.push((ty.clone(), format!("{}({})", stem(&ty), parts.join(" * "))));
            for j in group {
                inner[j] = Some(format!("{}.{}", stem(&ty), stem(&vars[j].ty)));
            }
        }
        let family = s.op.name();
        if family == types.carrier {
            return None;
        }
        let used = self
            .bodies
            .iter()
            .map(|(p, _)| p[0].clone())
            .collect::<Vec<_>>();
        let first = params.iter().position(|(t, _)| !used.contains(t))?;
        let head = params.remove(first);
        params.insert(0, head);
        let slot = self.bodies.len();
        let inputs = params.iter().map(|(t, _)| t.clone()).collect();
        self.bodies.push((inputs, String::new()));
        let body = self.plan(at, plan, &inner)?;
        self.bodies[slot].1 = body;
        let rest = params[1..]
            .iter()
            .map(|(_, e)| e.as_str())
            .collect::<Vec<_>>();
        Some(format!("{} -> {family}({})", params[0].1, rest.join(" * ")))
    }

    fn term(&self, t: &Term, names: &Names) -> Option<String> {
        let s = self.solver;
        let args = t
            .args
            .iter()
            .map(|a| self.term(a, names))
            .collect::<Option<Vec<_>>>()?;
        let call = |op: &Op| {
            // A result among the inputs makes the other one a message.
            if let Some(i) = op.inputs.iter().position(|ty| *ty == op.output) {
                let msg = 1 - i;
                let ty = &op.inputs[msg];
                return format!("{} -> {}({})", args[i], stem(ty), args[msg]);
            }
            let tagged = args.iter().zip(&t.args).zip(&op.inputs);
            let tagged = tagged.map(|((e, a), ty)| tag(e, &a.ty, s.types.loose(ty)));
            pipe(op.name(), tagged.collect())
        };
        Some(match &t.fun {
            Fun::Var(i) => names[*i].clone()?,
            Fun::Lit(s) => s.clone(),
            Fun::Some => format!("{} -> Some", args[0]),
            Fun::One => format!("List({})", args[0]),
            Fun::Join => format!("{} -> Joined({})", args[0], args[1]),
            Fun::Sum => format!("{} -> Sum({})", args[0], args[1]),
            Fun::Make(name) => {
                let inputs = s.types.given(name);
                let mut all = args
                    .iter()
                    .zip(&t.args)
                    .zip(&inputs)
                    .map(|((e, a), ty)| tag(e, &a.ty, ty))
                    .collect::<Vec<_>>();
                // Caches are written where the type declares them.
                if let Some((i, cache)) = s.types.cached(name, &inputs, &args) {
                    all.insert(i, cache);
                }
                pipe(stem(name), all)
            }
            Fun::Op(i) => call(&s.ops[*i]),
            Fun::Call => call(s.op),
        })
    }
}

fn pipe(name: &str, mut args: Vec<String>) -> String {
    let first = args.remove(0);
    if args.is_empty() {
        format!("{first} -> {name}")
    } else {
        format!("{first} -> {name}({})", args.join(" * "))
    }
}

// Pass an expression under another type. A bare name says its own.
fn tag(expr: &str, from: &str, to: &str) -> String {
    let from = if expr.contains(' ') {
        stem(from)
    } else {
        expr.rsplit('.').next().unwrap()
    };
    if to.is_empty() || from == stem(to) {
        expr.into()
    } else {
        format!("{expr} -> {}", stem(to))
    }
}
