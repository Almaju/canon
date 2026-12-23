//! What a datatype denotes and what an operation promises. A block
//! without an arrow gives the word of each variant and the invariants of
//! the type, once for all of its operations. A law is read as a function
//! on words, so that it can be run on an argument as well as on a goal.
use super::induct::{Plan, Size};
use super::{induct, proof, trial};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const FAR: i32 = 1 << 20;

pub(super) fn stem(ty: &str) -> &str {
    ty.split('<').next().unwrap()
}

/// Exposed entry (one letter per field) or an opaque nonempty block.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Item {
    One(Vec<usize>),
    Many(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Same {
    No,
    Yes,
    Any,
}

/// `same` is equality with the query when only equality is available.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Letter {
    pub rank: i64,
    pub span: i64,
    pub same: Same,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Val {
    Atom(usize),
    Entry(Vec<usize>),
    Flag(bool),
    List(Vec<Item>),
    Maybe(Option<Box<Val>>),
    // Bounds, plus the unknown contribution of each block.
    Num(i32, i32, Vec<usize>),
    Record(Vec<Val>),
    Word(Vec<Item>, Option<(i32, i32)>),
}
use Val::*;

/// The first entry of a block and what follows it, the last entry and
/// what precedes it. The rest may be empty.
pub(super) const FRONT: usize = 1 << (usize::BITS - 2);
pub(super) const BACK: usize = 1 << (usize::BITS - 3);

pub(super) fn plain(id: usize) -> usize {
    id & !(FRONT | BACK)
}

/// Put a block back together where its two parts meet.
pub(super) fn glue(word: Vec<Item>) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    for item in word {
        let same = |one: &[usize], b: &usize| one.iter().all(|a| a == b);
        let whole = match (out.last(), &item) {
            (Some(Item::One(a)), Item::Many(b)) if b & FRONT != 0 && same(a, b) => plain(*b),
            (Some(Item::Many(a)), Item::One(b)) if a & BACK != 0 && same(b, a) => plain(*a),
            _ => {
                out.push(item);
                continue;
            }
        };
        *out.last_mut().unwrap() = Item::Many(whole);
    }
    out
}

// The first entry of a word and the rest, or the last one. None if the
// word may be empty.
fn end(word: &[Item], side: usize, width: usize) -> Option<(Vec<usize>, Vec<Item>)> {
    let front = side == FRONT;
    let (item, rest) = if front {
        word.split_first()?
    } else {
        word.split_last()?
    };
    let (atoms, left) = match item {
        Item::One(atoms) => (atoms.clone(), None),
        Item::Many(b) if plain(*b) == *b => (vec![b | side; width], Some(Item::Many(b | side))),
        Item::Many(_) => return None,
    };
    let rest = if front {
        left.into_iter().chain(rest.iter().cloned()).collect()
    } else {
        rest.iter().cloned().chain(left).collect()
    };
    Some((atoms, rest))
}

// Whether nothing shows that a word has an entry.
fn hollow(word: &[Item]) -> bool {
    word.iter()
        .all(|i| matches!(i, Item::Many(b) if plain(*b) != *b))
}

impl Val {
    pub fn word(&self) -> Option<Vec<Item>> {
        match self {
            Word(w, _) => Some(w.clone()),
            _ => None,
        }
    }

    // The fields of an entry, or a single one.
    pub fn atoms(&self) -> Option<Vec<usize>> {
        match self {
            Atom(a) => Some(vec![*a]),
            Record(fields) => {
                let atom = |f: &Val| match f {
                    Atom(a) => Some(*a),
                    _ => None,
                };
                fields.iter().map(atom).collect()
            }
            _ => None,
        }
    }

    pub fn replace(&mut self, block: usize, with: &[Item]) {
        let side = |id: usize| {
            let width = with.iter().find_map(|i| match i {
                Item::One(atoms) => Some(atoms.len()),
                _ => None,
            });
            end(with, id - plain(id), width.unwrap_or(1)).expect("a block is not empty")
        };
        let atom = |a: &mut usize| {
            if plain(*a) == block && *a != block {
                *a = side(*a).0[0];
            }
        };
        match self {
            Word(w, _) | List(w) => {
                let mut out = Vec::new();
                for item in w.drain(..) {
                    match item {
                        Item::Many(id) if id == block => out.extend(with.iter().cloned()),
                        Item::Many(id) if plain(id) == block => out.extend(side(id).1),
                        Item::One(mut atoms) => {
                            atoms.iter_mut().for_each(atom);
                            out.push(Item::One(atoms));
                        }
                        item => out.push(item),
                    }
                }
                *w = glue(out);
            }
            Atom(a) => atom(a),
            Entry(atoms) => atoms.iter_mut().for_each(atom),
            Record(fields) => fields.iter_mut().for_each(|v| v.replace(block, with)),
            _ => {}
        }
    }

    pub fn letters(&mut self, see: &mut impl FnMut(&mut usize)) {
        match self {
            Atom(a) => see(a),
            Entry(atoms) => atoms.iter_mut().for_each(see),
            Word(w, _) | List(w) => {
                for item in w {
                    match item {
                        Item::One(atoms) => atoms.iter_mut().for_each(&mut *see),
                        Item::Many(id) => see(id),
                    }
                }
            }
            Record(fields) => fields.iter_mut().for_each(|v| v.letters(see)),
            _ => {}
        }
    }

    // Sizes are never part of a law. Only the word is.
    pub fn agrees(&self, goal: &Val) -> bool {
        match (self, goal) {
            (Word(a, _), Word(b, _)) => a == b,
            _ => self == goal,
        }
    }

    pub fn join(&self, other: &Val) -> Option<Val> {
        match (self, other) {
            (List(a), List(b)) => Some(List(glue([&a[..], b].concat()))),
            (Num(a, b, x), Num(c, d, y)) => {
                let mut z = [&x[..], y].concat();
                z.sort_unstable();
                Some(Num(a + c, b + d, z))
            }
            _ => None,
        }
    }
}

// A variant, its size as written, and as a chain of folds.
type Step = (String, String, Vec<(Fold, Part)>);

