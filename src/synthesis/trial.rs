//! Run derived plans on concrete collections, with real shapes and real
//! sizes instead of classes of words. The laws judge every result, so a
//! flaw in the symbolic argument shows here, and the steps taken decide
//! between two plans that are both right.
use super::induct::{Fun, Plan, Probe, Term};
use super::view::{stem, Item, Law, Letter, Op, Place, Rhs, Same, Types, Val};
use std::collections::BTreeMap;
use std::rc::Rc;

#[derive(Clone)]
enum Real {
    Leaf(Val),
    Record(Rc<str>, Rc<Vec<Real>>),
}
use Real::{Leaf, Record};

const TALL: i32 = 8;
const SMALL: usize = 40;
const WIDE: usize = 300;
const FUEL: usize = 100_000;

/// Real collections of a viewed type, and where each variant keeps its
/// parts.
pub(super) struct Samples<'a> {
    types: &'a Types,
    // The cache and the factors of each variant.
    places: BTreeMap<&'a str, (Option<usize>, Vec<Place>)>,
    trees: Vec<Real>,
}

struct Trial<'a> {
    types: &'a Types,
    samples: &'a Samples<'a>,
    ops: &'a [Op],
    plans: &'a [Plan],
    letters: Vec<Letter>,
    steps: usize,
}

/// Steps over all samples, or why the plan is wrong.
pub(super) fn run(
    samples: &Samples,
    ops: &[Op],
    plans: &[Plan],
    op: &Op,
    plan: &Plan,
) -> Result<usize, String> {
    let types = samples.types;
    let mut inputs = vec![vec![]];
    for ty in &op.inputs {
        let slot = if types.is_carrier(ty) {
            let open = types.variant(ty).map(|_| stem(ty));
            let fits = |t: &&Real| matches!(t, Record(tag, _) if open.is_none_or(|o| o == &**tag));
            samples.trees.iter().filter(fits).cloned().collect()
        } else {
            let atom = Leaf(Val::Atom(0));
            let fields = types.fields(ty).unwrap_or_default();
            if types.is_atom(ty) {
                vec![atom]
            } else {
                vec![Record(stem(ty).into(), Rc::new(vec![atom; fields.len()]))]
            }
        };
        inputs = inputs
            .iter()
            .flat_map(|row: &Vec<Real>| {
                let row = row.clone();
                slot.iter()
                    .map(move |v| [&row[..], std::slice::from_ref(v)].concat())
            })
            .collect();
    }
    let mut trial = Trial {
        types,
        samples,
        ops,
        plans,
        letters: vec![],
        steps: 0,
    };
    for args in inputs {
        trial.sample(op, plan, args)?;
    }
    Ok(trial.steps)
}

impl<'a> Samples<'a> {
    pub fn new(types: &'a Types) -> Self {
        let variants = types.views.iter().map(|(tag, _)| tag.as_str());
        let places = variants.map(|tag| (tag, (types.cache(tag), types.places(tag))));
        let mut out = Samples {
            types,
            places: places.collect(),
            trees: vec![],
        };
        out.trees = out.trees();
        out
    }

    // Every small collection, then the emptiest and the fullest of each
    // height. Heights are nesting depths when the type has no measure.
    fn trees(&self) -> Vec<Real> {
        let types = self.types;
        let count = |t: &Real| self.flat(t).len();
        let mut all: Vec<(i32, Real)> = Vec::new();
        for (tag, view) in &types.views {
            if view.is_none() {
                all.push((0, Record(tag.as_str().into(), Rc::new(vec![]))));
            }
        }
        let mut reps = all.clone();
        for top in 1..=TALL {
            let mut new = Vec::new();
            for (tag, view) in &types.views {
                let Some(view) = view else { continue };
                let children = view.iter().flatten().count();
                let pool = if all.len() <= SMALL { &all } else { &reps };
                let mut picks = vec![vec![]];
                for _ in 0..children {
                    let grow = |p: &Vec<(i32, Real)>| {
                        let p = p.clone();
                        pool.iter()
                            .map(move |t| [&p[..], std::slice::from_ref(t)].concat())
                    };
                    picks = picks.iter().flat_map(grow).collect();
                }
                for pick in picks {
                    let below = pick.iter().map(|c| c.0).max().unwrap_or(0);
                    if below + 1 != top {
                        continue;
                    }
                    let given = types.given(tag).into_iter().map(|field| {
                        let mut kids = view.iter().flatten().zip(&pick);
                        let kid = kids.find(|(ty, _)| **ty == field);
                        kid.map_or(Leaf(Val::Atom(0)), |(_, (_, t))| t.clone())
                    });
                    if let Some(tree) = self.make(tag, given.collect()) {
                        if count(&tree) <= WIDE {
                            new.push((top, tree));
                        }
                    }
                }
            }
            new.sort_by_key(|(_, t)| count(t));
            let ends = [new.first(), new.last()].into_iter().flatten();
            reps.extend(ends.cloned().collect::<Vec<_>>());
            if all.len() + new.len() <= SMALL {
                all.extend(new);
            } else {
                all.extend(reps[reps.len().saturating_sub(2)..].iter().cloned());
            }
        }
        all.into_iter().map(|(_, t)| t).collect()
    }

