//! What a datatype denotes and what an operation promises. A view gives
//! the word of each variant and the invariants of the type, once for all of
//! its operations. A law is read as a function on words, so that it can be
//! run on an argument as well as on a goal.
use super::induct::{Plan, Size};
use super::{held, induct, proof, stem, trial, Defs};
use crate::ast::{self, Expr, FunctionDef, TypeDef, TypeExpr};
use crate::made::{int, make, named, parts, passage, ty, var};
use std::collections::{BTreeMap, BTreeSet};

pub const FAR: i32 = 1 << 20;

/// Exposed entry (one letter per field) or an opaque nonempty block.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Item {
    One(Vec<usize>),
    Many(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Same {
    No,
    Yes,
    Any,
}

/// `same` is equality with the query when only equality is available.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Letter {
    pub rank: i64,
    pub span: i64,
    pub same: Same,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Val {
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
pub const FRONT: usize = 1 << (usize::BITS - 2);
pub const BACK: usize = 1 << (usize::BITS - 3);

pub fn plain(id: usize) -> usize {
    id & !(FRONT | BACK)
}

/// Put a block back together where its two parts meet.
pub fn glue(word: Vec<Item>) -> Vec<Item> {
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

/// A size computed from the sizes of the children, one step per variant.
/// Both operations are monotone, so bounds map to bounds.
#[derive(Clone, Debug, PartialEq)]
pub struct Measure {
    pub name: String,
    pub base: i32,
    /// A variant, and its size as a chain of folds.
    pub steps: Vec<(String, Vec<(Fold, Part)>)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fold {
    Maximum,
    Sum,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    /// One of the children, in the order of the word.
    Child(usize),
    Number(i32),
}

impl Measure {
    pub fn folds(&self, tag: &str) -> Option<&[(Fold, Part)]> {
        let step = self.steps.iter().find(|(t, _)| t == tag);
        step.map(|(_, folds)| &folds[..])
    }
}

/// What a carrier denotes: the word of each variant, the field that orders
/// the entries and how far apart the sizes of two children may be.
#[derive(Clone)]
pub struct View {
    pub carrier: String,
    pub words: Vec<(String, Vec<Factor>)>,
    pub ascending: Option<String>,
    pub gap: Option<i32>,
}

type Word = (String, Option<Vec<Option<TypeExpr>>>);

/// Where a variant keeps the factors of its word: a child, or the
/// fields of an entry.
pub enum Place {
    Child(usize),
    Entry(Vec<usize>),
}

pub struct Types {
    defs: Defs,
    pub carrier: String,
    // Variants in declared order. A factor is a child or the entry.
    pub views: Vec<Word>,
    pub entry: Vec<TypeExpr>,
    pub sort: Option<usize>,
    pub gap: Option<i32>,
    pub measure: Option<Measure>,
}

impl Types {
    pub fn new(defs: &Defs, view: &View) -> Result<Self, String> {
        let mut t = Types {
            defs: defs.clone(),
            carrier: view.carrier.clone(),
            views: vec![],
            entry: vec![],
            sort: None,
            gap: view.gap,
            measure: None,
        };
        for (tag, word) in &view.words {
            let mut fields = t.fields(tag).unwrap_or_default().to_vec();
            if word.is_empty() {
                if !fields.is_empty() {
                    return Err(format!("{tag} would forget its fields"));
                }
                t.views.push((tag.clone(), None));
                continue;
            }
            let mut take = |name: &String| {
                let i = fields.iter().position(|f| stem(f) == name);
                i.map(|i| fields.remove(i))
                    .ok_or(format!("{tag} has no unused field {name}"))
            };
            let mut factors = Vec::new();
            for factor in word {
                let names = match factor {
                    Factor::Entry(names) => names,
                    Factor::Name(name) => {
                        let child = take(name)?;
                        if !t.is_open(stem(&child)) {
                            return Err(format!("{name} is not a child"));
                        }
                        factors.push(Some(child));
                        continue;
                    }
                };
                let entry = names.iter().map(&mut take).collect::<Result<Vec<_>, _>>()?;
                if !t.entry.is_empty() && t.entry != entry {
                    return Err("variants disagree on the entry".into());
                }
                t.entry = entry;
                factors.push(None);
            }
            t.views.push((tag.clone(), Some(factors)));
        }
        if t.entry.is_empty() {
            return Err("no variant holds an entry".into());
        }
        if let Some(key) = &view.ascending {
            let i = t.entry.iter().position(|f| stem(f) == key);
            t.sort = Some(i.ok_or("the order needs a field of the entry")?);
        }
        Ok(t)
    }

    /// The type `name` with its own letters.
    pub fn full(&self, name: &str) -> TypeExpr {
        self.defs.get(name).map_or(ty(name), super::full)
    }

    // The choice or the product that `name` stands for.
    fn shape(&self, name: &str) -> Option<&TypeDef> {
        let mut name = name;
        loop {
            let def = self
                .defs
                .get(name)
                .filter(|_| !matches!(name, "List" | "Option"))?;
            match &def.body {
                TypeExpr::Union { .. } | TypeExpr::Product { .. } => return Some(def),
                body => name = stem(body),
            }
        }
    }

    pub fn root(&self, of: &TypeExpr) -> TypeExpr {
        let mut of = of;
        loop {
            match self.defs.get(stem(of)).map(|def| &def.body) {
                _ if matches!(stem(of), "List" | "Option") => return of.clone(),
                Some(TypeExpr::Union { .. } | TypeExpr::Product { .. }) => return ty(stem(of)),
                Some(body) => of = body,
                None => return of.clone(),
            }
        }
    }

    pub fn same(&self, a: &TypeExpr, b: &TypeExpr) -> bool {
        self.root(a) == self.root(b)
    }

    pub fn fields(&self, name: &str) -> Option<&[TypeExpr]> {
        match &self.shape(name)?.body {
            TypeExpr::Product { fields, .. } => Some(fields),
            _ => None,
        }
    }

    pub fn is_open(&self, name: &str) -> bool {
        self.shape(name)
            .is_some_and(|def| def.name.name == self.carrier)
    }

    pub fn variant(&self, name: &str) -> Option<&[Option<TypeExpr>]> {
        let root = &self.shape(name)?.name.name;
        let view = self.views.iter().find(|(tag, _)| tag == root)?;
        view.1.as_deref()
    }

    pub fn is_carrier(&self, name: &str) -> bool {
        self.is_open(name) || self.variant(name).is_some()
    }

    pub fn is_atom(&self, ty: &TypeExpr) -> bool {
        self.entry.iter().any(|e| self.same(e, ty))
    }

    pub fn sort_type(&self) -> &TypeExpr {
        &self.entry[self.sort.unwrap_or(0)]
    }

    pub fn fresh(&self, ty: &TypeExpr, id: usize) -> Option<Val> {
        if self.is_atom(ty) {
            return Some(Atom(id));
        }
        let fields = self.fields(stem(ty))?;
        fields
            .iter()
            .all(|f| self.is_atom(f))
            .then(|| Record(vec![Atom(id); fields.len()]))
    }

    fn is_measure(&self, ty: &TypeExpr) -> bool {
        self.measure.as_ref().is_some_and(|m| m.name == stem(ty))
    }

    // Fields the author of a construction has to supply. A field typed
    // as the measure caches it and follows from the others.
    pub fn given(&self, name: &str) -> Vec<TypeExpr> {
        let mut fields = self.fields(name).unwrap_or_default().to_vec();
        if self.variant(name).is_some() {
            fields.retain(|f| !self.is_measure(f));
        }
        fields
    }

    pub fn places(&self, tag: &str) -> Vec<Place> {
        let fields = self.fields(tag).unwrap_or_default();
        let at = |ty: &TypeExpr| fields.iter().position(|f| f == ty).expect("a field");
        let place = |factor: &Option<TypeExpr>| match factor {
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

    pub fn cached(&self, name: &str, inputs: &[TypeExpr], args: &[Expr]) -> Option<(usize, Expr)> {
        let m = self.measure.as_ref()?;
        let at = self.cache(name)?;
        let children = self.variant(name)?.iter().flatten().collect::<Vec<_>>();
        let part = |part: &Part| match part {
            Part::Number(n) => int(i64::from(*n)),
            Part::Child(i) => {
                let at = inputs.iter().position(|ty| ty == children[*i]);
                args[at.expect("a child is given")].clone().to(&m.name)
            }
        };
        let mut folds = m.folds(name)?.iter();
        let first = part(&folds.next()?.1);
        let size = folds.fold(first, |size, (fold, with)| {
            size.with(&format!("{fold:?}"), [part(with)])
        });
        Some((at, size.to(&m.name)))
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
        let folds = self.measure.as_ref()?.folds(tag)?;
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
        factors: &[Option<TypeExpr>],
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
            let value = |field: &TypeExpr| {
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
        let arg = |ty: &TypeExpr| given.iter().position(|g| g == ty).map(|i| &args[i]);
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
            Some(_) if !sizes.is_empty() => Some(self.step(name, &sizes)?),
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
    pub fn whole(&self, name: &str, value: &Val) -> Val {
        match value {
            Record(fields) if self.variant(name).is_some() => {
                let names = self.fields(name).unwrap();
                let given = self.given(name);
                let kept = names.iter().zip(fields).filter(|(n, _)| given.contains(n));
                let args = kept.map(|(_, v)| v.clone()).collect::<Vec<_>>();
                self.make(name, &args).expect("an open value is valid")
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

    pub fn literals(&self, out: &TypeExpr, law: &Law) -> Vec<Lit> {
        let root = self.root(out);
        if stem(&root) == self.carrier {
            let empty = self.views.iter().filter(|(_, v)| v.is_none());
            return empty.map(|(tag, _)| Lit::Empty(tag.clone())).collect();
        }
        match (stem(&root), law) {
            ("Bool", _) => vec![Lit::Flag(false), Lit::Flag(true)],
            ("Int", Law::Count) => vec![Lit::Number(0), Lit::Number(1)],
            ("Int", _) => self.measure.iter().map(|m| Lit::Number(m.base)).collect(),
            ("List", _) => vec![Lit::List],
            ("Option", _) => vec![Lit::Nothing],
            _ => vec![],
        }
    }

    pub fn literal(&self, lit: &Lit) -> Val {
        match lit {
            Lit::Flag(b) => Flag(*b),
            Lit::Number(n) => Num(*n, *n, vec![]),
            Lit::List => List(vec![]),
            Lit::Nothing => Maybe(None),
            Lit::Empty(_) => self.unsized_word(vec![]),
        }
    }

    // Constructors that yield a result of this type.
    pub fn makers(&self, out: &TypeExpr, ops: &[Op]) -> Vec<(String, Vec<TypeExpr>, TypeExpr)> {
        let name = stem(out);
        if self.is_open(name) {
            // A derived constructor already fills the cache.
            let filled = |tag: &str| {
                let fills = |op: &Op| matches!(&op.law, Law::Whole(Rhs::Make(t)) if t == tag);
                ops.iter().any(fills)
            };
            let full = self.views.iter();
            let full = full.filter(|(tag, v)| v.is_some() && !filled(tag));
            return full
                .map(|(tag, _)| (tag.clone(), self.given(tag), self.full(&self.carrier)))
                .collect();
        }
        match self.fields(name) {
            Some(fields) if self.variant(name).is_none() => {
                vec![(name.into(), fields.to_vec(), out.clone())]
            }
            _ => vec![],
        }
    }

    // Types a value can travel under, its own first.
    pub fn aliases(&self, ty: &TypeExpr) -> Vec<TypeExpr> {
        let mut out = vec![ty.clone()];
        if self.is_open(stem(ty)) {
            out.push(self.full(&self.carrier));
        }
        let all = self.defs.values().map(super::full);
        out.extend(all.filter(|t| self.same(t, ty)));
        out
    }

    pub fn products(&self) -> Vec<(TypeExpr, Vec<TypeExpr>)> {
        let all = self.defs.iter().filter_map(|(name, def)| {
            let fields = self.fields(name)?;
            let atoms = fields.iter().all(|f| self.is_atom(f));
            atoms.then(|| (super::full(def), fields.to_vec()))
        });
        all.collect()
    }

    // The carrier itself and a bare parameter accept their aliases.
    pub fn loose<'a>(&self, ty: &'a TypeExpr) -> Option<&'a str> {
        let name = stem(ty);
        (self.defs.contains_key(name) && name != self.carrier).then_some(name)
    }
}

/// A value that asks for nothing.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Lit {
    /// A variant that denotes no entry.
    Empty(String),
    Flag(bool),
    List,
    Nothing,
    Number(i32),
}

impl Lit {
    pub fn expr(&self) -> Expr {
        match self {
            Lit::Empty(tag) => make(tag, []),
            Lit::Flag(true) => make("True", []),
            Lit::Flag(false) => make("False", []),
            Lit::List => make("List", []),
            Lit::Nothing => make("None", []),
            Lit::Number(n) => int(i64::from(*n)),
        }
    }
}

/// A factor of a word: any entries, or one entry by its parts.
#[derive(Clone, Debug, PartialEq)]
pub enum Factor {
    Name(String),
    Entry(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Rhs {
    Flag(bool),
    Just(String, String),
    Make(String),
    Nothing,
    Word(Vec<Factor>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Law {
    Whole(Rhs),
    Cases(Vec<(Vec<Factor>, Rhs)>),
    // A homomorphism, by the image of an entry: one of its fields, or
    // all of it.
    List(Option<usize>),
    // How many entries there are.
    Count,
    Measure(Measure),
}

pub struct Op {
    head: FunctionDef,
    pub inputs: Vec<TypeExpr>,
    pub output: TypeExpr,
    pub ordered: bool,
    pub law: Law,
}

enum Bound {
    Word(Vec<Item>),
    Entry(Vec<usize>),
}
type Bounds = BTreeMap<String, Bound>;

impl Op {
    fn new(types: &mut Types, spec: &Spec) -> Result<Self, String> {
        let head = spec.head.clone();
        let output = head.return_ty.clone();
        match &spec.law {
            Law::Measure(measure) => {
                for (tag, _) in &measure.steps {
                    if !types.fields(tag).unwrap_or_default().contains(&output) {
                        return Err("a measure must be cached by its type".into());
                    }
                }
                if types.measure.replace(measure.clone()).is_some() {
                    return Err("two measures of one type".into());
                }
            }
            Law::List(field) => {
                let root = types.root(&output);
                let [element] = held(&root) else {
                    return Err("expected a list".into());
                };
                let fits = match field {
                    Some(i) => *element == types.entry[*i],
                    None => types.fields(stem(element)) == Some(&types.entry),
                };
                if !fits {
                    return Err("the image must match the element type".into());
                }
            }
            Law::Count if stem(&types.root(&output)) != "Int" => {
                return Err("a count needs an integer".into());
            }
            _ => {}
        }
        let ordered = types.sort.is_some() && {
            let key = types.root(types.sort_type());
            let letters = &mut head.generic_params.iter();
            letters.any(|p| p.name.name == stem(&key) && p.bound.is_some())
        };
        Ok(Op {
            inputs: ast::inputs(&head),
            output,
            ordered,
            law: spec.law.clone(),
            head,
        })
    }

    pub fn name(&self) -> &str {
        match (stem(&self.output), held(&self.output)) {
            ("Option", [held]) => stem(held),
            (name, _) => name,
        }
    }

    /// The same passage from other inputs.
    pub fn of(&self, inputs: Vec<TypeExpr>) -> FunctionDef {
        let params = crate::syntax::core::params(inputs, crate::packed::NOWHERE);
        FunctionDef {
            params,
            ..self.head.clone()
        }
    }

    pub fn carriers(&self, types: &Types) -> usize {
        self.inputs
            .iter()
            .filter(|t| types.is_carrier(stem(t)))
            .count()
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
            let bound = match types.whole(stem(ty), arg) {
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
            Law::Measure(_) => {
                let (lo, hi) = size.ok_or("nothing to measure")?;
                Ok(Num(lo, hi, vec![]))
            }
            Law::List(field) => {
                let word = word.ok_or("nothing to fold")?;
                let point = |item| match (item, field) {
                    (Item::One(atoms), Some(i)) => Item::One(vec![atoms[*i]]),
                    (item, _) => item,
                };
                Ok(List(word.into_iter().map(point).collect()))
            }
            Law::Count => {
                let mut total = Num(0, 0, vec![]);
                for item in word.ok_or("nothing to fold")? {
                    let part = match item {
                        Item::One(_) => Num(1, 1, vec![]),
                        Item::Many(b) => Num(0, 0, vec![b]),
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
            Rhs::Flag(b) if stem(&root) == "Bool" => return Ok(Flag(*b)),
            Rhs::Nothing if stem(&root) == "Option" => return Ok(Maybe(None)),
            Rhs::Just(name, field) if stem(&root) == "Option" => {
                let i = types.entry.iter().position(|e| stem(e) == field);
                let (Some(i), Some(Bound::Entry(atoms))) = (i, names.get(name)) else {
                    return Err(format!("no field {field} of {name}"));
                };
                if held(&root) != &types.entry[i..=i] {
                    return Err("the field must match the result".into());
                }
                return Ok(Maybe(Some(Box::new(Atom(atoms[i])))));
            }
            Rhs::Word(word) => word,
            _ => return Err("the image does not fit the result".into()),
        };
        if let ([Factor::Name(name)], Some(fields), false) = (
            word.as_slice(),
            types.fields(stem(out)),
            types.is_open(stem(out)),
        ) {
            let Some(Bound::Entry(atoms)) = names.get(name) else {
                return Err(format!("{name} is not an entry"));
            };
            if fields != types.entry {
                return Err("the result must have the fields of an entry".into());
            }
            return Ok(Record(atoms.iter().map(|a| Atom(*a)).collect()));
        }
        if !types.is_open(stem(out)) {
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

/// An operation and its law.
#[derive(Clone)]
pub struct Spec {
    pub head: FunctionDef,
    /// What a refusal calls it.
    pub label: String,
    pub law: Law,
}

/// The operations derived from their laws, each with its plan, its bodies
/// and what it adds to the size of its tallest input.
#[derive(Default)]
pub struct Library {
    pub ops: Vec<Op>,
    pub plans: Vec<Plan>,
    pub lifts: Vec<Vec<Size>>,
    code: Vec<Vec<ast::Item>>,
}

#[cfg(test)]
pub type Asked = (Defs, View, Vec<Spec>);

#[cfg(test)]
thread_local! {
    /// What the last laws read ask for.
    pub static ASKED: std::cell::RefCell<Option<Asked>> = const { std::cell::RefCell::new(None) };
}

pub fn derive(defs: &Defs, view: &View, specs: &[Spec]) -> Result<Vec<ast::Item>, String> {
    #[cfg(test)]
    ASKED.set(Some((defs.clone(), view.clone(), specs.to_vec())));
    let (_, library, lemmas) = library(defs, view, specs)?;
    Ok(library.serving(&lemmas))
}

const STUCK: &str = "no derivation within the search bounds";

pub fn library(
    defs: &Defs,
    view: &View,
    specs: &[Spec],
) -> Result<(Types, Library, Vec<Lemma>), String> {
    let (types, pending) = read(defs, view, specs.iter())?;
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
    let lemmas = invent(&types);
    let clash = lemmas
        .iter()
        .any(|(def, _)| defs.contains_key(&def.name.name));
    if clash || types.gap.is_none() || pending.iter().any(restores) {
        match Library::find(&types, pending) {
            Err(e) if !clash && e.ends_with(STUCK) => {}
            found => return Ok((types, found?, vec![])),
        }
    }
    let mut defs = defs.clone();
    let named = lemmas
        .iter()
        .map(|(def, _)| (def.name.name.clone(), def.clone()));
    defs.extend(named);
    let all = specs.iter().chain(lemmas.iter().map(|(_, spec)| spec));
    let (types, pending) = read(&defs, view, all)?;
    let library = Library::find(&types, pending)?;
    Ok((types, library, lemmas))
}

/// Operations nobody asked for, from the view alone: fill a variant, join
/// its factors whatever their sizes, join two collections, and take the
/// first entry apart.
fn invent(types: &Types) -> Vec<Lemma> {
    let carrier = types.full(&types.carrier);
    let letters = &types.defs[&types.carrier].generic_params;
    let mut out = Vec::new();
    let mut add = |name: String, body: TypeExpr, inputs: Vec<TypeExpr>, law: Law| {
        let ast::Item::TypeDef(mut def) = named(&name, body) else {
            unreachable!("a type")
        };
        def.generic_params = letters.clone();
        let passage = passage(inputs, super::full(&def), var(&name));
        let ast::Item::Function(mut head) = passage else {
            unreachable!("a passage")
        };
        head.generic_params = letters.clone();
        let label = name;
        out.push((def, Spec { head, label, law }));
    };
    let name = |ty: &TypeExpr| stem(ty).to_string();
    let entry = types.entry.iter().map(name).collect::<Vec<_>>();
    let word = |word| Law::Whole(Rhs::Word(word));
    for (tag, view) in &types.views {
        let Some(factors) = view else { continue };
        let given = types.given(tag);
        let children = factors.iter().flatten().cloned().collect::<Vec<_>>();
        if types.gap.is_some() && children.len() > 1 {
            let make = Law::Whole(Rhs::Make(tag.clone()));
            add(format!("{tag}Built"), carrier.clone(), given.clone(), make);
            let all = factors.iter().map(|f| match f {
                Some(child) => Factor::Name(name(child)),
                None => Factor::Entry(entry.clone()),
            });
            let all = word(all.collect());
            add(format!("{tag}Balanced"), carrier.clone(), given, all);
        }
        if let ([a, b], 3..) = (&children[..], factors.len()) {
            let both = word(vec![Factor::Name(name(a)), Factor::Name(name(b))]);
            let join = format!("{}Joined", types.carrier);
            add(join, carrier.clone(), children, both);
        }
        if factors.len() > 1 && factors.contains(&None) {
            let (a, b) = (|| "A".to_string(), || Factor::Name("B".into()));
            let cut = vec![Factor::Entry(vec![a()]), b()];
            let first = Rhs::Word(vec![Factor::Name(a())]);
            let first = Law::Cases(vec![(cut.clone(), first)]);
            let fields = parts(types.entry.clone());
            add(format!("{tag}First"), fields, vec![types.full(tag)], first);
            let rest = Rhs::Word(vec![b()]);
            let rest = Law::Cases(vec![(vec![], Rhs::Word(vec![])), (cut, rest)]);
            let from = vec![carrier.clone()];
            add(format!("{tag}Rest"), carrier.clone(), from, rest);
        }
    }
    out
}

/// A type of the solver's own and what it promises.
pub type Lemma = (TypeDef, Spec);

type Pending<'a> = Vec<(&'a str, Op)>;

fn read<'a>(
    defs: &Defs,
    view: &View,
    specs: impl Iterator<Item = &'a Spec>,
) -> Result<(Types, Pending<'a>), String> {
    let mut types = Types::new(defs, view)?;
    let mut pending = Vec::new();
    for spec in specs {
        let op = Op::new(&mut types, spec).map_err(|e| format!("{}: {e}", spec.label))?;
        pending.push((&spec.label[..], op));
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
    // The bodies of what was asked and of the lemmas it rests on.
    fn serving(self, lemmas: &[Lemma]) -> Vec<ast::Item> {
        let invented = |op: &Op| {
            lemmas
                .iter()
                .any(|(def, _)| def.name.name == stem(&op.output))
        };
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
        for (def, _) in lemmas {
            if out.iter().any(|item| ast::speaks_of(item, &def.name.name)) {
                out.push(ast::Item::TypeDef(def.clone()));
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
