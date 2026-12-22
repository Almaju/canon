//! Check a derived plan for collections of every size. The search works
//! on classes of words with small sizes; nothing here relies on it. A
//! plan runs once on inputs of unknown content and unknown size. A word
//! is a product of entries and blocks, a size is a linear expression over
//! the integers, and every test splits the world in two. What a plan must
//! establish is then an equality of words or a linear inequality, decided
//! by elimination. A call is replaced by the law of what it calls, which
//! for the plan itself is induction: its inputs must be provably smaller.
use super::induct::{Fun, Plan, Probe, Size, Term};
use super::view::{stem, Factor, Fold, Law, Library, Op, Part, Place, Rhs, Types, Val};
use std::collections::{BTreeMap, BTreeSet};

/// A number plus a multiple of each unknown.
#[derive(Clone, Default, PartialEq)]
struct Lin {
    constant: i64,
    terms: BTreeMap<usize, i64>,
}

impl Lin {
    fn number(n: impl Into<i64>) -> Self {
        Lin {
            constant: n.into(),
            terms: BTreeMap::new(),
        }
    }

    fn var(id: usize) -> Self {
        Lin {
            constant: 0,
            terms: BTreeMap::from([(id, 1)]),
        }
    }

    fn plus(&self, other: &Lin, times: i64) -> Self {
        let mut out = self.clone();
        out.constant += other.constant * times;
        for (id, n) in &other.terms {
            let sum = out.terms.entry(*id).or_default();
            *sum += n * times;
            if *sum == 0 {
                out.terms.remove(id);
            }
        }
        out
    }

    fn add(&self, other: &Lin) -> Self {
        self.plus(other, 1)
    }

    fn minus(&self, other: &Lin) -> Self {
        self.plus(other, -1)
    }

    fn up(&self, n: impl Into<i64>) -> Self {
        self.add(&Lin::number(n))
    }

    // Over the integers a common factor also divides the constant.
    fn tight(mut self) -> Self {
        let gcd = |mut a: i64, mut b: i64| {
            while b != 0 {
                (a, b) = (b, a % b);
            }
            a.abs()
        };
        let all = self.terms.values().fold(0, |a, b| gcd(a, *b));
        if all > 1 {
            self.terms.values_mut().for_each(|n| *n /= all);
            self.constant = self.constant.div_euclid(all);
        }
        self
    }
}

/// Whether no integers make every expression at least zero. Unknowns are
/// eliminated one by one, so the answer yes is a refutation.
fn impossible(mut facts: Vec<Lin>) -> bool {
    loop {
        if facts.iter().any(|f| f.terms.is_empty() && f.constant < 0) {
            return true;
        }
        facts.retain(|f| !f.terms.is_empty());
        let mut uses: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
        for (id, n) in facts.iter().flat_map(|f| &f.terms) {
            let count = uses.entry(*id).or_default();
            if *n > 0 {
                count.0 += 1;
            } else {
                count.1 += 1;
            }
        }
        let cheapest = uses.into_iter().min_by_key(|(_, (a, b))| a * b);
        let Some((id, _)) = cheapest else {
            return false;
        };
        let (with, mut rest): (Vec<_>, Vec<_>) =
            facts.into_iter().partition(|f| f.terms.contains_key(&id));
        let (low, high): (Vec<_>, Vec<_>) = with.into_iter().partition(|f| f.terms[&id] > 0);
        for a in &low {
            for b in &high {
                let scaled = Lin::default().plus(a, -b.terms[&id]);
                let sum = scaled.plus(b, a.terms[&id]).tight();
                if !rest.contains(&sum) {
                    rest.push(sum);
                }
            }
        }
        facts = rest;
    }
}

/// An entry, by the name of each of its fields, or any number of entries.
#[derive(Clone, Debug, PartialEq)]
enum Piece {
    One(Vec<usize>),
    Many(usize),
}
type Word = Vec<Piece>;

/// One entry at the end of a word, and the rest.
type End = Option<(Vec<usize>, Word)>;

/// A field of an entry, or the same field of every entry of a block.
#[derive(Clone, Debug, PartialEq)]
enum Span {
    One(usize),
    Many(usize, bool, usize),
}

#[derive(Clone)]
struct Tree {
    word: Word,
    size: Lin,
    // How many variants it is made of.
    nodes: Lin,
}

#[derive(Clone)]
enum Value {
    Atom(usize),
    Flag(bool),
    List(Vec<Span>),
    Maybe(Option<usize>),
    Number(Lin),
    Record(Vec<Value>),
    Tree(Tree),
}

/// Where an entry stands from the key the operation is asked about.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    // Not equal, when nothing orders the keys.
    Apart,
    Before,
    Equal,
    After,
}

/// What is known on one path through the plan.
#[derive(Clone)]
struct World {
    names: usize,
    // The size of the empty collection, the fields of an entry and the
    // one that orders it.
    least: i32,
    width: usize,
    sort: usize,
    // Expressions known to be at least zero.
    facts: Vec<Lin>,
    // What a block turned out to be.
    blocks: BTreeMap<usize, Word>,
    sides: BTreeMap<usize, Side>,
    // Every word met with its size: only the empty one has the least.
    trees: Vec<(Word, Lin)>,
}

impl World {
    fn name(&mut self) -> usize {
        self.names += 1;
        self.names
    }

    fn unknown(&mut self, least: i32) -> Lin {
        let var = Lin::var(self.name());
        self.facts.push(var.up(-least));
        var
    }

    fn entry(&mut self) -> Piece {
        Piece::One((0..self.width).map(|_| self.name()).collect())
    }

    fn block(&mut self) -> Piece {
        let id = self.name();
        self.facts.push(Lin::var(id));
        Piece::Many(id)
    }

    fn word(&self, word: &[Piece]) -> Word {
        let mut out = vec![];
        for piece in word {
            match piece {
                Piece::Many(id) if self.blocks.contains_key(id) => {
                    out.extend(self.word(&self.blocks[id]));
                }
                piece => out.push(piece.clone()),
            }
        }
        out
    }

    fn spans(&self, spans: &[Span]) -> Vec<Span> {
        let mut out = vec![];
        for span in spans {
            match span {
                Span::Many(id, flip, field) if self.blocks.contains_key(id) => {
                    out.extend(image(&self.word(&self.blocks[id]), *flip, *field));
                }
                span => out.push(span.clone()),
            }
        }
        out
    }