/// A size computed from the sizes of the children, one step per variant.
/// Both operations are monotone, so bounds map to bounds.
pub(super) struct Measure {
    pub name: String,
    pub base: i32,
    steps: Vec<Step>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Fold {
    Maximum,
    Sum,
}

pub(super) enum Part {
    Child(usize),
    Number(i32),
}

impl Measure {
    pub fn folds(&self, tag: &str) -> &[(Fold, Part)] {
        let step = self.steps.iter().find(|(t, ..)| t == tag);
        step.map_or(&[], |(_, _, folds)| folds)
    }

    fn step(text: &str, children: &[&str]) -> Option<Vec<(Fold, Part)>> {
        let part = |s: &str| {
            if let Ok(n) = s.parse::<u16>() {
                return Some(Part::Number(n.into()));
            }
            let name = s.strip_prefix("F(")?.strip_suffix(')')?;
            children.iter().position(|c| *c == name).map(Part::Child)
        };
        let mut parts = text.split(" -> ");
        let mut out = vec![(Fold::Sum, part(parts.next()?)?)];
        for step in parts {
            let (name, arg) = step.strip_suffix(')')?.split_once('(')?;
            let fold = match name {
                "Maximum" => Fold::Maximum,
                "Sum" => Fold::Sum,
                _ => return None,
            };
            out.push((fold, part(arg)?));
        }
        Some(out)
    }
}

type View = (String, Option<Vec<Option<String>>>);

/// Where a variant keeps the factors of its word: a child, or the
/// fields of an entry.
pub(super) enum Place {
    Child(usize),
    Entry(Vec<usize>),
}

pub(super) struct Types {
    defs: Vec<(String, String)>,
    pub carrier: String,
    // Variants in declared order. A factor is a child or the entry.
    pub views: Vec<View>,
    pub entry: Vec<String>,
    pub sort: Option<usize>,
    pub gap: Option<i32>,
    pub measure: Option<Measure>,
}

impl Types {
    pub fn new(
        defs: &BTreeMap<&str, &str>,
        carrier: &str,
        laws: &[(&str, &str)],
    ) -> Result<Self, String> {
        let mut t = Types {
            defs: defs
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
            carrier: stem(carrier).into(),
            views: vec![],
            entry: vec![],
            sort: None,
            gap: None,
            measure: None,
        };
        let mut laws: BTreeMap<_, _> = laws.iter().copied().collect();
        let sum = defs[carrier];
        for variant in sum.split(" + ") {
            let tag = stem(variant);
            let word = laws.remove(tag).ok_or(format!("{tag} denotes no word"))?;
            let mut fields = t.fields(variant).unwrap_or_default();
            if word == "[]" {
                if !fields.is_empty() {
                    return Err(format!("{tag} would forget its fields"));
                }
                t.views.push((tag.into(), None));
                continue;
            }
            let mut take = |name: &str| {
                let i = fields.iter().position(|f| stem(f) == name);
                i.map(|i| fields.remove(i))
                    .ok_or(format!("{tag} has no unused field {name}"))
            };
            let mut factors = Vec::new();
            for factor in word.split(" ++ ") {
                let inner = factor.strip_prefix('[').and_then(|s| s.strip_suffix(']'));
                let Some(names) = inner else {
                    let child = take(factor)?;
                    if t.root(&child) != t.carrier {
                        return Err(format!("{factor} is not a child"));
                    }
                    factors.push(Some(child));
                    continue;
                };
                let entry = names
                    .split(" * ")
                    .map(&mut take)
                    .collect::<Result<Vec<_>, _>>()?;
                if !t.entry.is_empty() && t.entry != entry {
                    return Err("variants disagree on the entry".into());
                }
                t.entry = entry;
                factors.push(None);
            }
            t.views.push((tag.into(), Some(factors)));
        }
        if t.entry.is_empty() {
            return Err("no variant holds an entry".into());
        }
        if let Some(key) = laws.remove("Ascending") {
            let i = t.entry.iter().position(|f| stem(f) == key);
            t.sort = Some(i.ok_or("the order needs a field of the entry")?);
        }
        if let Some(gap) = laws.remove("MaxGap") {
            t.gap = Some(
                gap.parse()
                    .ok()
                    .filter(|g| *g > 0)
                    .ok_or("expected a positive gap")?,
            );
        }
        match laws.first_key_value() {
            Some((law, _)) => Err(format!("unknown invariant {law}")),
            None => Ok(t),
        }
    }

    fn def(&self, name: &str) -> Option<&str> {
        let def = self.defs.iter().find(|(full, _)| stem(full) == name);
        def.map(|(_, body)| body.as_str())
    }

    pub fn full(&self, name: &str) -> String {
        let def = self.defs.iter().find(|(full, _)| stem(full) == name);
        def.map_or(name, |(full, _)| full).into()
    }

    pub fn root(&self, ty: &str) -> String {
        if ty.starts_with("List<") || ty.starts_with("Option<") {
            return ty.into();
        }
        match self.def(stem(ty)) {
            Some(body) if body.contains(" + ") || body.contains(" * ") => stem(ty).into(),
            Some(body) => self.root(body),
            None => ty.into(),
        }
    }

    pub fn same(&self, a: &str, b: &str) -> bool {
        self.root(a) == self.root(b)
    }

    pub fn fields(&self, ty: &str) -> Option<Vec<String>> {
        let body = self.def(&self.root(ty))?;
        body.contains(" * ")
            .then(|| body.split(" * ").map(String::from).collect())
    }

    pub fn is_open(&self, ty: &str) -> bool {
        self.root(ty) == self.carrier
    }

    pub fn variant(&self, ty: &str) -> Option<&[Option<String>]> {
        let root = self.root(ty);
        let view = self.views.iter().find(|(tag, _)| *tag == root)?;
        view.1.as_deref()
    }

    pub fn is_carrier(&self, ty: &str) -> bool {
        self.is_open(ty) || self.variant(ty).is_some()
    }