    // Build a record or a variant, whose cache follows from its children.
    // None when they break the invariant.
    fn make(&self, name: &str, mut args: Vec<Real>) -> Option<Real> {
        let tag = stem(name);
        if let Some((Some(cache), places)) = self.places.get(tag) {
            // The cache is the one field not given.
            let given = |at: usize| if at < *cache { at } else { at - 1 };
            let kids = places.iter().filter_map(|p| match p {
                Place::Child(at) => Some(self.height(&args[given(*at)])),
                Place::Entry(_) => None,
            });
            let kids = kids.map(|h| (h, h)).collect::<Vec<_>>();
            let (h, _) = self.types.step(tag, &kids)?;
            args.insert(*cache, Leaf(Val::Num(h, h, vec![])));
        }
        Some(Record(tag.into(), Rc::new(args)))
    }

    fn height(&self, tree: &Real) -> i32 {
        let Record(tag, fields) = tree else { return 0 };
        let cache = self.places.get(&**tag).and_then(|(at, _)| *at);
        match cache.map(|at| &fields[at]) {
            Some(Leaf(Val::Num(h, ..))) => *h,
            _ => self.types.measure.as_ref().map_or(0, |m| m.base),
        }
    }

    fn flat(&self, tree: &Real) -> Vec<Item> {
        let mut out = Vec::new();
        self.walk(tree, &mut out);
        out
    }

    fn walk(&self, tree: &Real, out: &mut Vec<Item>) {
        let Record(tag, fields) = tree else { return };
        for place in self.places.get(&**tag).iter().flat_map(|(_, p)| p) {
            match place {
                Place::Child(at) => self.walk(&fields[*at], out),
                Place::Entry(at) => {
                    let atoms = at.iter().filter_map(|at| match fields[*at] {
                        Leaf(Val::Atom(a)) => Some(a),
                        _ => None,
                    });
                    out.push(Item::One(atoms.collect()));
                }
            }
        }
    }
}