    // Everything that bears on an expression.
    fn about(&self, goal: Lin) -> Vec<Lin> {
        let mut near: BTreeSet<_> = goal.terms.keys().copied().collect();
        let mut out = vec![goal];
        let mut rest = self.facts.iter().collect::<Vec<_>>();
        loop {
            let touches = |f: &&Lin| f.terms.keys().any(|id| near.contains(id));
            let (with, without): (Vec<_>, Vec<_>) = rest.into_iter().partition(touches);
            if with.is_empty() {
                return out;
            }
            near.extend(with.iter().flat_map(|f| f.terms.keys()));
            out.extend(with.into_iter().cloned());
            rest = without;
        }
    }

    fn proves(&self, least: &Lin) -> bool {
        impossible(self.about(Lin::number(-1).minus(least)))
    }

    fn equal(&self, a: &Lin, b: &Lin) -> bool {
        self.proves(&a.minus(b)) && self.proves(&b.minus(a))
    }

    // The world where the expression is at least zero, if there is one.
    fn with(mut self, least: Lin) -> Option<Self> {
        if impossible(self.about(least.clone())) {
            return None;
        }
        self.facts.push(least);
        Some(self)
    }

    fn same(self, a: &Lin, b: &Lin) -> Option<Self> {
        self.with(a.minus(b))?.with(b.minus(a))
    }

    fn becomes(mut self, block: usize, word: Word) -> Option<Self> {
        if let Some(&side) = self.sides.get(&block) {
            let keys = word.iter().map(|p| key(p, self.sort));
            keys.for_each(|k| {
                self.sides.insert(k, side);
            });
        }
        let long = length(&word);
        self.blocks.insert(block, word);
        let trees = self.trees.clone();
        let mut world = self.same(&Lin::var(block), &long)?;
        for (word, size) in trees {
            world = world.sized(&word, &size)?;
        }
        Some(world)
    }

    // Every variant with a child is larger than the empty one.
    fn sized(self, word: &[Piece], size: &Lin) -> Option<Self> {
        let word = self.word(word);
        let above = size.up(-self.least);
        if word.is_empty() {
            self.with(Lin::default().minus(&above))
        } else if word.iter().any(|p| matches!(p, Piece::One(_))) {
            self.with(above.up(-1))
        } else {
            Some(self)
        }
    }

    // Whatever has the least size is empty.
    fn settled(mut self) -> Option<Self> {
        for (word, size) in self.trees.clone() {
            let word = self.word(&word);
            if !word.is_empty() && self.proves(&Lin::number(self.least).minus(&size)) {
                self = self.empty(&word)?;
            }
        }
        Some(self)
    }

    // A collection of which only the word is known.
    fn tree(mut self, word: Word) -> Option<(Self, Value)> {
        let size = self.unknown(self.least);
        let nodes = self.unknown(0);
        self.trees.push((word.clone(), size.clone()));
        let world = self.sized(&word, &size)?;
        Some((world, Value::Tree(Tree { word, size, nodes })))
    }

    fn empty(self, word: &[Piece]) -> Option<Self> {
        self.word(word).iter().try_fold(self, |world, p| match p {
            Piece::One(_) => None,
            Piece::Many(id) => world.becomes(*id, vec![]),
        })
    }

    // The first entry of a word and what follows it, or the last one and
    // what precedes it. None where the word is empty.
    fn first(self, word: &[Piece], back: bool) -> Vec<(Self, End)> {
        let word = self.word(word);
        let end = if back {
            word.split_last()
        } else {
            word.split_first()
        };
        let Some((piece, rest)) = end else {
            return vec![(self, None)];
        };
        let block = match piece {
            Piece::One(atoms) => return vec![(self, Some((atoms.clone(), rest.to_vec())))],
            Piece::Many(id) => *id,
        };
        let mut more = self.clone();
        let (one, many) = (more.entry(), more.block());
        let with = if back { [many, one] } else { [one, many] };
        let paths = [
            self.becomes(block, vec![]),
            more.becomes(block, with.to_vec()),
        ];
        let paths = paths.into_iter().flatten();
        paths.flat_map(|world| world.first(&word, back)).collect()
    }

    // Every way of cutting a word into factors: a child or one entry.
    fn split(
        self,
        word: &[Piece],
        factors: &[Option<String>],
        done: Vec<Word>,
    ) -> Vec<(Self, Vec<Word>)> {
        let word = self.word(word);
        let with = |part: Word| [&done[..], &[part]].concat();
        match factors {
            [] => self
                .empty(&word)
                .into_iter()
                .map(|w| (w, done.clone()))
                .collect(),
            [Some(_)] => vec![(self, with(word))],
            [None, more @ ..] => {
                let ends = self.first(&word, false).into_iter();
                let ends = ends.filter_map(|(world, end)| end.map(|e| (world, e)));
                let next = |(world, (atoms, rest)): (Self, (Vec<usize>, Word))| {
                    world.split(&rest, more, with(vec![Piece::One(atoms)]))
                };
                ends.flat_map(next).collect()
            }
            [Some(_), more @ ..] => {
                let mut out = Vec::new();
                for i in 0..=word.len() {
                    // Cutting inside a block covers both of its ends.
                    let many = |at: usize| matches!(word.get(at), Some(Piece::Many(_)));
                    if !many(i) && (i == 0 || !many(i - 1)) {
                        out.extend(
                            self.clone()
                                .split(&word[i..], more, with(word[..i].to_vec())),
                        );
                    }
                    if let Some(Piece::Many(id)) = word.get(i) {
                        let mut world = self.clone();
                        let (a, b) = (world.block(), world.block());
                        let left = [&word[..i], std::slice::from_ref(&a)].concat();
                        let right = [std::slice::from_ref(&b), &word[i + 1..]].concat();
                        if let Some(world) = world.becomes(*id, vec![a, b]) {
                            out.extend(world.split(&right, more, with(left)));
                        }
                    }
                }
                out
            }
        }
    }
}

fn length(word: &[Piece]) -> Lin {
    word.iter().fold(Lin::default(), |sum, p| match p {
        Piece::One(_) => sum.up(1),
        Piece::Many(id) => sum.add(&Lin::var(*id)),
    })
}

fn image(word: &[Piece], flip: bool, field: usize) -> Vec<Span> {
    let span = |p: &Piece| match p {
        Piece::One(atoms) => Span::One(atoms[field]),
        Piece::Many(id) => Span::Many(*id, flip, field),
    };
    let mut out = word.iter().map(span).collect::<Vec<_>>();
    if flip {
        out.reverse();
    }
    out
}

fn key(piece: &Piece, sort: usize) -> usize {
    match piece {
        Piece::One(atoms) => atoms[sort],
        Piece::Many(id) => *id,
    }
}

type Paths<T> = Result<Vec<(World, T)>, String>;