    pub fn is_atom(&self, ty: &str) -> bool {
        self.entry.iter().any(|e| self.same(e, ty))
    }

    pub fn sort_type(&self) -> String {
        self.entry[self.sort.unwrap_or(0)].clone()
    }

    pub fn fresh(&self, ty: &str, id: usize) -> Option<Val> {
        if self.is_atom(ty) {
            return Some(Atom(id));
        }
        let fields = self.fields(ty)?;
        fields
            .iter()
            .all(|f| self.is_atom(f))
            .then(|| Record(vec![Atom(id); fields.len()]))
    }

    fn is_measure(&self, ty: &str) -> bool {
        self.measure.as_ref().is_some_and(|m| m.name == stem(ty))
    }

    // Fields the author of a construction has to supply. A field typed
    // as the measure caches it and follows from the others.
    pub fn given(&self, name: &str) -> Vec<String> {
        let mut fields = self.fields(name).unwrap_or_default();
        if self.variant(name).is_some() {
            fields.retain(|f| !self.is_measure(f));
        }
        fields
    }

    pub fn places(&self, tag: &str) -> Vec<Place> {
        let fields = self.fields(tag).unwrap_or_default();
        let at = |ty: &String| fields.iter().position(|f| f == ty).expect("a field");
        let place = |factor: &Option<String>| match factor {
            Some(child) => Place::Child(at(child)),
            None => Place::Entry(self.entry.iter().map(at).collect()),
        };
        let factors = self.variant(tag).unwrap_or_default();
        factors.iter().map(place).collect()
    }

    pub fn cache(&self, name: &str) -> Option<usize> {
        self.variant(name)?;
        self.fields(name)?.iter().position(|f| self.is_measure(f))
    }

    pub fn cached(
        &self,
        name: &str,
        inputs: &[String],
        args: &[String],
    ) -> Option<(usize, String)> {
        let m = self.measure.as_ref()?;
        let (_, text, _) = m.steps.iter().find(|(tag, ..)| tag == stem(name))?;
        let at = self.cache(name)?;
        let mut text = text.clone();
        for (ty, arg) in inputs.iter().zip(args) {
            text = text.replace(&format!("F({})", stem(ty)), &format!("{arg} -> {}", m.name));
        }
        Some((at, format!("{text} -> {}", m.name)))
    }

    // Bounds on a node from those of its children, in the order of the
    // word. None if the children may break the balance.
    pub fn step(&self, tag: &str, children: &[(i32, i32)]) -> Option<(i32, i32)> {
        if let Some(gap) = self.gap {
            let low = children.iter().map(|c| c.0).min().unwrap_or(0);
            let high = children.iter().map(|c| c.1).max().unwrap_or(0);
            // Opposite bounds of a single child are not a difference.
            let far = high - low > gap;
            if far && children.len() == 2 {
                let (a, b) = (children[0], children[1]);
                if a.1 - b.0 > gap || b.1 - a.0 > gap {
                    return None;
                }
            } else if far && children.len() > 2 {
                return None;
            }
        }
        let steps = &self.measure.as_ref()?.steps;
        let (_, _, folds) = steps.iter().find(|(t, ..)| t == tag)?;
        let mut acc = (0, 0);
        for (fold, part) in folds {
            let arg = match part {
                Part::Child(i) => children[*i],
                Part::Number(n) => (*n, *n),
            };
            acc = match fold {
                Fold::Maximum => (acc.0.max(arg.0), acc.1.max(arg.1)),
                Fold::Sum => ((acc.0 + arg.0).min(FAR), (acc.1 + arg.1).min(FAR)),
            };
        }
        Some(acc)
    }

    // Name the parts of a cut word. Try every size the children can have
    // under the invariant and the size of the whole.
    pub fn assemble(
        &self,
        tag: &str,
        factors: &[Option<String>],
        parts: &[Val],
        h: Option<(i32, i32)>,
    ) -> Vec<Val> {
        let mut sizes: Vec<Vec<(i32, i32)>> = vec![vec![]];
        if let (Some((top, _)), Some(m)) = (h, &self.measure) {
            for part in parts {
                let Word(w, _) = part else { continue };
                let range = if w.is_empty() {
                    m.base..m.base + 1
                } else {
                    m.base + 1..top
                };
                let more = |s: &Vec<_>| {
                    let s = s.clone();
                    range.clone().map(move |h| [&s[..], &[(h, h)]].concat())
                };
                sizes = sizes.iter().flat_map(more).collect();
            }
            sizes.retain(|s| self.step(tag, s) == h);
        }
        let fields = self.fields(tag).unwrap();
        let build = |sizes: Vec<(i32, i32)>| {
            let value = |field: &String| {
                if self.is_measure(field) {
                    let (lo, hi) = h.unwrap();
                    return Num(lo, hi, vec![]);
                }
                let mut size = sizes.iter();
                for (factor, part) in factors.iter().zip(parts) {
                    match (factor, part) {
                        (Some(c), Word(w, _)) => {
                            let h = size.next().copied();
                            if c == field {
                                return Word(w.clone(), h);
                            }
                        }
                        (None, Entry(atoms)) => {
                            if let Some(i) = self.entry.iter().position(|e| e == field) {
                                return Atom(atoms[i]);
                            }
                        }
                        _ => {}
                    }
                }
                unreachable!("the view uses every field")
            };
            Record(fields.iter().map(value).collect())
        };
        sizes.into_iter().map(build).collect()
    }

    pub fn make(&self, name: &str, args: &[Val]) -> Option<Val> {
        let Some(factors) = self.variant(name) else {
            return Some(Record(args.to_vec()));
        };
        let given = self.given(name);
        let arg = |ty: &String| given.iter().position(|g| g == ty).map(|i| &args[i]);
        let mut word = Vec::new();
        let mut sizes = Vec::new();
        for factor in factors {
            match factor {
                Some(child) => {
                    let Word(w, h) = arg(child)? else { return None };
                    word.extend(w.iter().cloned());
                    if let Some(h) = h {
                        sizes.push(*h);
                    }
                }
                None => {
                    let atoms = self.entry.iter().map(|e| match arg(e)? {
                        Atom(a) => Some(*a),
                        _ => None,
                    });
                    word.push(Item::One(atoms.collect::<Option<_>>()?));
                }
            }
        }
        let h = match self.measure {
            // Without sizes only the word is wanted.
            Some(_) if !sizes.is_empty() => Some(self.step(stem(name), &sizes)?),
            _ => None,
        };
        Some(Word(glue(word), h))
    }

