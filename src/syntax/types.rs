//! What each expression is: a name says its type, so an answer is found
//! from the headers alone.

use super::core;
use super::tree::*;
use crate::error::Span;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    /// A type, with those it is made of: `List(Order)`.
    Named(String, Vec<Ty>),
    Nothing,
    /// The answer asked for, then the others.
    Or(Vec<Ty>),
    /// The cases of a type that is one of several.
    Choice(Vec<Ty>),
    And(Vec<Ty>),
    /// A passage taken as a value.
    To(Box<Ty>, Box<Ty>),
    Unknown,
}

/// What is known of a name: its type, and the passages that answer it.
#[derive(Debug, Default, Clone)]
pub struct Known {
    pub ty: Option<Type>,
    pub passages: Vec<Passage>,
}

/// What finds the declarations of a name.
type Find<'a> = Box<dyn Fn(&str) -> Vec<Item> + 'a>;

/// The declarations a file sees, found by name.
pub struct Env<'a> {
    find: Find<'a>,
    known: RefCell<HashMap<String, Rc<Known>>>,
    /// The choices whose cases are being looked at: one may hold itself.
    choices: RefCell<Vec<Ty>>,
    minted: RefCell<HashMap<String, Vec<Ty>>>,
    /// The names the file imports.
    pub imported: Vec<String>,
}

/// The names an expression may speak of, and what is known of an
/// expression where a case has been told: `Int(Text)` is an `Int`.
#[derive(Debug, Clone, Default)]
pub struct Scope {
    pub names: HashMap<String, Ty>,
    pub told: Vec<(Node, Ty)>,
    /// Whether every name stands for any value of its type.
    pub any: bool,
}

/// What a name alone speaks of.
#[derive(Debug, Clone, PartialEq)]
pub enum Said {
    /// A value of the scope.
    Bound(Ty),
    /// A case or a constant, which holds nothing.
    Constant,
    /// The part of the one value that has it.
    Part(String, Ty),
    /// What a passage answers from the one value it takes, or from none.
    Answer(Vec<String>, Ty),
    Free,
}

/// How a passage takes the values given to it.
#[derive(Debug, Clone)]
pub struct Taken {
    pub passage: Rc<Known>,
    pub index: usize,
    /// For each input, the value that fills it and how.
    pub fills: Vec<(usize, Fit)>,
    pub answers: Vec<Ty>,
    /// What each input is, the letters told.
    pub inputs: Vec<Ty>,
}

/// How far the values are, which one fills each input, and what the
/// letters stand for.
pub type Filling = (u32, Vec<(usize, Fit)>, HashMap<String, Ty>);

/// How a value goes where a type is expected.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fit {
    /// It is one, or a name of one.
    Whole,
    /// It may be refused, and the refusal climbs to the header.
    Climbs,
    /// It has to be called one: a text where a `Name` is expected.
    Called,
}

pub fn is_primitive(name: &str) -> bool {
    PRIMITIVES.contains(&name)
}

pub fn named(name: &str) -> Ty {
    Ty::Named(name.to_string(), vec![])
}

pub fn list(of: Ty) -> Ty {
    Ty::Named("List".to_string(), vec![of])
}

/// The list of what each item gives, `one`: a refusal is the whole list's.
fn gathered(one: Ty) -> Ty {
    let Ty::Or(answers) = &one else {
        return list(one);
    };
    let (main, missing, refusals) = core::sides(answers);
    let item = match missing {
        true => Ty::Or(vec![main, Ty::Nothing]),
        false => main,
    };
    match refusals.is_empty() {
        true => list(item),
        false => Ty::Or([vec![list(item)], refusals].concat()),
    }
}

/// The type a node of a declaration writes.
impl Type {
    /// What it is declared as: `A | B` is one of its cases, `A | Nothing`
    /// what may be missing.
    pub fn is(&self) -> Ty {
        match (ty(&self.body), &self.body.kind) {
            (Ty::Or(mut cases), Kind::Or(_)) => {
                if cases.len() > 2 || !cases.contains(&Ty::Nothing) {
                    return Ty::Choice(cases);
                }
                cases.sort_by_key(|case| *case == Ty::Nothing);
                Ty::Or(cases)
            }
            (body, _) => body,
        }
    }
}