/// How the calls of a plan to itself get smaller: fewer entries, or as
/// many in fewer variants. Or two collections closer in size.
#[derive(Clone, Copy, Debug)]
enum Less {
    Content,
    Distance,
}

struct Proof<'a> {
    types: &'a Types,
    library: &'a Library,
    op: &'a Op,
    lift: &'a [Size],
    plan: &'a Plan,
    less: Less,
    query: Option<usize>,
    // The ordered word that all entries come from.
    base: Word,
    inputs: Vec<Value>,
}

/// Prove that a plan meets its law, keeps the invariants of the type and
/// ends, whatever the size of its inputs. The lift is what the plan is
/// said to add to the tallest input, by the distance between the two.
pub(super) fn prove(
    types: &Types,
    library: &Library,
    op: &Op,
    lift: &[Size],
    plan: &Plan,
) -> Result<(), String> {
    let attempt = |less| {
        let proof = Proof {
            types,
            library,
            op,
            lift,
            plan,
            less,
            query: None,
            base: vec![],
            inputs: vec![],
        };
        proof.run()
    };
    let first = attempt(Less::Content);
    if first.is_err() && op.carriers(types) == 2 && types.measure.is_some() {
        return attempt(Less::Distance);
    }
    first
}

impl Proof<'_> {
    fn run(mut self) -> Result<(), String> {
        let mut world = World {
            names: 0,
            least: self.types.measure.as_ref().map_or(0, |m| m.base),
            width: self.types.entry.len(),
            sort: self.types.sort.unwrap_or(0),
            facts: vec![],
            blocks: BTreeMap::new(),
            sides: BTreeMap::new(),
            trees: vec![],
        };
        let mut inputs = Vec::new();
        for ty in &self.op.inputs {
            let value = if self.types.is_carrier(ty) {
                let word = vec![world.block()];
                let (next, tree) = world.tree(word).expect("nothing is known");
                world = next;
                tree
            } else if self.types.is_atom(ty) {
                Value::Atom(world.name())
            } else {
                let fields = self.types.fields(ty).unwrap_or_default();
                Value::Record(fields.iter().map(|_| Value::Atom(world.name())).collect())
            };
            inputs.push(value);
        }
        self.inputs = inputs;
        if self.op.query() {
            self.query = self.inputs.iter().find_map(|v| self.atom(v));
        }
        // Two collections meet only where the result is a collection.
        self.base = match &self.op.law {
            Law::Whole(Rhs::Make(tag)) => {
                let (word, trees) =
                    self.joined(tag, &named(self.types, self.op, tag, &self.inputs)?)?;
                for gap in self.gaps(&trees) {
                    world = world.with(gap).ok_or("no such inputs")?;
                }
                word
            }
            Law::Whole(Rhs::Word(word)) if self.types.is_open(&self.op.output) => {
                spell(word, &bind(self.op, &self.inputs))?
            }
            _ => {
                let words = self.inputs.iter().filter_map(|v| match v {
                    Value::Tree(t) => Some(t.word.clone()),
                    _ => None,
                });
                words.flatten().collect()
            }
        };
        let mut paths = vec![(world, vec![])];
        for (ty, value) in self.op.inputs.iter().zip(&self.inputs) {
            let mut next = Vec::new();
            for (world, env) in paths {
                next.extend(self.push(world, env, ty, value)?);
            }
            paths = next;
        }
        for (world, env) in paths {
            self.follow(world, self.plan, env)?;
        }
        Ok(())
    }

    // A record brings its fields into scope. An input that is itself a
    // variant arrives open.
    fn push(
        &self,
        world: World,
        mut env: Vec<Value>,
        ty: &str,
        value: &Value,
    ) -> Paths<Vec<Value>> {
        env.push(value.clone());
        match value {
            Value::Record(fields) => env.extend(fields.iter().cloned()),
            Value::Tree(tree) if self.types.variant(ty).is_some() => {
                let tag = self.types.root(ty);
                let open = self.cut(world, tree, &tag)?.into_iter();
                let scope =
                    |(world, fields): (_, Vec<_>)| (world, [&env[..], &fields[..]].concat());
                return Ok(open.map(scope).collect());
            }
            _ => {}
        }
        Ok(vec![(world, env)])
    }

    fn follow(&self, world: World, plan: &Plan, env: Vec<Value>) -> Result<(), String> {
        let atom = |i: usize| match env[i] {
            Value::Atom(a) => a,
            _ => unreachable!("a test compares atoms"),
        };
        let (probe, arms) = match plan {
            Plan::Never => return Err("a branch taken for impossible can be reached".into()),
            Plan::Done(term) => {
                for (world, value) in self.term(world, term, &env)? {
                    for (world, goal) in self.apply(world, self.op, &self.inputs, &[])? {
                        if let Some(world) = world.settled() {
                            self.agree(&world, &value, &goal)?;
                            self.lifted(world, &value)?;
                        }
                    }
                }
                return Ok(());
            }
            Plan::Inspect(probe, arms) => (probe, arms),
        };
        let arm = |tag: &str| {
            let arm = arms.iter().find(|(t, ..)| t == tag);
            arm.map(|(_, _, plan)| plan).ok_or(format!("no arm {tag}"))
        };
        let split = |yes: Option<World>, no: Option<World>| {
            for (tag, world) in [("True", yes), ("False", no)] {
                if let Some(world) = world {
                    self.follow(world, arm(tag)?, env.clone())?;
                }
            }
            Ok(())
        };
        match probe {
            Probe::Open(i) => {
                let Value::Tree(tree) = &env[*i] else {
                    unreachable!("only collections open")
                };
                for (tag, view) in &self.types.views {
                    for (world, fields) in self.cut(world.clone(), tree, tag)? {
                        let mut env = env.clone();
                        if view.is_some() {
                            env.push(Value::Tree(tree.clone()));
                            env.extend(fields);
                        }
                        self.follow(world, arm(tag)?, env)?;
                    }
                }
                Ok(())
            }
            Probe::Bind(term) => {
                for (world, value) in self.term(world, term, &env)? {
                    for (world, env) in self.push(world, env.clone(), &term.ty, &value)? {
                        self.follow(world, &arms[0].2, env)?;
                    }
                }
                Ok(())
            }
            Probe::Order(a, b) => {
                // The arms say where the first stands from the second.
                let (a, b) = (atom(*a), atom(*b));
                for (tag, side) in [
                    ("Less", Side::Before),
                    ("Equal", Side::Equal),
                    ("Greater", Side::After),
                ] {
                    if let Some(world) = self.place(world.clone(), a, b, side)? {
                        self.follow(world, arm(tag)?, env.clone())?;
                    }
                }
                Ok(())
            }
            Probe::Same(a, b) => {
                let (a, b) = (atom(*a), atom(*b));
                let yes = self.place(world.clone(), a, b, Side::Equal)?;
                split(yes, self.place(world, a, b, Side::Apart)?)
            }
            Probe::Above(a, b, k) => {
                let size = |i: usize| match &env[i] {
                    Value::Tree(t) => t.size.clone(),
                    Value::Number(n) => n.clone(),
                    _ => unreachable!("only sizes compare"),
                };
                let over = size(*a).minus(&b.map_or(Lin::default(), size)).up(-k - 1);
                let under = Lin::number(-1).minus(&over);
                split(world.clone().with(over), world.with(under))
            }
        }
    }

    // Where one key stands from another, blocks included.
    fn stand(&self, world: &World, a: usize, b: usize) -> Option<Side> {
        let turned = |side| match side {
            Side::Before => Side::After,
            Side::After => Side::Before,
            side => side,
        };
        if a == b {
            return Some(Side::Equal);
        }
        if Some(b) == self.query {
            return world.sides.get(&a).copied();
        }
        if Some(a) == self.query {
            return world.sides.get(&b).copied().map(turned);
        }
        self.types.sort?;
        let base = world.word(&self.base);
        let at = |id| base.iter().position(|p| key(p, world.sort) == id);
        Some(if at(a)? < at(b)? {
            Side::Before
        } else {
            Side::After
        })
    }

    // Learn where an entry or a block stands from the query. The order
    // extends it to everything on that side.
    fn mark(&self, mut world: World, id: usize, side: Side) -> Option<World> {
        let base = world.word(&self.base);
        let at = base.iter().position(|p| key(p, world.sort) == id)?;
        for (i, piece) in base.iter().enumerate() {
            let side = match (side, i.cmp(&at)) {
                (side, std::cmp::Ordering::Equal) => side,
                (Side::Before | Side::Equal, std::cmp::Ordering::Less) if self.op.ordered => {
                    Side::Before
                }
                (Side::After | Side::Equal, std::cmp::Ordering::Greater) if self.op.ordered => {
                    Side::After
                }
                (Side::Equal, _) if self.types.sort.is_some() => Side::Apart,
                _ => continue,
            };
            let id = key(piece, world.sort);
            match (world.sides.insert(id, side), piece) {
                (Some(old), Piece::One(_)) if old != side => return None,
                // Nothing is on both sides.
                (Some(old), Piece::Many(_)) if old != side => world = world.becomes(id, vec![])?,
                _ => {}
            }
        }
        Some(world)
    }

    // The world where a key stands there from another, if there is one.
    fn place(&self, world: World, a: usize, b: usize, side: Side) -> Result<Option<World>, String> {
        let told = |known: Side| known == side || side == Side::Apart && known != Side::Equal;
        if let Some(known) = self.stand(&world, a, b) {
            return Ok(told(known).then_some(world));
        }
        let (id, side) = match (side, self.query) {
            (side, Some(q)) if q == b => (a, side),
            (Side::Before, Some(q)) if q == a => (b, Side::After),
            (Side::After, Some(q)) if q == a => (b, Side::Before),
            (side, Some(q)) if q == a => (b, side),
            _ => return Err("two keys compared without reason".into()),
        };
        Ok(self.mark(world, id, side))
    }

    // Cut a word at the first entry that has the key, or where it would
    // be if the order tells.
    fn locate(
        &self,
        world: World,
        word: &[Piece],
        id: usize,
        ordered: bool,
        from: usize,
    ) -> Paths<(Word, Option<Vec<usize>>, Word)> {
        let word = world.word(word);
        let Some(piece) = word.get(from) else {
            return Ok(vec![(world, (word, None, vec![]))]);
        };
        let at = key(piece, world.sort);
        match (self.stand(&world, at, id), piece) {
            (Some(Side::After), _) if ordered => {
                let parts = (word[..from].to_vec(), None, word[from..].to_vec());
                return Ok(vec![(world, parts)]);
            }
            (Some(Side::Equal), Piece::One(atoms)) => {
                let parts = (
                    word[..from].to_vec(),
                    Some(atoms.clone()),
                    word[from + 1..].to_vec(),
                );
                return Ok(vec![(world, parts)]);
            }
            (Some(_), _) => return self.locate(world, &word, id, ordered, from + 1),
            (None, _) if Some(id) != self.query => {
                return Err("nothing is known about this key".into());
            }
            _ => {}
        }
        let sides = if self.op.ordered {
            &[Side::Before, Side::After, Side::Equal][..]
        } else {
            &[Side::Apart, Side::Equal]
        };
        let mut next = Vec::new();
        match piece {
            Piece::One(_) => {
                for &side in sides {
                    next.extend(self.mark(world.clone(), at, side));
                }
            }
            Piece::Many(block) => {
                next.extend(self.mark(world.clone(), at, sides[0]));
                let mut hit = world.clone();
                let parts = vec![hit.block(), hit.entry(), hit.block()];
                let (left, one) = (key(&parts[0], 0), key(&parts[1], hit.sort));
                let hit = hit.becomes(*block, parts);
                let hit = hit.and_then(|w| self.mark(w, left, sides[0]));
                next.extend(hit.and_then(|w| self.mark(w, one, Side::Equal)));
                if self.op.ordered {
                    let mut miss = world;
                    let parts = vec![miss.block(), miss.block()];
                    let (left, right) = (key(&parts[0], 0), key(&parts[1], 0));
                    let miss = miss.becomes(*block, parts);
                    let miss = miss.and_then(|w| self.mark(w, left, Side::Before));
                    next.extend(miss.and_then(|w| self.mark(w, right, Side::After)));
                }
            }
        }
        let mut out = Vec::new();
        for world in next {
            out.extend(self.locate(world, &word, id, ordered, from)?);
        }
        Ok(out)
    }

    fn sorted(&self, world: &World, word: &[Piece]) -> Result<(), String> {
        if self.types.sort.is_none() {
            return Ok(());
        }
        let word = world.word(word);
        let keys = word.iter().map(|p| key(p, world.sort)).collect::<Vec<_>>();
        for (i, a) in keys.iter().enumerate() {
            for b in &keys[i + 1..] {
                if self.stand(world, *a, *b) != Some(Side::Before) {
                    return Err(format!("{word:?} may be out of order"));
                }
            }
        }
        Ok(())
    }

    // All ways a collection can be one variant, with its fields.
    fn cut(&self, world: World, tree: &Tree, tag: &str) -> Paths<Vec<Value>> {
        let view = self.types.views.iter().find(|(t, _)| t == tag);
        let Some((_, Some(factors))) = view else {
            let world = world.empty(&tree.word);
            let world = world.and_then(|w| w.sized(&[], &tree.size));
            let world = world.and_then(|w| w.same(&tree.nodes, &Lin::default()));
            return Ok(world.into_iter().map(|w| (w, vec![])).collect());
        };
        let width = self.types.fields(tag).unwrap_or_default().len();
        let mut out = Vec::new();
        'paths: for (mut world, parts) in world.split(&tree.word, factors, vec![]) {
            let mut fields = vec![Value::Number(tree.size.clone()); width];
            let mut kids = Vec::new();
            for (place, part) in self.types.places(tag).iter().zip(&parts) {
                let part = world.word(part);
                match (place, &part[..]) {
                    (Place::Child(at), _) => {
                        let Some((next, value)) = world.tree(part) else {
                            continue 'paths;
                        };
                        world = next;
                        if let Value::Tree(tree) = &value {
                            kids.push(tree.clone());
                        }
                        fields[*at] = value;
                    }
                    (Place::Entry(at), [Piece::One(atoms)]) => {
                        for (at, atom) in at.iter().zip(atoms) {
                            fields[*at] = Value::Atom(*atom);
                        }
                    }
                    _ => unreachable!("an entry fills its place"),
                }
            }
            let mut gaps = self.gaps(&kids).into_iter();
            let Some(world) = gaps.try_fold(world, |w, gap| w.with(gap)) else {
                continue;
            };
            let nodes = nodes(&kids);
            for (world, size) in self.climb(world, tag, &kids) {
                let world = world.same(&size, &tree.size);
                if let Some(world) = world.and_then(|w| w.same(&nodes, &tree.nodes)) {
                    out.push((world, fields.clone()));
                }
            }
        }
        Ok(out)
    }

    // What the invariant asks of children: each at least zero.
    fn gaps(&self, kids: &[Tree]) -> Vec<Lin> {
        let Some(gap) = self.types.gap else {
            return vec![];
        };
        let apart = |a: &Tree, b: &Tree| b.size.minus(&a.size).up(gap);
        let pairs = kids
            .iter()
            .flat_map(|a| kids.iter().map(move |b| apart(a, b)));
        pairs.filter(|l| !l.terms.is_empty()).collect()
    }

    // The size of a variant from those of its children.
    fn climb(&self, world: World, tag: &str, kids: &[Tree]) -> Vec<(World, Lin)> {
        let Some(measure) = &self.types.measure else {
            let mut world = world;
            let size = world.unknown(0);
            return vec![(world, size)];
        };
        let mut paths = vec![(world, Lin::default())];
        for (fold, part) in measure.folds(tag) {
            let arg = match part {
                Part::Child(i) => kids[*i].size.clone(),
                Part::Number(n) => Lin::number(*n),
            };
            let step = |(world, acc): (World, Lin)| match fold {
                Fold::Sum => vec![(world, acc.add(&arg))],
                Fold::Maximum => {
                    let first = world.clone().with(acc.minus(&arg));
                    let second = world.with(arg.minus(&acc).up(-1));
                    let first = first.map(|w| (w, acc));
                    first
                        .into_iter()
                        .chain(second.map(|w| (w, arg.clone())))
                        .collect()
                }
            };
            paths = paths.into_iter().flat_map(step).collect();
        }
        paths
    }

    // The word and the children of a variant from the fields to supply.
    fn joined(&self, tag: &str, args: &[Value]) -> Result<(Word, Vec<Tree>), String> {
        let given = self.types.given(tag);
        let arg = |ty: &String| {
            let at = given.iter().position(|g| g == ty);
            at.and_then(|i| args.get(i))
                .ok_or(format!("{tag} needs {ty}"))
        };
        let (mut word, mut kids) = (vec![], vec![]);
        for factor in self.types.variant(tag).unwrap_or_default() {
            if let Some(child) = factor {
                let Value::Tree(tree) = arg(child)? else {
                    return Err(format!("{child} is not a collection"));
                };
                word.extend(tree.word.iter().cloned());
                kids.push(tree.clone());
                continue;
            }
            let atoms = self.types.entry.iter().map(|e| match arg(e)? {
                Value::Atom(a) => Ok(*a),
                _ => Err(format!("{e} is not a field")),
            });
            word.push(Piece::One(atoms.collect::<Result<_, String>>()?));
        }
        Ok((word, kids))
    }

    fn make(&self, world: World, tag: &str, args: &[Value]) -> Paths<Value> {
        let (word, kids) = self.joined(tag, args)?;
        self.sorted(&world, &word)?;
        if !self.gaps(&kids).iter().all(|gap| world.proves(gap)) {
            return Err(format!("{tag} may break the balance"));
        }
        let nodes = nodes(&kids);
        let paths = self.climb(world, stem(tag), &kids).into_iter();
        let tree = |(world, size)| {
            let (word, nodes) = (word.clone(), nodes.clone());
            (world, Value::Tree(Tree { word, size, nodes }))
        };
        Ok(paths.map(tree).collect())
    }

    fn term(&self, world: World, term: &Term, env: &[Value]) -> Paths<Value> {
        let mut paths = vec![(world, vec![])];
        for arg in &term.args {
            let mut next = Vec::new();
            for (world, args) in paths {
                for (world, value) in self.term(world, arg, env)? {
                    next.push((world, [&args[..], &[value]].concat()));
                }
            }
            paths = next;
        }
        let mut out = Vec::new();
        for (world, args) in paths {
            let here = |value| Ok(vec![(world.clone(), value)]);
            out.extend(match (&term.fun, &args[..]) {
                (Fun::Var(i), _) => here(env[*i].clone()),
                (Fun::Lit(s), _) => match self.types.literal(s, &self.op.output) {
                    Val::Flag(b) => here(Value::Flag(b)),
                    Val::Num(n, ..) => here(Value::Number(Lin::number(n))),
                    Val::List(_) => here(Value::List(vec![])),
                    Val::Maybe(_) => here(Value::Maybe(None)),
                    _ => here(Value::Tree(Tree {
                        word: vec![],
                        size: Lin::number(world.least),
                        nodes: Lin::default(),
                    })),
                },
                (Fun::Some, [Value::Atom(a)]) => here(Value::Maybe(Some(*a))),
                (Fun::One, [Value::Atom(a)]) => here(Value::List(vec![Span::One(*a)])),
                (Fun::Join, [Value::List(a), Value::List(b)]) => {
                    here(Value::List([&a[..], b].concat()))
                }
                (Fun::Sum, [Value::Number(a), Value::Number(b)]) => here(Value::Number(a.add(b))),
                (Fun::Make(tag), _) if self.types.variant(tag).is_some() => {
                    self.make(world, tag, &args)
                }
                (Fun::Make(_), _) => here(Value::Record(args)),
                (Fun::Op(i), _) => {
                    self.apply(world, &self.library.ops[*i], &args, &self.library.lifts[*i])
                }
                (Fun::Call, _) => {
                    self.smaller(&world, &args)?;
                    self.apply(world, self.op, &args, self.lift)
                }
                _ => Err("a term applied to the wrong values".into()),
            }?);
        }
        Ok(out)
    }

    fn smaller(&self, world: &World, args: &[Value]) -> Result<(), String> {
        let (old, new) = (trees(&self.inputs), trees(args));
        let ok = match self.less {
            Less::Content => {
                let sum = |all: &[&Tree], of: &dyn Fn(&Tree) -> Lin| {
                    all.iter().fold(Lin::default(), |sum, t| sum.add(&of(t)))
                };
                let drop = |of: &dyn Fn(&Tree) -> Lin| sum(&old, of).minus(&sum(&new, of));
                let entries = drop(&|t| length(&world.word(&t.word)));
                let nodes = drop(&|t| t.nodes.clone());
                world.proves(&entries.up(-1))
                    || world.proves(&entries) && world.proves(&nodes.up(-1))
            }
            Less::Distance => {
                let apart = |t: &[&Tree]| t[0].size.minus(&t[1].size);
                let (old, new) = (apart(&old), apart(&new));
                [1, -1].iter().all(|sign| {
                    let old = Lin::default().plus(&old, *sign);
                    let side = world.clone().with(old.clone());
                    side.is_none_or(|world| {
                        world.proves(&old.minus(&new).up(-1)) && world.proves(&old.add(&new).up(-1))
                    })
                })
            }
        };
        ok.then_some(())
            .ok_or("a call may not get closer to the end".into())
    }

    // The worlds for each distance between two collections, the tallest
    // of them and what is added to it.
    fn bands(&self, world: &World, args: &[Value], lift: &[Size]) -> Vec<(World, Lin, Size)> {
        let (Some(last), [a, b]) = (lift.len().checked_sub(1), &trees(args)[..]) else {
            return vec![];
        };
        let mut out = Vec::new();
        for (d, size) in lift.iter().enumerate() {
            for (high, low) in [(a, b), (b, a)] {
                let far = high.size.minus(&low.size).up(-(d as i64));
                let mut world = world.clone().with(far.clone());
                if d < last {
                    world = world.and_then(|w| w.with(Lin::default().minus(&far)));
                }
                out.extend(world.map(|w| (w, high.size.clone(), *size)));
            }
        }
        out
    }

    fn lifted(&self, world: World, value: &Value) -> Result<(), String> {
        let Value::Tree(tree) = value else {
            return Ok(());
        };
        for (world, top, (low, high)) in self.bands(&world, &self.inputs, self.lift) {
            let above = tree.size.minus(&top);
            if !world.proves(&above.up(-low)) || !world.proves(&Lin::number(high).minus(&above)) {
                return Err("the size of the result is not as announced".into());
            }
        }
        Ok(())
    }

    // What an operation returns, by its law alone.
    fn apply(&self, world: World, op: &Op, args: &[Value], lift: &[Size]) -> Paths<Value> {
        if op.ordered && !self.op.ordered {
            return Err("nothing orders these keys".into());
        }
        let names = bind(op, args);
        let word = trees(args)
            .iter()
            .flat_map(|t| world.word(&t.word))
            .collect::<Word>();
        match &op.law {
            Law::Whole(Rhs::Make(tag)) => self.make(world, tag, &named(self.types, op, tag, args)?),
            Law::Whole(rhs) => self.image(world, op, rhs, &names, args, lift),
            Law::Measure => Ok(vec![(world, Value::Number(trees(args)[0].size.clone()))]),
            Law::Fold {
                flip,
                list,
                image: field,
            } => {
                let value = if *list {
                    Value::List(image(&word, *flip, *field))
                } else {
                    Value::Number(Lin::default().plus(&length(&word), *field as i64))
                };
                Ok(vec![(world, value)])
            }
            Law::Cases(cases) => {
                let mut out = Vec::new();
                for (world, seen) in self.read(world, op, cases, &word, args)? {
                    let mut hits = Vec::new();
                    for (pattern, rhs) in cases {
                        if let Some(more) = seen.matches(pattern)? {
                            hits.push((more, rhs));
                        }
                    }
                    let [(more, rhs)] = &mut hits[..] else {
                        return Err(format!("{} laws for one input", hits.len()));
                    };
                    more.extend(names.clone());
                    out.extend(self.image(world, op, rhs, more, args, lift)?);
                }
                Ok(out)
            }
        }
    }

    // Cut the word as the laws ask.
    fn read(
        &self,
        world: World,
        op: &Op,
        cases: &[(Vec<Factor>, Rhs)],
        word: &[Piece],
        args: &[Value],
    ) -> Paths<Seen> {
        if op.query() {
            let atom = args.iter().find_map(|v| self.atom(v)).ok_or("no key")?;
            let paths = self.locate(world, word, atom, op.ordered, 0)?.into_iter();
            return Ok(paths
                .map(|(w, (a, hit, b))| (w, Seen::Key(a, hit, b)))
                .collect());
        }
        let back = |p: &[Factor]| matches!(p, [Factor::Name(_), Factor::Entry(_)]);
        let paths = world.first(word, cases.iter().any(|(p, _)| back(p)));
        let seen = |end: End| match end {
            Some((atoms, rest)) => Seen::End(atoms, rest),
            None => Seen::Nothing,
        };
        Ok(paths.into_iter().map(|(w, end)| (w, seen(end))).collect())
    }

    fn image(
        &self,
        world: World,
        op: &Op,
        rhs: &Rhs,
        names: &Names,
        args: &[Value],
        lift: &[Size],
    ) -> Paths<Value> {
        let value = match rhs {
            Rhs::Flag(b) => Value::Flag(*b),
            Rhs::Nothing => Value::Maybe(None),
            Rhs::Just(name, field) => {
                let at = self.types.entry.iter().position(|e| stem(e) == field);
                match (at, names.get(name).map(Vec::as_slice)) {
                    (Some(i), Some([Piece::One(atoms)])) => Value::Maybe(Some(atoms[i])),
                    _ => return Err(format!("no field {field} of {name}")),
                }
            }
            Rhs::Word(word) => {
                let word = world.word(&spell(word, names)?);
                match &word[..] {
                    [Piece::One(atoms)] if !self.types.is_open(&op.output) => {
                        Value::Record(atoms.iter().map(|a| Value::Atom(*a)).collect())
                    }
                    _ => {
                        self.sorted(&world, &word)?;
                        let Some((world, value)) = world.tree(word) else {
                            return Ok(vec![]);
                        };
                        let Value::Tree(tree) = &value else {
                            unreachable!()
                        };
                        if lift.is_empty() || self.types.measure.is_none() {
                            return Ok(vec![(world, value)]);
                        }
                        let mut out = Vec::new();
                        for (world, top, (low, high)) in self.bands(&world, args, lift) {
                            let above = tree.size.minus(&top);
                            let world = world.with(above.up(-low));
                            let world = world.and_then(|w| w.with(Lin::number(high).minus(&above)));
                            out.extend(world.map(|w| (w, value.clone())));
                        }
                        return Ok(out);
                    }
                }
            }
            Rhs::Make(tag) => return Err(format!("{tag} is not a word")),
        };
        Ok(vec![(world, value)])
    }

    fn atom(&self, value: &Value) -> Option<usize> {
        match value {
            Value::Atom(a) => Some(*a),
            Value::Record(fields) => self.atom(&fields[self.types.sort.unwrap_or(0)]),
            _ => None,
        }
    }

    fn agree(&self, world: &World, value: &Value, goal: &Value) -> Result<(), String> {
        let same = match (value, goal) {
            (Value::Tree(a), Value::Tree(b)) => {
                let (a, b) = (world.word(&a.word), world.word(&b.word));
                if a != b {
                    return Err(format!("{a:?} is built, not {b:?}"));
                }
                true
            }
            (Value::Number(a), Value::Number(b)) => world.equal(a, b),
            (Value::List(a), Value::List(b)) => world.spans(a) == world.spans(b),
            (Value::Flag(a), Value::Flag(b)) => a == b,
            (Value::Maybe(a), Value::Maybe(b)) => a == b,
            (Value::Record(a), Value::Record(b)) => a
                .iter()
                .map(|v| self.atom(v))
                .eq(b.iter().map(|v| self.atom(v))),
            _ => false,
        };
        same.then_some(())
            .ok_or("the result is not what the law says".into())
    }
}