    // What a word alone tells about its size.
    pub fn free_size(&self, value: &Val) -> (i32, i32) {
        match (value, &self.measure) {
            (Word(w, _), Some(m)) if w.is_empty() => (m.base, m.base),
            (Word(w, _), Some(m)) if hollow(w) => (m.base, FAR),
            (Word(..), Some(m)) => (m.base + 1, FAR),
            _ => (0, 0),
        }
    }

    fn unsized_word(&self, word: Vec<Item>) -> Val {
        let word = Word(glue(word), None);
        let h = self.measure.as_ref().map(|_| self.free_size(&word));
        Word(word.word().unwrap(), h)
    }

    // The word denoted by an argument, given open or whole.
    pub fn whole(&self, ty: &str, value: &Val) -> Val {
        match value {
            Record(fields) if self.variant(ty).is_some() => {
                let names = self.fields(ty).unwrap();
                let given = self.given(ty);
                let kept = names.iter().zip(fields).filter(|(n, _)| given.contains(n));
                let args = kept.map(|(_, v)| v.clone()).collect::<Vec<_>>();
                self.make(ty, &args).expect("an open value is valid")
            }
            v => v.clone(),
        }
    }

    pub fn valid(&self, value: &Val, letters: &[Letter]) -> bool {
        let (Word(word, _), Some(sort)) = (value, self.sort) else {
            return true;
        };
        let rank = |item: &Item| match item {
            Item::One(atoms) => letters[plain(atoms[sort])].rank,
            Item::Many(id) => letters[plain(*id)].rank,
        };
        word.windows(2).all(|w| rank(&w[0]) < rank(&w[1]))
    }

    pub fn literals(&self, out: &str, law: &Law) -> Vec<String> {
        let root = self.root(out);
        if root == self.carrier {
            let empty = self.views.iter().filter(|(_, v)| v.is_none());
            return empty.map(|(tag, _)| format!("{tag}()")).collect();
        }
        match (root.as_str(), law) {
            ("Bool", _) => vec!["False()".into(), "True()".into()],
            ("Int", Law::Weight(n)) if *n > 0 => vec!["0".into(), n.to_string()],
            ("Int", Law::Weight(_)) => vec!["0".into()],
            ("Int", _) => self.measure.iter().map(|m| m.base.to_string()).collect(),
            (s, _) if s.starts_with("List<") => vec!["List()".into()],
            (s, _) if s.starts_with("Option<") => vec!["None()".into()],
            _ => vec![],
        }
    }

    pub fn literal(&self, s: &str, out: &str) -> Val {
        match s {
            "False()" => Flag(false),
            "True()" => Flag(true),
            "List()" => List(vec![]),
            "None()" => Maybe(None),
            _ if self.is_open(out) => self.unsized_word(vec![]),
            n => {
                let n = n.parse().expect("a numeral");
                Num(n, n, vec![])
            }
        }
    }

    // Constructors that yield a result of this type.
    pub fn makers(&self, out: &str, ops: &[Op]) -> Vec<(String, Vec<String>, String)> {
        if self.is_open(out) {
            // A derived constructor already fills the cache.
            let filled = |tag: &str| {
                let fills = |op: &Op| matches!(&op.law, Law::Whole(Rhs::Make(t)) if t == tag);
                ops.iter().any(fills)
            };
            let full = self.views.iter();
            let full = full.filter(|(tag, v)| v.is_some() && !filled(tag));
            return full
                .map(|(tag, _)| (self.full(tag), self.given(tag), self.full(&self.carrier)))
                .collect();
        }
        match self.fields(out) {
            Some(fields) if self.variant(out).is_none() => vec![(out.into(), fields, out.into())],
            _ => vec![],
        }
    }

    // Types a value can travel under, its own first.
    pub fn aliases(&self, ty: &str) -> Vec<String> {
        let mut out = vec![ty.to_string()];
        if self.is_open(ty) {
            out.push(self.full(&self.carrier));
        }
        out.extend(
            self.defs
                .iter()
                .map(|(t, _)| t.clone())
                .filter(|t| self.same(t, ty)),
        );
        out
    }

    pub fn products(&self) -> Vec<(String, Vec<String>)> {
        let all = self.defs.iter().filter_map(|(ty, _)| {
            let fields = self.fields(ty)?;
            let atoms = fields.iter().all(|f| self.is_atom(f));
            atoms.then(|| (ty.clone(), fields))
        });
        all.collect()
    }

    // The carrier itself and a bare parameter accept their aliases.
    pub fn loose<'a>(&self, ty: &'a str) -> &'a str {
        if self.def(stem(ty)).is_none() || stem(ty) == self.carrier {
            ""
        } else {
            ty
        }
    }
}

#[derive(Clone, Debug)]
pub(super) enum Factor {
    Name(String),
    Entry(Vec<String>),
}

pub(super) enum Rhs {
    Flag(bool),
    Just(String, String),
    Make(String),
    Nothing,
    Word(Vec<Factor>),
}

pub(super) enum Law {
    Whole(Rhs),
    Cases(Vec<(Vec<Factor>, Rhs)>),
    // A homomorphism, by the image of an entry: one of its fields, or
    // all of it.
    List { flip: bool, field: Option<usize> },
    // By the weight of an entry.
    Weight(usize),
    Measure,
}

pub(super) struct Op {
    generics: String,
    pub inputs: Vec<String>,
    pub output: String,
    pub ordered: bool,
    pub law: Law,
}