pub fn ty(node: &Node) -> Ty {
    let all = |nodes: &[Node]| nodes.iter().map(ty).collect::<Vec<_>>();
    match &node.kind {
        Kind::Name(name) if name == "Nothing" => Ty::Nothing,
        Kind::Name(name) => named(name),
        Kind::Nth(of, _) => ty(of),
        Kind::Of(name, args) => Ty::Named(name.clone(), all(args)),
        Kind::Or(parts) => Ty::Or(all(parts)),
        Kind::And(parts) => Ty::And(all(parts)),
        Kind::Arrow(a, b) => Ty::To(Box::new(ty(a)), Box::new(ty(b))),
        Kind::Int(_) => named("Int"),
        Kind::Text(_) => named("Text"),
        Kind::Without(of, _) => ty(of),
        _ => Ty::Unknown,
    }
}

impl Ty {
    pub fn head(&self) -> Option<&str> {
        match self {
            Ty::Named(name, _) => Some(name),
            _ => None,
        }
    }

    /// With each letter replaced by the type it stands for.
    pub fn filled(&self, vars: &HashMap<String, Ty>) -> Ty {
        let all = |of: &[Ty]| of.iter().map(|t| t.filled(vars)).collect::<Vec<_>>();
        match self {
            Ty::Named(name, args) if args.is_empty() => {
                vars.get(name).cloned().unwrap_or_else(|| self.clone())
            }
            Ty::Named(name, args) => Ty::Named(name.clone(), all(args)),
            Ty::Or(of) => Ty::Or(all(of)),
            Ty::Choice(of) => Ty::Choice(all(of)),
            Ty::And(of) => Ty::And(all(of)),
            Ty::To(a, b) => Ty::To(Box::new(a.filled(vars)), Box::new(b.filled(vars))),
            Ty::Nothing | Ty::Unknown => self.clone(),
        }
    }

    /// The answer asked for, without its refusals.
    pub fn asked(&self) -> &Ty {
        match self {
            Ty::Or(of) => &of[0],
            ty => ty,
        }
    }
}

const PRIMITIVES: [&str; 9] = [
    "Bool", "Byte", "Float", "Future", "Int", "List", "Result", "Stream", "Text",
];

impl<'a> Env<'a> {
    pub fn new(find: impl Fn(&str) -> Vec<Item> + 'a) -> Self {
        Env {
            find: Box::new(find),
            known: RefCell::default(),
            choices: RefCell::default(),
            minted: RefCell::default(),
            imported: vec![],
        }
    }

    pub fn known(&self, name: &str) -> Rc<Known> {
        if let Some(known) = self.known.borrow().get(name) {
            return known.clone();
        }
        // A name asked for while it is being found has nothing yet.
        let mut known = Known::default();
        self.known
            .borrow_mut()
            .insert(name.to_string(), Rc::default());
        for item in (self.find)(name) {
            match item {
                Item::Type(t) if known.ty.is_none() => known.ty = Some(t),
                Item::Passage(p) if !known.passages.contains(&p) => known.passages.push(p),
                _ => {}
            }
        }
        let known = Rc::new(known);
        self.known
            .borrow_mut()
            .insert(name.to_string(), known.clone());
        known
    }

    /// Look `name` up again: more is declared of it by now.
    pub fn forget(&self, name: &str) {
        self.known.borrow_mut().remove(name);
    }

    /// What a type is declared to be, one step down.
    pub fn body(&self, of: &Ty) -> Option<Ty> {
        let Ty::Named(name, args) = of else {
            return None;
        };
        if name == "Result" && args.len() == 2 {
            return Some(Ty::Or(args.clone()));
        }
        if PRIMITIVES.contains(&&name[..]) && name != "Byte" {
            return None;
        }
        match (&name[..], &args[..]) {
            ("Byte", _) => return Some(named("Int")),
            ("False" | "True", _) => return Some(named("Bool")),
            ("Option", [of]) => return Some(Ty::Or(vec![of.clone(), Ty::Nothing])),
            _ => {}
        }
        if let Some(cases) = self.minted.borrow().get(name) {
            return Some(Ty::Choice(cases.clone()));
        }
        let known = self.known(name);
        let declared = known.ty.as_ref()?;
        // `Node(K & V)`, a case of the prelude's `Map`, is no `Node` of
        // a program that takes nothing.
        if !args.is_empty() && args.len() != declared.params.len() {
            return None;
        }
        let vars = declared.params.iter().cloned().zip(args.iter().cloned());
        let body = declared.is();
        let body = body.filled(&vars.collect());
        (body != *of).then_some(body)
    }

    /// The type and those it is a name for, down to what it is made of.
    pub fn chain(&self, of: &Ty) -> Vec<Ty> {
        let mut chain = vec![of.clone()];
        while let Some(body) = self.body(&chain[chain.len() - 1]) {
            if chain.contains(&body) || chain.len() > 50 {
                break;
            }
            chain.push(body);
        }
        chain
    }