/// What a word shows once it is cut.
enum Seen {
    Nothing,
    End(Vec<usize>, Word),
    Key(Word, Option<Vec<usize>>, Word),
}

type Names = BTreeMap<String, Word>;

impl Seen {
    fn matches(&self, pattern: &[Factor]) -> Result<Option<Names>, String> {
        use Factor::{Entry, Name};
        let named = |all: &[(&String, Word)]| {
            Ok(Some(
                all.iter()
                    .map(|(n, w)| (n.to_string(), w.clone()))
                    .collect(),
            ))
        };
        let one = |atoms: &Vec<usize>| vec![Piece::One(atoms.clone())];
        match (self, pattern) {
            (Seen::Nothing, []) => named(&[]),
            (Seen::End(..), []) => Ok(None),
            (Seen::Nothing, [Name(a)]) => named(&[(a, vec![])]),
            (Seen::Nothing, [Name(_), Entry(_)] | [Entry(_), Name(_)]) => Ok(None),
            (Seen::End(atoms, rest), [Name(r), Entry(e)] | [Entry(e), Name(r)]) => {
                named(&[(&e[0], one(atoms)), (r, rest.clone())])
            }
            (Seen::Key(a, None, b), [Name(all)]) => named(&[(all, [&a[..], b].concat())]),
            (Seen::Key(a, None, b), [Name(x), Name(y)]) => named(&[(x, a.clone()), (y, b.clone())]),
            (Seen::Key(_, None, _), [Name(_), Entry(_), Name(_)]) => Ok(None),
            (Seen::Key(a, Some(hit), b), [Name(x), Entry(e), Name(y)]) => {
                named(&[(x, a.clone()), (&e[0], one(hit)), (y, b.clone())])
            }
            (Seen::Key(_, Some(_), _), [Name(_)] | [Name(_), Name(_)]) => Ok(None),
            _ => Err(format!("no meaning for {pattern:?}")),
        }
    }
}