fn factors(s: &str) -> Result<Vec<Factor>, String> {
    if s == "[]" {
        return Ok(vec![]);
    }
    s.split(" ++ ")
        .map(|part| {
            let inner = part.strip_prefix('[').and_then(|s| s.strip_suffix(']'));
            let names = inner.unwrap_or(part).split(" * ").map(String::from);
            let names = names.collect::<Vec<_>>();
            if !names.iter().all(|n| super::identifier(n)) || inner.is_none() && names.len() != 1 {
                return Err(format!("expected a word, found {part}"));
            }
            Ok(match inner {
                Some(_) => Factor::Entry(names),
                None => Factor::Name(names[0].clone()),
            })
        })
        .collect()
}

fn rhs(s: &str) -> Result<Rhs, String> {
    Ok(match s {
        "False()" => Rhs::Flag(false),
        "True()" => Rhs::Flag(true),
        "None()" => Rhs::Nothing,
        _ => {
            if let Some((entry, field)) = s
                .strip_prefix("Some(")
                .and_then(|s| s.strip_suffix(')'))
                .and_then(|s| s.split_once('.'))
            {
                Rhs::Just(entry.into(), field.into())
            } else if let Some((tag, _)) = s.split_once('(') {
                Rhs::Make(tag.into())
            } else {
                Rhs::Word(factors(s)?)
            }
        }
    })
}

enum Bound {
    Word(Vec<Item>),
    Entry(Vec<usize>),
}
type Bounds = BTreeMap<String, Bound>;

impl Op {
    pub fn parse(
        types: &mut Types,
        input: &str,
        output: &str,
        laws: &[(&str, &str)],
    ) -> Result<Self, String> {
        let (generics, inputs) = input
            .split_once(">(")
            .and_then(|(g, i)| Some((g, i.strip_suffix(')')?)))
            .ok_or("expected a generic constructor")?;
        let inputs = match inputs {
            "Unit" => vec![],
            s => s.split(" * ").map(String::from).collect(),
        };
        let get = |lhs: &str| {
            let mut found = laws.iter().filter(|(l, _)| *l == lhs);
            match (found.next(), found.next()) {
                (Some((_, r)), None) => Some(*r),
                _ => None,
            }
        };
        let entry = types
            .entry
            .iter()
            .map(|e| stem(e))
            .collect::<Vec<_>>()
            .join(" * ");
        let steps = types
            .views
            .iter()
            .map(|(tag, view)| Some((tag, view, get(&format!("F({tag})"))?)));
        let steps = steps.collect::<Option<Vec<_>>>();
        let law = if let Some(steps) = steps.filter(|s| s.len() == laws.len()) {
            let mut measure = Measure {
                name: stem(output).into(),
                base: 0,
                steps: vec![],
            };
            for (tag, view, text) in steps {
                let Some(factors) = view else {
                    measure.base = text
                        .parse()
                        .map_err(|_| "expected the size of an empty value")?;
                    continue;
                };
                let children = factors
                    .iter()
                    .flatten()
                    .map(|c| stem(c))
                    .collect::<Vec<_>>();
                let step = Measure::step(text, &children).ok_or(format!("{text} is not a size"))?;
                if !types.fields(tag).unwrap().iter().any(|f| f == output) {
                    return Err("a measure must be cached by its type".into());
                }
                measure.steps.push((tag.clone(), text.into(), step));
            }
            if types.measure.replace(measure).is_some() {
                return Err("two measures of one type".into());
            }
            Law::Measure
        } else if let (Some(point), Some(join), 2) =
            (get(&format!("F([{entry}])")), get("F(A ++ B)"), laws.len())
        {
            let (list, flip) = match join {
                "F(A) ++ F(B)" => (true, false),
                "F(B) ++ F(A)" => (true, true),
                "F(A) + F(B)" => (false, false),
                _ => return Err("expected both factors exactly once".into()),
            };
            if list {
                let image = point.strip_prefix('[').and_then(|s| s.strip_suffix(']'));
                let field = types.entry.iter().position(|e| Some(stem(e)) == image);
                let root = types.root(output);
                let element = root.strip_prefix("List<").and_then(|s| s.strip_suffix('>'));
                let element = element.ok_or("expected a list")?;
                let fits = match field {
                    Some(i) => element == types.entry[i],
                    None => {
                        let fields = types.fields(element);
                        image == Some(&entry) && fields.as_ref() == Some(&types.entry)
                    }
                };
                if !fits {
                    return Err("the image must match the element type".into());
                }
                Law::List { flip, field }
            } else {
                if types.root(output) != "Int" {
                    return Err("a weight needs an integer".into());
                }
                Law::Weight(point.parse().map_err(|_| "expected a natural weight")?)
            }
        } else if let [("F", r)] = laws {
            Law::Whole(rhs(r)?)
        } else {
            let cases = laws.iter().map(|(l, r)| {
                let pattern = l.strip_prefix("F(").and_then(|s| s.strip_suffix(')'));
                Ok((factors(pattern.ok_or("expected F(word)")?)?, rhs(r)?))
            });
            Law::Cases(cases.collect::<Result<_, String>>()?)
        };
        Ok(Op {
            generics: format!("{generics}>"),
            ordered: types.sort.is_some() && {
                let key = types.root(&types.sort_type());
                generics.contains(&format!("{key}: Ord"))
            },
            inputs,
            output: output.into(),
            law,
        })
    }

    pub fn name(&self) -> &str {
        let out = self.output.strip_prefix("Option<").unwrap_or(&self.output);
        stem(out)
    }

    pub fn head(&self, inputs: &[String]) -> String {
        let inputs = if inputs.is_empty() {
            "Unit".into()
        } else {
            inputs.join(" * ")
        };
        format!("{}({inputs}) => {}", self.generics, self.output)
    }

    pub fn carriers(&self, types: &Types) -> usize {
        self.inputs.iter().filter(|t| types.is_carrier(t)).count()
    }

    fn brackets(&self) -> impl Iterator<Item = &str> {
        let cases = match &self.law {
            Law::Cases(cases) => cases.as_slice(),
            _ => &[],
        };
        let all = cases.iter().flat_map(|(p, _)| p);
        all.filter_map(|f| match f {
            Factor::Entry(names) => Some(names[0].as_str()),
            _ => None,
        })
    }