    /// The answers of a value that may be refused or missing.
    pub fn may(&self, of: &Ty) -> Option<Vec<Ty>> {
        match self.root(of) {
            Ty::Or(answers) => Some(answers),
            _ => None,
        }
    }

    /// Say that `name` is one of `cases`, where no file does.
    pub fn declare(&self, name: &str, cases: &[Ty]) {
        let mut minted = self.minted.borrow_mut();
        minted.insert(name.to_string(), cases.to_vec());
    }

    pub fn root(&self, of: &Ty) -> Ty {
        self.chain(of).pop().unwrap_or(Ty::Unknown)
    }

    /// The type of the items, for a list.
    pub fn item(&self, of: &Ty) -> Option<Ty> {
        match self.root(of) {
            Ty::Named(name, mut args) if name == "List" && args.len() == 1 => args.pop(),
            Ty::Named(name, _) if name == "List" => Some(Ty::Unknown),
            _ => None,
        }
    }

    /// The type of the items where some are `Nothing`.
    pub fn mixed(&self, items: &[Ty]) -> Option<Ty> {
        let one = items.iter().find(|item| **item != Ty::Nothing)?;
        let is_mixed = items.contains(&Ty::Nothing) && self.item(one).is_none();
        is_mixed.then(|| Ty::Or(vec![one.asked().clone(), Ty::Nothing]))
    }

    /// The parts of a type that puts several together.
    pub fn parts(&self, of: &Ty) -> Vec<Ty> {
        match self.root(of) {
            Ty::And(parts) => parts,
            _ => vec![],
        }
    }

    pub fn part(&self, of: &Ty, name: &str) -> Option<Ty> {
        let parts = self.parts(of);
        parts.into_iter().find(|p| p.head() == Some(name))
    }

    /// What `name` is for an `of`: `Key = "a"` is a `Key(Text)`.
    fn named_by(&self, name: &str, of: &Ty) -> Ty {
        let mut chain = self.chain(of).into_iter();
        if let Some(itself) = chain.find(|ty| ty.head() == Some(name)) {
            return itself;
        }
        let known = self.known(name);
        let mut vars = HashMap::new();
        let params = known.ty.as_ref().and_then(|declared| {
            self.fit(of, &declared.is(), &mut vars)?;
            let params = declared.params.iter();
            let told = |ty: &&Ty| **ty != Ty::Nothing;
            { params.map(|param| vars.get(param).filter(told).cloned()) }.collect()
        });
        Ty::Named(name.to_string(), params.unwrap_or_default())
    }

    /// How far a value is from a type, and how it gets there.
    pub fn fit(
        &self,
        value: &Ty,
        wanted: &Ty,
        vars: &mut HashMap<String, Ty>,
    ) -> Option<(u32, Fit)> {
        if *value == Ty::Unknown || *wanted == Ty::Unknown {
            return Some((30, Fit::Whole));
        }
        if let Some(far) = self.widens(value, wanted, vars) {
            return Some((far, Fit::Whole));
        }
        let root = self.root(wanted);
        if let Ty::Or(answers) = value {
            if matches!(root, Ty::Or(_)) {
                if let Some(far) = self.widens(value, &root, vars) {
                    let is_name = matches!(wanted.head(), Some("Option" | "Result"));
                    return Some((far, if is_name { Fit::Whole } else { Fit::Called }));
                }
            }
            if let Some(far) = self.widens(&answers[0], wanted, vars) {
                return Some((20 + far, Fit::Climbs));
            }
        }
        // Two things made of the same parts are not each other.
        let (from, to) = (self.chain(value), self.chain(wanted));
        let apart = matches!(root, Ty::And(_)) && from.len() > 1;
        if apart && !from[..from.len() - 1].iter().any(|t| to.contains(t)) {
            return None;
        }
        if root != *wanted {
            let far = self.widens(value, &root, vars)?;
            return Some((100 + far, Fit::Called));
        }
        None
    }