fn trees(values: &[Value]) -> Vec<&Tree> {
    let trees = values.iter().filter_map(|v| match v {
        Value::Tree(t) => Some(t),
        _ => None,
    });
    trees.collect()
}

fn nodes(kids: &[Tree]) -> Lin {
    kids.iter().fold(Lin::number(1), |sum, t| sum.add(&t.nodes))
}

// The word or the entry that each input stands for.
fn bind(op: &Op, args: &[Value]) -> Names {
    let word = |v: &Value| match v {
        Value::Tree(t) => t.word.clone(),
        Value::Atom(a) => vec![Piece::One(vec![*a])],
        Value::Record(fields) => {
            let atoms = fields.iter().filter_map(|f| match f {
                Value::Atom(a) => Some(*a),
                _ => None,
            });
            vec![Piece::One(atoms.collect())]
        }
        _ => vec![],
    };
    let all = op.inputs.iter().zip(args);
    all.map(|(ty, v)| (stem(ty).to_string(), word(v))).collect()
}

fn named(types: &Types, op: &Op, tag: &str, args: &[Value]) -> Result<Vec<Value>, String> {
    let given = types.given(tag).into_iter().map(|g| {
        let at = op.inputs.iter().position(|ty| *ty == g);
        at.map(|i| args[i].clone())
            .ok_or(format!("{tag} needs {g}"))
    });
    given.collect()
}