    pub fn query(&self) -> bool {
        self.brackets().any(|n| n == "Equal")
    }
}

impl Law {
    pub fn apply(
        &self,
        types: &Types,
        op: &Op,
        args: &[Val],
        letters: &[Letter],
        query: Option<usize>,
    ) -> Result<Val, String> {
        let mut names = Bounds::new();
        let mut word = None;
        let mut size = None;
        let mut key = None;
        for (ty, arg) in op.inputs.iter().zip(args) {
            let bound = match types.whole(ty, arg) {
                Word(w, h) => {
                    word = Some(w.clone());
                    size = h;
                    Bound::Word(w)
                }
                Atom(a) => {
                    key = Some(a);
                    Bound::Entry(vec![a])
                }
                Record(fields) => {
                    let atoms = Record(fields).atoms().ok_or("messages hold atoms")?;
                    key = atoms.get(types.sort.unwrap_or(0)).copied();
                    Bound::Entry(atoms)
                }
                _ => return Err("unexpected argument".into()),
            };
            names.insert(stem(ty).into(), bound);
        }
        match self {
            Law::Whole(Rhs::Make(tag)) => {
                let given = types.given(tag);
                let args = given.iter().map(|g| {
                    let i = op.inputs.iter().position(|t| t == g);
                    i.map(|i| args[i].clone())
                });
                let args = args.collect::<Option<Vec<_>>>().ok_or("missing field")?;
                types.make(tag, &args).ok_or("outside the invariant".into())
            }
            Law::Whole(rhs) => rhs.image(types, op, &names),
            Law::Measure => {
                let (lo, hi) = size.ok_or("nothing to measure")?;
                Ok(Num(lo, hi, vec![]))
            }
            Law::List { flip, field } => {
                let mut word = word.ok_or("nothing to fold")?;
                if *flip {
                    word.reverse();
                }
                let point = |item| match (item, field) {
                    (Item::One(atoms), Some(i)) => Item::One(vec![atoms[*i]]),
                    (item, _) => item,
                };
                Ok(List(word.into_iter().map(point).collect()))
            }
            Law::Weight(n) => {
                let mut total = Num(0, 0, vec![]);
                for item in word.ok_or("nothing to fold")? {
                    let part = match item {
                        Item::One(_) => Num(*n as i32, *n as i32, vec![]),
                        Item::Many(b) => Num(0, 0, vec![b; *n]),
                    };
                    total = total.join(&part).unwrap();
                }
                Ok(total)
            }
            Law::Cases(cases) => {
                let word = word.ok_or("nothing to match")?;
                let mut hits = Vec::new();
                for (pattern, rhs) in cases {
                    if let Some(found) = op.matches(types, pattern, &word, letters, key, query)? {
                        hits.push((found, rhs));
                    }
                }
                if hits.len() != 1 {
                    return Err(format!("{} laws cover {word:?}", hits.len()));
                }
                let (found, rhs) = hits.pop().unwrap();
                for (name, bound) in found {
                    if names.insert(name.clone(), bound).is_some() {
                        return Err(format!("{name} is bound twice"));
                    }
                }
                rhs.image(types, op, &names)
            }
        }
    }
}

impl Op {
    fn matches(
        &self,
        types: &Types,
        pattern: &[Factor],
        word: &[Item],
        letters: &[Letter],
        key: Option<usize>,
        query: Option<usize>,
    ) -> Result<Option<Bounds>, String> {
        use Factor::{Entry as Point, Name};
        let part = |w: &[Item]| Bound::Word(w.to_vec());
        let id = |item: &Item| match item {
            Item::One(atoms) => plain(atoms[0]),
            Item::Many(id) => plain(*id),
        };
        // Position of the entry equal to the query, if any.
        let find = || {
            let key = key.ok_or("no key to compare")?;
            if self.ordered {
                let rank = |item: &Item| letters[id(item)].rank.cmp(&letters[plain(key)].rank);
                let at = word.partition_point(|i| rank(i).is_lt());
                let hit = word.get(at).is_some_and(|i| rank(i).is_eq());
                return Ok::<_, String>((at, hit));
            }
            if Some(key) != query {
                return Err("nothing is known about this key".into());
            }
            for (i, item) in word.iter().enumerate() {
                match letters[id(item)].same {
                    Same::Yes => return Ok((i, true)),
                    Same::Any => return Err("undetermined".into()),
                    Same::No => {}
                }
            }
            Ok((word.len(), false))
        };
        let mut out = Bounds::new();
        match pattern {
            [Name(a), .., Name(b)] if !self.ordered && a == "Less" && b == "Greater" => {
                return Err("its laws compare keys, but none says they are in order".into());
            }
            [] if hollow(word) && !word.is_empty() => return Err("undetermined".into()),
            [] => return Ok(word.is_empty().then_some(out)),
            [Name(a), Name(b)] if (a.as_str(), b.as_str()) == ("Less", "Greater") => {
                let (i, hit) = find()?;
                if hit {
                    return Ok(None);
                }
                out.insert(a.clone(), part(&word[..i]));
                out.insert(b.clone(), part(&word[i..]));
            }
            [Name(a)] => {
                if self.query() && find()?.1 {
                    return Ok(None);
                }
                out.insert(a.clone(), part(word));
            }
            [Name(a), Point(e), Name(b)] if e.as_slice() == ["Equal"] && a != b => {
                if self.ordered && (a.as_str(), b.as_str()) != ("Less", "Greater") {
                    return Err("order laws need an ordered key".into());
                }
                let (i, hit) = find()?;
                let (true, Some(Item::One(atoms))) = (hit, word.get(i)) else {
                    return Ok(None);
                };
                out.insert(a.clone(), part(&word[..i]));
                out.insert("Equal".into(), Bound::Entry(atoms.clone()));
                out.insert(b.clone(), part(&word[i + 1..]));
            }
            [Point(e), Name(rest)] | [Name(rest), Point(e)] if e.len() == 1 && e[0] != *rest => {
                if word.is_empty() {
                    return Ok(None);
                }
                let first = matches!(pattern[0], Point(_));
                let side = if first { FRONT } else { BACK };
                let found = end(word, side, types.entry.len());
                let (atoms, tail) = found.ok_or("undetermined")?;
                out.insert(e[0].clone(), Bound::Entry(atoms));
                out.insert(rest.clone(), part(&tail));
            }
            _ => return Err(format!("unsupported pattern {pattern:?}")),
        }
        Ok(Some(out))
    }
}