    fn widens(&self, value: &Ty, wanted: &Ty, vars: &mut HashMap<String, Ty>) -> Option<u32> {
        if let Ty::Named(name, args) = wanted {
            if args.is_empty() && is_any(name) {
                return match vars.get(name) {
                    Some(bound) if bound != wanted => {
                        let bound = bound.clone();
                        self.widens(value, &bound, &mut HashMap::new()).or_else(|| {
                            // The letter is what both are names for.
                            let far = self.widens(&bound, value, &mut HashMap::new())?;
                            vars.insert(name.clone(), value.clone());
                            Some(far)
                        })
                    }
                    _ => {
                        vars.insert(name.clone(), value.clone());
                        Some(5)
                    }
                };
            }
        }
        for (far, step) in self.chain(value).iter().enumerate() {
            let same = match (step, wanted) {
                (Ty::Named(a, of), Ty::Named(b, to)) if a == b => {
                    if of.len() == to.len() {
                        let fits = of.iter().zip(to).map(|(a, b)| self.widens(a, b, vars));
                        fits.sum::<Option<u32>>()
                    } else {
                        Some(1)
                    }
                }
                (Ty::Or(a), Ty::Or(b))
                | (Ty::Choice(a), Ty::Choice(b))
                | (Ty::And(a), Ty::And(b))
                    if a.len() == b.len() =>
                {
                    let fits = a.iter().zip(b).map(|(a, b)| self.widens(a, b, vars));
                    fits.sum::<Option<u32>>()
                }
                (Ty::To(a, b), Ty::To(c, d)) => {
                    let input = self.widens(c, a, vars).or_else(|| self.widens(a, c, vars));
                    input.and_then(|far| Some(far + self.widens(b, d, vars)?))
                }
                (a, b) if a == b => Some(0),
                (Ty::Unknown, _) | (_, Ty::Unknown) => Some(3),
                _ => None,
            };
            if let Some(more) = same {
                return Some(far as u32 + more);
            }
        }
        // What may be missing goes where it is expected under a name.
        if let (Ty::Or(a), Ty::Or(b)) = (self.root(value), self.root(wanted)) {
            if a.len() == b.len() {
                let mut told = vars.clone();
                let fits = a.iter().zip(&b).map(|(a, b)| self.widens(a, b, &mut told));
                if let Some(far) = fits.sum::<Option<u32>>() {
                    *vars = told;
                    return Some(1 + far);
                }
            }
        }
        // A case goes where its choice is expected.
        let options = match self.root(wanted) {
            Ty::Or(options) | Ty::Choice(options) if !options.contains(wanted) => options,
            _ => return None,
        };
        if self.choices.borrow().contains(wanted) {
            return None;
        }
        self.choices.borrow_mut().push(wanted.clone());
        let fits = options.iter().filter_map(|o| self.widens(value, o, vars));
        let far = fits.min();
        self.choices.borrow_mut().pop();
        far.map(|far| 10 + far)
    }

    /// What an operation answers, its own name left out.
    pub fn done(&self, p: &Passage) -> Option<Ty> {
        let is = p.operation.clone()?;
        // The name of a sign is declared once, for the passages of any file.
        let elsewhere = (is.head() == p.gives()).then(|| self.body(&is)).flatten();
        Some(elsewhere.unwrap_or(is))
    }

    /// The passage of `name` that takes these values.
    pub fn taken(&self, name: &str, args: &[Ty]) -> Option<Taken> {
        let known = self.known(name);
        let mut best: Option<(u32, Taken)> = None;
        for (index, passage) in known.passages.iter().enumerate() {
            if !passage.laws.is_empty() && passage.answers.is_empty() {
                continue;
            }
            let inputs: Vec<Ty> = inputs(passage).iter().map(ty).collect();
            let Some((far, fills, vars)) = self.filling(&inputs, args) else {
                continue;
            };
            // A JSON is read, rather than taken for any text.
            let reads = inputs.iter().any(|input| self.is_json(input));
            if far > 0 && !reads && matches!(args, [one] if self.is_read(name, one)) {
                continue;
            }
            if best.as_ref().is_some_and(|(least, _)| *least <= far) {
                continue;
            }
            let answers = passage.answers.iter().flat_map(|a| match ty(a) {
                Ty::Named(name, mut of) if name == "Future" => match of.remove(0) {
                    Ty::Or(answers) => answers,
                    answer => vec![answer],
                },
                ty => vec![ty],
            });
            let mut answers: Vec<Ty> = answers.map(|ty| ty.filled(&vars)).collect();
            if let Some(is) = self.done(passage) {
                answers[0] = is.filled(&vars);
            }
            let taken = Taken {
                passage: known.clone(),
                index,
                fills,
                answers,
                inputs: inputs.iter().map(|i| i.filled(&vars)).collect(),
            };
            best = Some((far, taken));
        }
        // A thing given all its parts is made of them.
        let made = self.filling(&self.parts(&named(name)), args);
        let made = made.filter(|_| !args.is_empty()).map(|(far, ..)| far);
        // Given again with some of its parts, by their names, it is remade.
        let made = made.or_else(|| self.remade(name, args));
        // A thing is what it is a name for: no passage from further away.
        let is = match args {
            [one] => self.chain(one).iter().position(|t| t.head() == Some(name)),
            _ => None,
        };
        let is = is.map(|far| far as u32);
        let near = |far: u32| made.is_none_or(|made| far <= made) && is.is_none_or(|is| far < is);
        let best = best.filter(|(far, _)| near(*far));
        best.map(|(_, taken)| taken)
    }