fn spell(word: &[Factor], names: &Names) -> Result<Word, String> {
    let get = |name: &String| names.get(name).ok_or(format!("{name} is unknown"));
    let mut out = vec![];
    for factor in word {
        match factor {
            Factor::Name(name) => out.extend(get(name)?.iter().cloned()),
            Factor::Entry(parts) => {
                let mut atoms = vec![];
                for name in parts {
                    match &get(name)?[..] {
                        [Piece::One(a)] => atoms.extend(a),
                        _ => return Err(format!("{name} is not an entry")),
                    }
                }
                out.push(Piece::One(atoms));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::trial;
    use super::super::view::{read, Spec};
    use super::*;
    use std::rc::Rc;

    type Scope = Vec<String>;

    fn scope(types: &Types, mut env: Scope, ty: &str) -> Scope {
        env.push(ty.into());
        env.extend(types.fields(ty).unwrap_or_default());
        env
    }

    // Every term that differs in one variable or in one operation.
    fn terms(types: &Types, library: &Library, term: &Term, env: &Scope) -> Vec<Term> {
        let with = |fun, args: &[Rc<Term>]| Term {
            fun,
            args: args.to_vec(),
            ty: term.ty.clone(),
            cost: 0,
        };
        let mut out = Vec::new();
        match term.fun {
            Fun::Var(i) => {
                let same = |&j: &usize| j != i && types.root(&env[j]) == types.root(&env[i]);
                let open = |j: usize| types.variant(&env[j]).is_some();
                let same = (0..env.len()).filter(same).filter(|j| open(*j) == open(i));
                out.extend(same.map(|j| with(Fun::Var(j), &[])));
            }
            Fun::Op(i) => {
                let ops = &library.ops;
                let roots = |op: &Op| op.inputs.iter().map(|t| types.root(t)).collect::<Vec<_>>();
                let same = |&j: &usize| {
                    j != i
                        && roots(&ops[j]) == roots(&ops[i])
                        && types.root(&ops[j].output) == types.root(&ops[i].output)
                };
                let same = (0..library.plans.len()).filter(same);
                out.extend(same.map(|j| with(Fun::Op(j), &term.args)));
            }
            _ => {}
        }
        for (i, arg) in term.args.iter().enumerate() {
            for arg in terms(types, library, arg, env) {
                let mut args = term.args.clone();
                args[i] = Rc::new(arg);
                out.push(with(term.fun.clone(), &args));
            }
        }
        out
    }

    // Every plan with one thing wrong: a variable, an operation, a bound,
    // two arms exchanged, or an arm taken for impossible.
    fn plans(types: &Types, library: &Library, plan: &Plan, env: Scope) -> Vec<Plan> {
        let terms = |term| terms(types, library, term, &env).into_iter().map(Rc::new);
        let (probe, arms) = match plan {
            Plan::Never => return vec![],
            Plan::Done(term) => {
                return [Plan::Never]
                    .into_iter()
                    .chain(terms(term).map(Plan::Done))
                    .collect()
            }
            Plan::Inspect(probe, arms) => (probe, arms),
        };
        let mut probes = Vec::new();
        match probe {
            Probe::Bind(term) => probes.extend(terms(term).map(Probe::Bind)),
            Probe::Above(a, b, k) => {
                probes.extend([Probe::Above(*a, *b, k + 1), Probe::Above(*a, *b, k - 1)]);
            }
            _ => {}
        }
        let mut out = Vec::new();
        out.extend(probes.into_iter().map(|p| Plan::Inspect(p, arms.clone())));
        for (i, (tag, _, arm)) in arms.iter().enumerate() {
            let env = match probe {
                Probe::Open(_) if types.variant(tag).is_none() => env.clone(),
                Probe::Open(_) => scope(types, env.clone(), &types.full(tag)),
                Probe::Bind(term) => scope(types, env.clone(), &term.ty),
                _ => env.clone(),
            };
            for arm in plans(types, library, arm, env) {
                let mut arms = arms.clone();
                arms[i].2 = arm;
                out.push(Plan::Inspect(probe.clone(), arms));
            }
            if !matches!(probe, Probe::Open(_)) {
                for j in 0..i {
                    let mut arms = arms.clone();
                    let other = std::mem::replace(&mut arms[j].2, arm.clone());
                    arms[i].2 = other;
                    out.push(Plan::Inspect(probe.clone(), arms));
                }
            }
        }
        out
    }

    fn sabotage(source: &str) -> (usize, usize) {
        let mut defs = BTreeMap::new();
        let mut view = None;
        let mut specs: Vec<Spec> = vec![];
        for block in source.trim().split("\n\n") {
            let Some((head, body)) = block.split_once(" {\n") else {
                defs.extend(block.split_once(" = "));
                continue;
            };
            let laws = body.lines().filter_map(|l| l.trim().split_once(" = "));
            let laws = laws.collect::<Vec<_>>();
            match head.split_once(" => ") {
                Some((input, output)) => specs.push((head, input, output, laws)),
                None => view = Some((head, laws)),
            }
        }
        let (carrier, view) = view.unwrap();
        let (types, pending) = read(&defs, carrier, &view, &specs).unwrap();
        let library = Library::find(&types, pending).unwrap();
        let samples = trial::Samples::new(&types);
        let (mut wrong, mut refused) = (0, 0);
        for (i, op) in library.ops.iter().enumerate() {
            let env = op.inputs.iter();
            let env = env.fold(vec![], |env, ty| scope(&types, env, ty));
            for plan in plans(&types, &library, &library.plans[i], env) {
                let proved = prove(&types, &library, op, &library.lifts[i], &plan);
                let works = trial::run(&samples, &library.ops, &library.plans, op, &plan);
                wrong += usize::from(works.is_err());
                if let (Err(why), Ok(())) = (&works, &proved) {
                    panic!("proved a wrong plan for {}: {why}\n{plan:?}", op.output);
                }
                refused += usize::from(proved.is_err());
            }
        }
        (wrong, refused)
    }

    #[test]
    fn no_wrong_plan_is_proved() {
        for source in [
            include_str!("../../packages/canon/src/map.eq"),
            include_str!("../../packages/canon/src/set.eq"),
            include_str!("../../tests/synthesis/rope.eq"),
        ] {
            // A plan that never ends runs out of fuel deep in the stack.
            let run = std::thread::Builder::new().stack_size(1 << 30);
            let run = run.spawn(move || sabotage(source)).unwrap();
            let (wrong, refused) = run.join().unwrap();
            assert!(wrong > 30 && refused >= wrong, "{wrong} {refused}");
        }
    }

    #[test]
    fn what_has_a_solution_is_never_refuted() {
        // Three unknowns in a box, against trying every value.
        let mut seed = 7u64;
        let mut draw = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) % n) as i64
        };
        let mut refuted = 0;
        for _ in 0..3000 {
            let fact = |draw: &mut dyn FnMut(u64) -> i64| {
                let mut out = Lin::number(draw(13) - 8);
                for id in 0..3 {
                    out = out.plus(&Lin::var(id), draw(7) - 3);
                }
                out
            };
            let mut facts = (0..4).map(|_| fact(&mut draw)).collect::<Vec<_>>();
            for id in 0..3 {
                facts.push(Lin::var(id));
                facts.push(Lin::number(4).minus(&Lin::var(id)));
            }
            let holds = |f: &Lin, at: &[i64; 3]| {
                f.constant + f.terms.iter().map(|(id, n)| n * at[*id]).sum::<i64>() >= 0
            };
            let solved = (0..125).any(|i| {
                let at = [i % 5, i / 5 % 5, i / 25];
                facts.iter().all(|f| holds(f, &at))
            });
            if impossible(facts) {
                assert!(!solved);
                refuted += 1;
            }
        }
        assert!(refuted > 500, "{refuted}");
    }
}