impl Rhs {
    fn image(&self, types: &Types, op: &Op, names: &Bounds) -> Result<Val, String> {
        let out = &op.output;
        let root = types.root(out);
        let word = match self {
            Rhs::Flag(b) if root == "Bool" => return Ok(Flag(*b)),
            Rhs::Nothing if root.starts_with("Option<") => return Ok(Maybe(None)),
            Rhs::Just(name, field) if root.starts_with("Option<") => {
                let i = types.entry.iter().position(|e| stem(e) == field);
                let (Some(i), Some(Bound::Entry(atoms))) = (i, names.get(name)) else {
                    return Err(format!("no field {field} of {name}"));
                };
                if root != format!("Option<{}>", types.entry[i]) {
                    return Err("the field must match the result".into());
                }
                return Ok(Maybe(Some(Box::new(Atom(atoms[i])))));
            }
            Rhs::Word(word) => word,
            _ => return Err("the image does not fit the result".into()),
        };
        if let ([Factor::Name(name)], Some(fields), false) =
            (word.as_slice(), types.fields(out), types.is_open(out))
        {
            let Some(Bound::Entry(atoms)) = names.get(name) else {
                return Err(format!("{name} is not an entry"));
            };
            if fields != types.entry {
                return Err("the result must have the fields of an entry".into());
            }
            return Ok(Record(atoms.iter().map(|a| Atom(*a)).collect()));
        }
        if !types.is_open(out) {
            return Err("the image does not fit the result".into());
        }
        let mut items = Vec::new();
        for factor in word {
            match factor {
                Factor::Name(name) => match names.get(name) {
                    Some(Bound::Word(w)) => items.extend(w.iter().cloned()),
                    _ => return Err(format!("{name} is not a word here")),
                },
                Factor::Entry(parts) => {
                    let mut atoms = Vec::new();
                    for name in parts {
                        match names.get(name) {
                            Some(Bound::Entry(a)) => atoms.extend(a),
                            _ => return Err(format!("{name} is not an entry here")),
                        }
                    }
                    if atoms.len() != types.entry.len() {
                        return Err(format!("{parts:?} is not a whole entry"));
                    }
                    items.push(Item::One(atoms));
                }
            }
        }
        Ok(types.unsized_word(items))
    }
}

/// Head, inputs, output and laws.
pub(super) type Spec<'a> = (&'a str, &'a str, &'a str, Vec<(&'a str, &'a str)>);

/// The operations derived from their laws, each with its plan, its text
/// and what it adds to the size of its tallest input.
#[derive(Default)]
pub(super) struct Library {
    pub ops: Vec<Op>,
    pub plans: Vec<Plan>,
    pub lifts: Vec<Vec<Size>>,
    code: Vec<Vec<String>>,
}

pub(super) fn derive(
    defs: &BTreeMap<&str, &str>,
    carrier: &str,
    view: &[(&str, &str)],
    specs: &[Spec],
) -> Result<Vec<String>, String> {
    let (_, library, lemmas) = library(defs, carrier, view, specs)?;
    Ok(library.serving(&lemmas))
}

const STUCK: &str = "no derivation within the search bounds";

pub(super) fn library(
    defs: &BTreeMap<&str, &str>,
    carrier: &str,
    view: &[(&str, &str)],
    specs: &[Spec],
) -> Result<(Types, Library, Vec<Lemma>), String> {
    let (types, pending) = read(defs, carrier, view, specs)?;
    // A node keeps its parts in order, and they are named for their place.
    // Nothing orders other inputs.
    let placed = |word: &[Factor]| {
        types.views.iter().filter_map(|(_, v)| v.as_ref()).any(|v| {
            let mut parts = v.iter();
            word.iter().all(|f| {
                parts.any(|part| match (f, part) {
                    (Factor::Name(name), Some(child)) => name == stem(child),
                    (Factor::Entry(_), None) => true,
                    _ => false,
                })
            })
        })
    };
    for (head, op) in &pending {
        if let (Some(_), Law::Whole(Rhs::Word(word))) = (types.sort, &op.law) {
            if word.len() > 1 && !placed(word) {
                return Err(format!(
                    "{head}: the result may be out of order or hold a key twice"
                ));
            }
        }
    }
    // Children of any sizes meet a bound on sizes only through an
    // operation that restores it. Without one the search is hopeless.
    let restores = |(_, op): &(&str, Op)| {
        matches!(op.law, Law::Whole(Rhs::Word(_))) && op.carriers(&types) == 2
    };
    let lemmas = invent(&types, carrier);
    let clash = lemmas.iter().any(|(name, ..)| defs.contains_key(&name[..]));
    if clash || types.gap.is_none() || pending.iter().any(restores) {
        match Library::find(&types, pending) {
            Err(e) if !clash && e.ends_with(STUCK) => {}
            found => return Ok((types, found?, vec![])),
        }
    }
    let mut defs = defs.clone();
    let mut all = specs.to_vec();
    for (name, body, (input, laws)) in &lemmas {
        defs.insert(name, body);
        let laws = laws.lines().filter_map(|l| l.split_once(" = "));
        all.push((name, input, name, laws.collect()));
    }
    let (types, pending) = read(&defs, carrier, view, &all)?;
    let library = Library::find(&types, pending)?;
    Ok((types, library, lemmas))
}

fn mentions(text: &str, name: &str) -> bool {
    let mut words = text.split(|c: char| !c.is_alphanumeric());
    words.any(|word| word == name)
}