    /// How far from a `name` the one among `args` is that the others, each
    /// one of its parts by its name, are put in.
    fn remade(&self, name: &str, args: &[Ty]) -> Option<u32> {
        let parts = self.parts(&named(name));
        let is_part = |arg: &&Ty| parts.iter().any(|part| part.head() == arg.head());
        let (given, whole): (Vec<&Ty>, Vec<&Ty>) = args.iter().partition(is_part);
        let ([whole], false) = (&whole[..], given.is_empty()) else {
            return None;
        };
        let mut chain = self.chain(whole).into_iter();
        chain
            .position(|t| t.head() == Some(name))
            .map(|far| far as u32)
    }

    /// The nearest way to give each input one of the values.
    pub fn filling(&self, inputs: &[Ty], args: &[Ty]) -> Option<Filling> {
        let fits = inputs.len() == args.len();
        fits.then(|| self.fill(inputs, args, &mut vec![], &HashMap::new(), u32::MAX))?
    }

    /// Two inputs of different types whose values could be exchanged.
    pub fn unsaid<'t>(
        &self,
        inputs: &'t [Ty],
        args: &[Ty],
        fills: &[(usize, Fit)],
    ) -> Option<(&'t Ty, &'t Ty)> {
        let far = |arg: usize, input: &Ty| {
            let fit = self.fit(&args[arg], input, &mut HashMap::new());
            fit.map(|(far, _)| far)
        };
        let pairs = (0..inputs.len()).flat_map(|b| (0..b).map(move |a| (a, b)));
        let said = |(a, b): (usize, usize)| {
            let (one, other) = (&inputs[a], &inputs[b]);
            let exchanged = far(fills[a].0, other).zip(far(fills[b].0, one));
            let given = far(fills[a].0, one).zip(far(fills[b].0, other));
            let is_open = one.head().is_none_or(is_any) || other.head().is_none_or(is_any);
            let same = exchanged.map(|(a, b)| a + b) == given.map(|(a, b)| a + b);
            // `Expected = 3`, beside what goes by another name.
            let heads = [a, b].map(|at| args[fills[at].0].head());
            let is_told =
                heads[0] != heads[1] && (heads[0] == one.head() || heads[1] == other.head());
            (one != other && !is_open && same && !is_told).then_some((one, other))
        };
        { pairs }.find_map(said)
    }

    fn fill(
        &self,
        inputs: &[Ty],
        args: &[Ty],
        used: &mut Vec<usize>,
        vars: &HashMap<String, Ty>,
        limit: u32,
    ) -> Option<Filling> {
        let Some(input) = inputs.get(used.len()) else {
            return Some((0, vec![], vars.clone()));
        };
        let mut best: Option<Filling> = None;
        let mut limit = limit;
        for i in 0..args.len() {
            // Two values of one type go in the order they are written.
            let is_twin = |j: usize| !used.contains(&j) && args[j] == args[i];
            if used.contains(&i) || (0..i).any(is_twin) {
                continue;
            }
            let mut vars = vars.clone();
            // What is no nearer than the best is not tried.
            let fit = self.fit(&args[i], input, &mut vars);
            let Some((far, fit)) = fit.filter(|(far, _)| *far < limit) else {
                continue;
            };
            used.push(i);
            let rest = self.fill(inputs, args, used, &vars, limit - far);
            used.pop();
            if let Some((more, mut fills, vars)) = rest {
                limit = far + more;
                fills.insert(0, (i, fit));
                best = Some((limit, fills, vars));
            }
        }
        best
    }

    /// What `X(…)` gives, X a builtin operation.
    pub fn builtin(&self, name: &str, args: &[Ty]) -> Option<Ty> {
        let item = |i: usize| args.get(i).and_then(|a| self.item(a));
        let listed = args.iter().position(|a| self.item(a).is_some());
        let stream_of = |a: &Ty| match self.root(a) {
            Ty::Named(name, mut of) if name == "Stream" => of.pop(),
            _ => None,
        };
        let streamed = args.iter().find_map(stream_of);
        let is_open = |a: &Ty| *a == Ty::Unknown || a.head().is_some_and(is_any);
        let maybe = |ty: Ty| Ty::Or(vec![ty, Ty::Nothing]);
        Some(match name {
            "BitAnd" | "BitOr" | "BitXor" | "ShiftedLeft" | "ShiftedRight" => named("Int"),
            // How many times 3 kg goes into 10 kg has no unit.
            "Quotient" if args.len() == 2 && self.measure(&args[1]).is_some() => named("Int"),
            "Quotient" | "Remainder" => self.number(args.first()?),
            "Length" if args.len() == 1 => named("Int"),
            "ByteAt" => maybe(named("Byte")),
            "Substring" => named("Text"),
            "At" | "First" if streamed.is_some() => maybe(streamed?),
            "At" | "First" => maybe(item(listed.or(args.iter().position(is_open))?)?),
            "Skipped" | "Taken" => {
                let from = listed.or(args.iter().position(|a| stream_of(a).is_some()));
                from.map_or(args.last(), |i| args.get(i))?.clone()
            }
            "Folded" => args.iter().find_map(|a| self.goes_to(a))?,
            "Mapped" | "Unfolded" => Ty::Named("Stream".to_string(), vec![Ty::Unknown]),
            "Parallel" => list(args.first()?.clone()),
            "Race" => args.first()?.clone(),
            "List" => list(args.first().cloned().unwrap_or(Ty::Unknown)),
            _ => return None,
        })
    }

    /// The type of an expression, its names bound by `scope`.
    pub fn infer(&self, node: &Node, scope: &Scope) -> Ty {
        if let Some((_, ty)) = scope.told.iter().rev().find(|(of, _)| of == node) {
            return ty.clone();
        }
        match &node.kind {
            Kind::Name(name) if name == "Nothing" => Ty::Nothing,
            Kind::Name(name) => match self.said(name, scope) {
                Said::Bound(ty) | Said::Part(_, ty) | Said::Answer(_, ty) => ty,
                Said::Constant if name == "False" || name == "True" => named("Bool"),
                Said::Constant | Said::Free => named(name),
            },
            Kind::Nth(of, _) => match (&of.kind, of.head()) {
                (Kind::Name(_), Some(name)) => {
                    let nth = super::printer::line(node);
                    let known = scope.names.get(&nth).cloned();
                    known.unwrap_or_else(|| named(name))
                }
                _ => self.infer(of, scope),
            },
            Kind::Int(_) => named("Int"),
            Kind::Float(_) => named("Float"),
            Kind::Measure(_, unit) => self.measured(unit),
            Kind::Text(_) => named("Text"),
            Kind::Json(_) => named("Json"),
            Kind::Html(_) => named("Html"),
            Kind::Empty(of) => ty(of),
            Kind::Of(name, args) => {
                let args: Vec<Ty> = args.iter().map(|a| self.infer(a, scope)).collect();
                self.of(name, &args, scope)
            }
            Kind::Called(name, of) => self.named_by(name, &self.infer(of, scope)),
            Kind::And(items) => Ty::And(items.iter().map(|i| self.infer(i, scope)).collect()),
            Kind::Or(_) => named("Bool"),
            Kind::Then(items) => {
                let mut all: Vec<Ty> = items.iter().map(|i| self.infer(i, scope)).collect();
                // A list among things it could not hold is one of them.
                let holds = |of: &Ty| {
                    let fits = |t: &Ty| self.fit(t, of, &mut HashMap::new()).is_some();
                    all.iter().all(|t| self.item(t).is_some() || fits(t))
                };
                let mut lists = all
                    .iter()
                    .filter(|t| self.item(t).is_some_and(|of| holds(&of)));
                match (self.mixed(&all), lists.next()) {
                    (Some(item), _) => list(item),
                    (None, Some(list)) => self.root(list),
                    _ => list(all.remove(0)),
                }
            }
            Kind::With(a, _) | Kind::Without(a, _) => self.infer(a, scope),
            Kind::Compare(..) => named("Bool"),
            Kind::Math(sign, a, b) => {
                self.reckoned(*sign, &self.infer(a, scope), &self.infer(b, scope))
            }
            Kind::Old(of) | Kind::New(of) => self.infer(of, scope),
            Kind::Arrow(..) => ty(node),
            Kind::Passage(p) => {
                let mut inputs: Vec<Ty> = p.inputs.iter().map(ty).collect();
                let input = match inputs.len() {
                    1 => inputs.remove(0),
                    _ => Ty::And(inputs),
                };
                Ty::To(Box::new(input), Box::new(answer(&p.answers)))
            }
        }
    }

    /// What `name` speaks of where it stands alone.
    pub fn said(&self, name: &str, scope: &Scope) -> Said {
        if let Some(ty) = scope.names.get(name) {
            return Said::Bound(ty.clone());
        }
        if scope.any {
            let nothing = self.root(&named(name)) == Ty::Nothing;
            let known = self.known(name);
            let is_free = is_any(name) || known.ty.is_some() && !nothing || is_primitive(name);
            return match is_free {
                true => Said::Free,
                false => Said::Constant,
            };
        }
        let mut owners = scope.names.iter().filter_map(|(owner, ty)| {
            let part = self.part(ty, name)?;
            Some((owner, part))
        });
        if let (Some((owner, part)), None) = (owners.next(), owners.next()) {
            return Said::Part(owner.clone(), part);
        }
        let known = self.known(name);
        if known.passages.is_empty() {
            let holds = known
                .ty
                .as_ref()
                .is_some_and(|t| ty(&t.body) != Ty::Nothing);
            return match holds || is_any(name) {
                true => Said::Free,
                false => Said::Constant,
            };
        }
        // `X()` is said when nothing is given.
        let given = known.passages.iter().filter(|p| !inputs(p).is_empty());
        let mut answers = given.filter_map(|p| {
            let takes = |wanted: &Node| {
                let wanted = ty(wanted);
                let mut of = scope.names.iter().filter(|(owner, ty)| {
                    owner.as_str() == wanted.head().unwrap_or_default()
                        && self.widens(ty, &wanted, &mut HashMap::new()).is_some()
                });
                Some(of.next()?.0.clone())
            };
            let from = inputs(p).iter().map(takes).collect::<Option<Vec<_>>>()?;
            Some((from, answer(&p.answers)))
        });
        match (answers.next(), answers.next()) {
            (Some((from, ty)), None) => Said::Answer(from, ty),
            _ => Said::Free,
        }
    }

    /// What the passage that `name` holds answers.
    pub fn called(&self, name: &str, scope: &Scope) -> Option<Ty> {
        let value = match scope.names.get(name) {
            Some(value) => self.root(value),
            None if scope.any && !is_primitive(name) => self.root(&named(name)),
            None => return None,
        };
        match value {
            Ty::To(_, to) => Some(*to),
            _ => None,
        }
    }

    pub fn of(&self, name: &str, args: &[Ty], scope: &Scope) -> Ty {
        if let Some(to) = self.called(name, scope) {
            return to;
        }
        if let [of] = args {
            if let Some(part) = self.part(of.asked(), name) {
                return part;
            }
        }
        if self.is_already(name, args) {
            return named(name);
        }
        if let ("List", [_, _]) = (name, args) {
            if let Some(to) = args.iter().find_map(|a| self.goes_to(a)) {
                return gathered(to);
            }
        }
        if let Some(taken) = self.taken(name, args) {
            return match taken.answers.len() {
                1 => taken.answers[0].clone(),
                _ => Ty::Or(taken.answers),
            };
        }
        if let Some(ty) = self.builtin(name, args) {
            return ty;
        }
        if let ("Option", [of]) = (name, args) {
            return Ty::Or(vec![of.asked().clone(), Ty::Nothing]);
        }
        if let [of] = args {
            if let Some(item) = self.each(name, of.asked()) {
                return gathered(self.of(name, &[item], scope));
            }
            if self.is_read(name, of) {
                return Ty::Or(vec![named(name), named("MalformedJson")]);
            }
        }
        named(name)
    }

    /// What a passage taken as a value gives.
    pub fn goes_to(&self, of: &Ty) -> Option<Ty> {
        match self.root(of) {
            Ty::To(_, to) => Some(*to),
            _ => None,
        }
    }

    /// Whether `X(Y)` says what a Y is already: no passage to an X takes
    /// anything nearer to it. A `List(Y)` holds it.
    pub fn is_already(&self, name: &str, args: &[Ty]) -> bool {
        let [of] = args else { return false };
        if name == "List" {
            return false;
        }
        let chain = self.chain(of);
        let mut names = chain.iter().skip(1).map(Ty::head);
        let Some(at) = names.position(|head| head == Some(name)) else {
            return false;
        };
        let known = self.known(name);
        let mut firsts = { known.passages.iter() }.filter_map(|p| match inputs(p) {
            [one] => one.head(),
            _ => None,
        });
        // `Neg = Expr`, a case of the `Expr` it holds.
        let is_case = |case: &Ty| chain.iter().any(|t| t.head() == case.head());
        let is_told = match self.root(&named(name)) {
            Ty::And(_) => true,
            Ty::Choice(cases) => cases.iter().any(is_case),
            _ => false,
        };
        (is_told || !known.passages.is_empty())
            && firsts.all(|first| chain[..=at].iter().all(|t| t.head() != Some(first)))
    }

    /// Whether `name` is a part of the world the host answers for.
    pub fn is_world(&self, name: &str) -> bool {
        let known = self.known(name);
        let is_bare = |t: &&Type| t.is() == Ty::Nothing;
        let ty = known.ty.as_ref().filter(is_bare);
        ty.is_some_and(|t| names_interface(&core::name(name), t.span))
    }

    /// Whether `name`, written at `at`, is a type: one of another folder
    /// that the file does not import leaves the name free.
    pub fn names_type(&self, name: &str, at: Span) -> bool {
        let known = self.known(name);
        let folder = |span: Span| {
            let path = crate::error::file_path(span.file)?;
            // The library's own files are of no folder here.
            let is_local = std::path::Path::new(&path).is_absolute();
            let folder = path.rsplit_once(['/', '\\'])?.0;
            is_local.then(|| folder.to_string())
        };
        let is_far = known.ty.as_ref().is_some_and(|t| {
            let (of, here) = (folder(t.span), folder(at));
            of.is_some() && here.is_some() && of != here && !self.imported.iter().any(|n| n == name)
        });
        self.is_type(name) && !is_far
    }

    pub fn is_type(&self, name: &str) -> bool {
        self.known(name).ty.is_some() || is_primitive(name)
    }

    /// Whether `X(Json)` reads an X, which the text may not hold.
    pub fn is_read(&self, name: &str, from: &Ty) -> bool {
        let is_made = matches!(
            self.root(&named(name)),
            Ty::And(_) | Ty::Choice(_) | Ty::Or(_)
        );
        self.is_json(from) && (is_made || self.item(&named(name)).is_some())
    }

    fn is_json(&self, of: &Ty) -> bool {
        { self.chain(of.asked()).iter() }.any(|t| t.head() == Some("Json"))
    }

    /// The item of a list that `X(Y)` gives the X of each item of: not the
    /// JSON of a list, one text, nor a list that is a case of X.
    pub fn each(&self, name: &str, of: &Ty) -> Option<Ty> {
        let item = self
            .item(of)
            .filter(|_| self.is_type(name) && !matches!(name, "Encoded" | "List"))?;
        let is_case = |case: &Ty| case.head() == of.head();
        if matches!(self.root(&named(name)), Ty::Choice(cases) if cases.iter().any(is_case)) {
            return None;
        }
        let is_given = self.part(&item, name).is_some()
            || self.taken(name, std::slice::from_ref(&item)).is_some();
        is_given.then_some(item)
    }
}