impl Trial<'_> {
    // Give every entry an identity of its own, in the order of the word.
    fn label(&mut self, value: &Real) -> Real {
        let letter = Letter {
            rank: 0,
            span: 0,
            same: Same::No,
        };
        let Record(tag, fields) = value else {
            self.letters.push(letter);
            return Leaf(Val::Atom(self.letters.len() - 1));
        };
        let mut out = fields.to_vec();
        let Some((_, places)) = self.samples.places.get(&**tag) else {
            self.letters.push(letter);
            out.fill(Leaf(Val::Atom(self.letters.len() - 1)));
            return Record(tag.clone(), Rc::new(out));
        };
        for place in places {
            match place {
                Place::Child(at) => out[*at] = self.label(&fields[*at]),
                Place::Entry(at) => {
                    self.letters.push(letter);
                    let atom = Leaf(Val::Atom(self.letters.len() - 1));
                    at.iter().for_each(|i| out[*i] = atom.clone());
                }
            }
        }
        Record(tag.clone(), Rc::new(out))
    }

    fn denoted(&self, value: &Real) -> Val {
        match value {
            Leaf(v) => v.clone(),
            Record(tag, _) if self.samples.places.contains_key(&**tag) => {
                let word = self.samples.flat(value);
                let h = self.samples.height(value);
                Val::Word(word, self.types.measure.as_ref().map(|_| (h, h)))
            }
            Record(_, fields) => Val::Record(fields.iter().map(|v| self.denoted(v)).collect()),
        }
    }

    fn sample(&mut self, op: &Op, plan: &Plan, args: Vec<Real>) -> Result<(), String> {
        self.letters.clear();
        let mut query = None;
        let mut real = Vec::new();
        for (ty, arg) in op.inputs.iter().zip(&args) {
            if !self.types.is_carrier(ty) {
                query.get_or_insert(self.letters.len());
            }
            real.push(self.label(arg));
        }
        let args = real.iter().map(|v| self.denoted(v)).collect::<Vec<_>>();
        let apply = |s: &Self| op.law.apply(s.types, op, &args, &s.letters, query);
        let whole = matches!(op.law, Law::Whole(_));
        let ordered = if whole {
            match apply(self) {
                Ok(v) => v.word(),
                // A bare constructor is partial.
                Err(_) if matches!(op.law, Law::Whole(Rhs::Make(_))) => return Ok(()),
                Err(e) => return Err(e),
            }
        } else {
            args.iter().find_map(Val::word)
        };
        let ids = ordered.unwrap_or_default().into_iter().map(|i| match i {
            Item::One(atoms) => atoms[0],
            Item::Many(id) => id,
        });
        let ids = ids.collect::<Vec<_>>();
        for (i, &id) in ids.iter().enumerate() {
            self.letters[id].rank = 2 * i as i64 + 2;
        }
        let mut slots = vec![None];
        if let Some(q) = query.filter(|_| op.query()) {
            let n = 2 * ids.len() as i64;
            let step = (n / 16).max(1);
            slots = (0..=n / step).map(|i| Some((q, 1 + i * step))).collect();
        }
        for slot in slots {
            if let Some((q, rank)) = slot {
                self.letters[q].rank = rank;
                for l in 0..self.letters.len() {
                    let hit = l == q || self.letters[l].rank == rank;
                    self.letters[l].same = if hit { Same::Yes } else { Same::No };
                }
            }
            let goal = apply(self)?;
            let mut fuel = FUEL;
            let got = self.plan(op, plan, plan, self.enter(op, &real), &mut fuel)?;
            self.steps += FUEL - fuel;
            let got = self.denoted(&got);
            if !got.agrees(&goal) {
                return Err(format!("{args:?} gives {got:?}, not {goal:?}"));
            }
        }
        Ok(())
    }

    fn enter(&self, op: &Op, args: &[Real]) -> Vec<Real> {
        let mut env = Vec::new();
        for (ty, arg) in op.inputs.iter().zip(args) {
            self.push(&mut env, ty, arg.clone());
        }
        env
    }

    // A record brings its fields into scope.
    fn push(&self, env: &mut Vec<Real>, ty: &str, value: Real) {
        env.push(value.clone());
        if let (Some(_), Record(_, fields)) = (self.types.fields(ty), value) {
            env.extend(fields.iter().cloned());
        }
    }

    fn plan(
        &self,
        op: &Op,
        whole: &Plan,
        plan: &Plan,
        mut env: Vec<Real>,
        fuel: &mut usize,
    ) -> Result<Real, String> {
        let letter = |v: &Real| match v {
            Leaf(Val::Atom(a)) => self.letters[*a],
            _ => unreachable!("a test compares atoms"),
        };
        let bool = |b: bool| if b { "True" } else { "False" }.to_string();
        let (probe, arms) = match plan {
            Plan::Never => return Err("a branch taken for impossible".into()),
            Plan::Done(term) => return self.term(op, whole, term, &env, fuel),
            Plan::Inspect(probe, arms) => (probe, arms),
        };
        let tag = match probe {
            Probe::Open(i) => {
                let value = env[*i].clone();
                let Record(tag, fields) = &value else {
                    unreachable!("only collections open")
                };
                if !self.samples.places[&**tag].1.is_empty() {
                    env.push(value.clone());
                    env.extend(fields.iter().cloned());
                }
                tag.to_string()
            }
            Probe::Bind(term) => {
                let value = self.term(op, whole, term, &env, fuel)?;
                self.push(&mut env, &term.ty, value);
                String::new()
            }
            Probe::Order(a, b) => {
                let order = letter(&env[*a]).rank.cmp(&letter(&env[*b]).rank);
                format!("{order:?}")
            }
            Probe::Same(_, b) => bool(letter(&env[*b]).same == Same::Yes),
            Probe::Above(a, b, k) => {
                let h = |i: usize| self.samples.height(&env[i]);
                bool(h(*a) > b.map_or(0, h) + k)
            }
        };
        let arm = arms.iter().find(|(t, ..)| *t == tag).expect("every arm");
        self.plan(op, whole, &arm.2, env, fuel)
    }

    fn term(
        &self,
        op: &Op,
        whole: &Plan,
        term: &Term,
        env: &[Real],
        fuel: &mut usize,
    ) -> Result<Real, String> {
        if let Fun::Var(i) = term.fun {
            return Ok(env[i].clone());
        }
        *fuel = fuel.checked_sub(1).ok_or("no end in sight")?;
        let args = term.args.iter();
        let args = args.map(|t| self.term(op, whole, t, env, fuel));
        let args = args.collect::<Result<Vec<_>, _>>()?;
        let leaf = |i: usize| match &args[i] {
            Leaf(v) => v.clone(),
            _ => unreachable!("a plain value"),
        };
        Ok(match &term.fun {
            Fun::Var(_) => unreachable!("handled above"),
            Fun::Lit(s) if self.types.is_open(&op.output) => {
                Record(s.trim_end_matches("()").into(), Rc::new(vec![]))
            }
            Fun::Lit(s) => Leaf(self.types.literal(s, &op.output)),
            Fun::Some => Leaf(Val::Maybe(Some(Box::new(leaf(0))))),
            Fun::One => match leaf(0) {
                Val::Atom(a) => Leaf(Val::List(vec![Item::One(vec![a])])),
                _ => unreachable!("a list of atoms"),
            },
            Fun::Join | Fun::Sum => Leaf(leaf(0).join(&leaf(1)).ok_or("cannot join")?),
            Fun::Make(name) => self
                .samples
                .make(name, args)
                .ok_or(format!("{name} breaks its invariant"))?,
            Fun::Op(i) => {
                let (op, plan) = (&self.ops[*i], &self.plans[*i]);
                self.plan(op, plan, plan, self.enter(op, &args), fuel)?
            }
            Fun::Call => self.plan(op, whole, whole, self.enter(op, &args), fuel)?,
        })
    }
}