/// Operations nobody asked for, from the view alone: fill a variant, join
/// its factors whatever their sizes, join two collections, and take the
/// first entry apart. Name, type, inputs and laws.
fn invent(types: &Types, carrier: &str) -> Vec<Lemma> {
    let generics = carrier.strip_prefix(&types.carrier).unwrap_or_default();
    let mut out = Vec::new();
    let mut add = |name: String, body: &str, inputs: &[String], laws: String| {
        let input = format!("{generics}({})", inputs.join(" * "));
        out.push((format!("{name}{generics}"), body.to_string(), (input, laws)));
    };
    let entry = types
        .entry
        .iter()
        .map(|e| stem(e))
        .collect::<Vec<_>>()
        .join(" * ");
    for (tag, view) in &types.views {
        let Some(factors) = view else { continue };
        let given = types.given(tag);
        let names = given
            .iter()
            .map(|g| stem(g))
            .collect::<Vec<_>>()
            .join(" * ");
        let word = factors.iter().map(|f| match f {
            Some(child) => stem(child).to_string(),
            None => format!("[{entry}]"),
        });
        let word = word.collect::<Vec<_>>().join(" ++ ");
        let children = factors.iter().flatten().cloned().collect::<Vec<_>>();
        if types.gap.is_some() && children.len() > 1 {
            add(
                format!("{tag}Built"),
                carrier,
                &given,
                format!("F = {tag}({names})"),
            );
            add(
                format!("{tag}Balanced"),
                carrier,
                &given,
                format!("F = {word}"),
            );
        }
        if let [a, b] = &children[..] {
            let join = format!("{}Joined", types.carrier);
            if factors.len() > 2 {
                add(
                    join,
                    carrier,
                    &children,
                    format!("F = {} ++ {}", stem(a), stem(b)),
                );
            }
        }
        if factors.len() > 1 && factors.contains(&None) {
            let (first, rest) = (format!("{tag}First"), format!("{tag}Rest"));
            let fields = types.entry.join(" * ");
            add(first, &fields, &[types.full(tag)], "F([A] ++ B) = A".into());
            let rests = "F([]) = []\nF([A] ++ B) = B".to_string();
            add(rest, carrier, &[carrier.to_string()], rests);
        }
    }
    out
}

pub(super) type Lemma = (String, String, (String, String));

type Pending<'a> = Vec<(&'a str, Op)>;

fn read<'a>(
    defs: &BTreeMap<&str, &str>,
    carrier: &str,
    view: &[(&str, &str)],
    specs: &[Spec<'a>],
) -> Result<(Types, Pending<'a>), String> {
    let mut types = Types::new(defs, carrier, view)?;
    let mut pending = Vec::new();
    for (head, input, output, laws) in specs {
        let op = Op::parse(&mut types, input, output, laws).map_err(|e| format!("{head}: {e}"))?;
        pending.push((*head, op));
    }
    if types.gap.is_some() && types.measure.is_none() {
        return Err("a gap needs a measure".into());
    }
    // Search order, not a dependency list. An operation that compares
    // keys cannot serve one that does not, and a join serves the rest.
    pending.sort_by_key(|(_, op)| {
        let fills = matches!(op.law, Law::Whole(Rhs::Make(_)));
        (!fills, op.query(), std::cmp::Reverse(op.carriers(&types)))
    });
    Ok((types, pending))
}

impl Library {
    // The text of what was asked and of the lemmas it rests on.
    fn serving(self, lemmas: &[Lemma]) -> Vec<String> {
        let invented = |op: &Op| lemmas.iter().any(|(name, ..)| *name == op.output);
        let ops = &self.ops;
        let mut used = (0..ops.len())
            .filter(|&i| !invented(&ops[i]))
            .collect::<BTreeSet<_>>();
        loop {
            let calls = used.iter().flat_map(|&i| self.plans[i].operations());
            let more = calls.chain(used.iter().copied()).collect::<BTreeSet<_>>();
            if more == used {
                break;
            }
            used = more;
        }
        let mut out = Vec::new();
        for i in used {
            out.extend(self.code[i].iter().cloned());
        }
        // The name of one that does not serve may still tell two arguments
        // of a type apart.
        for (name, body, _) in lemmas {
            let named = |text: &String| mentions(text, stem(name));
            if out.iter().any(named) {
                out.push(format!("{name} = {body}\n\n"));
            }
        }
        out
    }

    /// An operation may use those already derived, so the order of
    /// discovery needs no declaration.
    fn find(types: &Types, mut pending: Pending) -> Result<Self, String> {
        let samples = trial::Samples::new(types);
        let mut all = Library::default();
        while !pending.is_empty() {
            let mut stuck = Vec::new();
            let before = pending.len();
            for (head, op) in pending {
                let works = |plan: &_, lift: &[_]| {
                    proof::prove(types, &all, &op, lift, plan).is_ok()
                        && trial::run(&samples, &all.ops, &all.plans, &op, plan).is_ok()
                };
                let found = induct::solve(types, &all.ops, &op, &BTreeSet::new(), works);
                match found.map_err(|e| format!("{head}: {e}"))? {
                    Some((plan, text, lift)) => {
                        all.code.push(text);
                        all.lifts.push(lift);
                        all.plans.push(plan);
                        all.ops.push(op);
                    }
                    None => stuck.push((head, op)),
                }
            }
            if stuck.len() == before {
                return Err(format!("{}: {STUCK}", stuck[0].0));
            }
            pending = stuck;
        }
        // Now that everything is known, look for faster plans.
        for i in 0..all.ops.len() {
            let steps = |plan: &_| trial::run(&samples, &all.ops, &all.plans, &all.ops[i], plan);
            let faster = |plan: &_, lift: &[_]| {
                proof::prove(types, &all, &all.ops[i], lift, plan).is_ok()
                    && steps(plan).is_ok_and(|n| steps(&all.plans[i]).is_ok_and(|old| n < old))
            };
            let found = induct::delegate(types, &all.ops, &all.plans, i, faster)?;
            if let Some((plan, text, lift)) = found {
                all.plans[i] = plan;
                all.lifts[i] = lift;
                all.code[i] = text;
            }
        }
        Ok(all)
    }
}