/// Whether the type declared at `span` is named as its binding file's
/// interface is.
pub fn names_interface(name: &str, span: Span) -> bool {
    let path = crate::error::file_path(span.file).unwrap_or_default();
    let path = path.replace('\\', "/");
    let module = path.strip_suffix("/main.can").unwrap_or_default();
    let folder = module.rsplit('/').next().unwrap_or_default();
    path.contains('@') && folder.replace('-', "") == name.to_lowercase()
}

/// `Name = X`, an X given as a Name.
pub fn called(node: &Node) -> Option<(&str, &Node)> {
    match &node.kind {
        Kind::Called(name, value) => Some((name, value)),
        _ => None,
    }
}

/// The inputs of a passage: none where it starts from `Nothing`.
pub fn inputs(p: &Passage) -> &[Node] {
    match &p.inputs[..] {
        [Node {
            kind: Kind::Name(name),
            ..
        }] if name == "Nothing" => &[],
        inputs => inputs,
    }
}

/// The letters `ty` holds, each once.
pub fn letters_of(ty: &Ty) -> Vec<String> {
    let mut out: Vec<String> = match ty {
        Ty::Named(name, _) if is_any(name) => vec![name.clone()],
        Ty::Named(_, of) | Ty::Or(of) | Ty::Choice(of) | Ty::And(of) => {
            of.iter().flat_map(letters_of).collect()
        }
        Ty::To(a, b) => [letters_of(a), letters_of(b)].concat(),
        Ty::Nothing | Ty::Unknown => vec![],
    };
    out.sort();
    out.dedup();
    out
}

pub fn answer(answers: &[Node]) -> Ty {
    match answers {
        [one] => ty(one),
        several => Ty::Or(several.iter().map(ty).collect()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_interface_is_found_whatever_separates_folders() {
        for separator in ["/", "\\"] {
            let folders = ["wasi", "clocks@0.3.0", "monotonic-clock", "main.can"];
            let file = crate::error::file_id(&folders.join(separator));
            let span = Span {
                file,
                ..Span::default()
            };
            assert!(names_interface("MonotonicClock", span));
            assert!(!names_interface("Mark", span));
        }
    }
}
