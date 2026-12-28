//! The laws of a passage as one decision: each question is asked once, and
//! every way through it has exactly one answer.

use super::core::{self, *};
use super::elaborate::{case_of, several, spelled, wrong, Elaborator};
use super::parser::asserted;
use super::printer;
use super::spans::bare_body;
use super::tree::*;
use super::types::*;
use super::units::written;
use crate::ast::{self, Expr, TypeExpr};
use crate::error::{Result, Span};
use std::collections::HashMap;

/// What a number may be, from one to another.
type Ranges = Vec<(i64, i64)>;

/// What is known at one point of the decision.
#[derive(Clone, Default)]
pub struct State {
    /// Each name, its type and how the core reads it.
    names: HashMap<String, (Ty, Expr)>,
    /// What an expression is, where its case has been asked.
    pub told: Vec<(Node, Expr, Ty)>,
    facts: Vec<(Node, bool)>,
    /// The numbers each may be, counted as the last one asked about is.
    numbers: Vec<(Node, Ranges, Option<Scale>)>,
    /// How the first stands to the second: less, equal, greater.
    pairs: Vec<(Node, Node, u8)>,
    texts: Vec<(Node, Is)>,
    /// The way here, for an error.
    path: Vec<String>,
    /// What the header says it touches.
    pub world: Vec<String>,
    /// What the header answers, where a refusal climbs only into it.
    answers: Vec<Ty>,
    /// Whether a name nobody gives stands for any value of its type.
    pub open: bool,
    /// Whether even a name that a passage answers does.
    pub any: bool,
}

#[derive(Clone)]
enum Is {
    One(String),
    NoneOf(Vec<String>),
}

const LESS: u8 = 1;
const EQUAL: u8 = 2;
const GREATER: u8 = 4;

fn mask(sign: Sign) -> u8 {
    match sign {
        Sign::Equal => EQUAL,
        Sign::Greater => GREATER,
        Sign::GreaterOrEqual => GREATER | EQUAL,
        Sign::Less => LESS,
        Sign::LessOrEqual => LESS | EQUAL,
        Sign::NotEqual => LESS | GREATER,
    }
}

fn swapped(mask: u8) -> u8 {
    (mask & EQUAL) | (mask & LESS) << 2 | (mask & GREATER) >> 2
}

/// The operation for `mask`, and whether it says the contrary.
fn operation(mask: u8) -> (&'static str, bool) {
    match mask {
        LESS => ("lt", false),
        3 => ("Le", false),
        EQUAL => ("eq", false),
        GREATER => ("Gt", false),
        6 => ("Ge", false),
        _ => ("eq", true),
    }
}

impl State {
    pub fn open() -> Self {
        State {
            open: true,
            ..State::default()
        }
    }

    /// Where a law speaks of any value.
    pub fn any() -> Self {
        State {
            any: true,
            ..State::open()
        }
    }

    /// Where an example stands: nothing takes what is refused.
    pub fn example() -> Self {
        State {
            answers: vec![named("Bool")],
            ..State::open()
        }
    }

    pub fn of(p: &Passage) -> Self {
        let mut st = State::default();
        if p.answers[0].kind != Kind::Int(0) {
            st.answers = p.answers.iter().map(ty).collect();
        }
        st.enter(p);
        st
    }

    /// Bind what the header of `p` names.
    pub fn enter(&mut self, p: &Passage) {
        for input in inputs(p).iter().chain(&p.world) {
            let Some(head) = input.head() else { continue };
            self.forget(head);
            self.bind(head, ty(input));
            if let Kind::Nth(_, n) = &input.kind {
                let one = part(
                    var(&core::name(head), input.span),
                    &n.to_string(),
                    input.span,
                );
                self.names.insert(format!("{head} {n}"), (ty(input), one));
            }
        }
        let world = p.world.iter().filter_map(Node::head);
        self.world.extend(world.map(str::to_string));
    }

    /// What is known of the `name` that another one hides.
    fn forget(&mut self, name: &str) {
        self.names.remove(name);
        let core = core::name(name);
        let other = |node: &Node| {
            let mut other = true;
            each_name(node, &mut |said| other &= said != name);
            other
        };
        self.told
            .retain(|(node, value, _)| other(node) && !starts(value, &core));
        self.facts.retain(|(node, _)| other(node));
        self.numbers.retain(|(node, ..)| other(node));
        self.pairs.retain(|(a, b, _)| other(a) && other(b));
        self.texts.retain(|(node, _)| other(node));
    }

    pub fn bind(&mut self, name: &str, ty: Ty) {
        let core = var(&core::name(name), Span::default());
        self.names.insert(name.to_string(), (ty, core));
    }

    pub fn scope(&self) -> Scope {
        let names = self.names.iter();
        Scope {
            names: names.map(|(n, (ty, _))| (n.clone(), ty.clone())).collect(),
            told: { self.told.iter() }
                .map(|(n, _, ty)| (n.clone(), ty.clone()))
                .collect(),
            any: self.any,
        }
    }

    /// How the core reads the value `name`.
    pub fn value(&self, name: &str, span: Span) -> Expr {
        match self.names.get(name) {
            Some((_, Expr::Ident(i))) => var(&i.name, span),
            Some((_, value)) => value.clone(),
            None => var(&core::name(name), span),
        }
    }

    /// The core name of the value `name`.
    pub fn spelling(&self, name: &str) -> String {
        match self.value(name, Span::default()) {
            Expr::Ident(i) => i.name,
            _ => core::name(name),
        }
    }

    fn with(&self, told: String) -> Self {
        let mut st = self.clone();
        st.path.push(told);
        st
    }

    /// The numbers that `node` may still be.
    fn known(&self, node: &Node) -> Ranges {
        let known = self.numbers.iter().find(|(of, ..)| of == node);
        // A length is never negative.
        let least = match node.head() {
            Some("Length") => 0,
            _ => i64::MIN,
        };
        known.map_or(vec![(least, i64::MAX)], |(_, known, _)| known.clone())
    }

    /// With `node` known to be one of `known`.
    fn within(&self, node: &Node, known: Ranges, like: Option<Scale>) -> Self {
        let mut st = self.clone();
        st.numbers.retain(|(of, ..)| of != node);
        st.numbers.push((node.clone(), known, like));
        st
    }

    /// With what `node` gives read by the name of its type.
    fn given_by(mut self, node: &Node, of: &str) -> Self {
        if !matches!(node.kind, Kind::Name(_)) {
            let value = var(&core::name(of), node.span);
            self.told.push((node.clone(), value, named(of)));
        }
        self
    }

    fn way(&self) -> String {
        let numbers = self.numbers.iter().map(|(of, known, like)| {
            let of = printer::line(of);
            let said = |n| written(n, like.as_ref());
            match known[..] {
                [(i64::MIN, most)] => format!("{of} <= {}", said(most)),
                [(least, i64::MAX)] => format!("{of} >= {}", said(least)),
                [(least, most)] if least == most => format!("{of} = {}", said(least)),
                [(least, most)] => format!("{} <= {of} <= {}", said(least), said(most)),
                _ => format!("{of} is another number"),
            }
        });
        let said: Vec<String> = self.path.iter().cloned().chain(numbers).collect();
        match said.is_empty() {
            true => String::new(),
            false => format!(" when `{}`", said.join(" & ")),
        }
    }
}

/// Whether `value` is read from the name `core`.
fn starts(value: &Expr, core: &str) -> bool {
    match value {
        Expr::Ident(i) => i.name == core,
        Expr::FieldAccess { receiver, .. } => starts(receiver, core),
        _ => false,
    }
}

/// A law, and what it does.
#[derive(Clone)]
pub struct Cased {
    law: Law,
    role: Role,
}

#[derive(Clone, PartialEq)]
enum Role {
    /// Gives the answer of that rank.
    Answers(usize),
    /// Says what a name stands for.
    Names(String),
    /// Changes the world.
    Acts,
}

impl Cased {
    pub fn new(of: &Elaborator, p: &Passage, law: &Law) -> Result<Self> {
        let law = law.clone();
        let entry = p.answers[0].kind == Kind::Int(0);
        let role = match &law.left.kind {
            Kind::New(_) => Role::Acts,
            Kind::Int(n) if entry => Role::Answers(*n as usize),
            Kind::Name(name) => {
                let rank = { p.answers.iter() }.position(|a| a.head() == Some(name));
                let is_case = || {
                    let cases = of.env.root(&ty(&p.answers[0]));
                    let is_one = |all: &[Ty]| all.iter().any(|case| case.head() == Some(name));
                    let is_missing = name == "Nothing";
                    matches!(cases, Ty::Choice(all) if is_one(&all) || is_missing)
                };
                match rank {
                    Some(rank) => Role::Answers(rank),
                    None if law.right.is_some() => {
                        if inputs(p).iter().any(|i| i.kind == Kind::Name(name.clone())) {
                            let message = format!("`{name}` is given: no line says what it is");
                            return wrong(message, law.span);
                        }
                        let st = State::of(p);
                        let said = p
                            .laws
                            .iter()
                            .filter(|other| *other != &law)
                            .flat_map(|other| {
                                let left =
                                    Some(&other.left).filter(|l| !matches!(l.kind, Kind::Name(_)));
                                left.into_iter().chain(&other.right).chain(&other.when)
                            });
                        if !{ said }.any(|node| of.speaks(node, name, &st)) {
                            let message = format!("`{name}` is said here and nothing speaks of it");
                            return wrong(message, law.span);
                        }
                        Role::Names(name.clone())
                    }
                    None if is_case() => {
                        let asked = p.gives().unwrap_or_default();
                        let message = format!("`{name}` is a case: write `{asked} = {name}`");
                        return wrong(message, law.span);
                    }
                    None if law.acts => Role::Acts,
                    None => {
                        let message = format!("`{name}` is not what this passage answers");
                        return wrong(message, law.span);
                    }
                }
            }
            _ if law.acts && law.right.is_none() => Role::Acts,
            _ => {
                return wrong(
                    format!(
                        "`{}` is not what this passage answers",
                        printer::line(&law.left)
                    ),
                    law.span,
                )
            }
        };
        Ok(Cased { law, role })
    }

    /// The law as what its left side equals.
    pub fn said(law: &Law) -> Result<Self> {
        let mut law = law.clone();
        let is_true = Node::name("True", law.span);
        law.right.get_or_insert(is_true);
        Ok(Cased {
            law,
            role: Role::Answers(0),
        })
    }
}

/// What has to be asked before a condition is settled.
enum Question {
    Case(Node, Ty),
    Fact(Node),
    /// How it stands to a number written there.
    Number(Node, u8, Node),
    Numbers(Node, Vec<i64>),
    Pair(Node, Node, u8),
    Text(Node),
}

enum Told {
    Yes,
    No,
    Ask(Box<Question>),
}

fn told(is: bool) -> Told {
    match is {
        true => Told::Yes,
        false => Told::No,
    }
}

fn not(it: Told) -> Told {
    match it {
        Told::Yes => Told::No,
        Told::No => Told::Yes,
        ask => ask,
    }
}

impl Elaborator<'_> {
    /// The body that `laws` leave under `st`.
    pub fn decide(&self, laws: Vec<Cased>, st: &State, goal: &[Ty]) -> Result<Vec<Expr>> {
        let all = laws.clone();
        let mut left = Vec::new();
        let mut answer: Option<Cased> = None;
        let mut ask: Option<(usize, Box<Question>)> = None;
        for law in laws {
            let (is, unnamed) = self.so_far(&law.law.when, &all, st)?;
            if let (Told::Yes, Some(name)) = (&is, unnamed) {
                return self.name_it(&[&name], all, st, goal);
            }
            match is {
                Told::No => continue,
                Told::Yes => {
                    let mut law = law;
                    law.law.when = None;
                    let says = matches!(law.role, Role::Answers(_));
                    match &answer {
                        Some(other) if says && !same(other, &law) => {
                            return wrong(
                                format!(
                                    "two answers{}: `{}` and `{}`",
                                    st.way(),
                                    said(&other.law),
                                    said(&law.law)
                                ),
                                law.law.span,
                            );
                        }
                        None if says => answer = Some(law.clone()),
                        _ => {}
                    }
                    left.push(law);
                }
                Told::Ask(question) => {
                    // An answer is looked for first, then what acts.
                    let rank = match law.role {
                        Role::Answers(_) => 0,
                        Role::Acts => 1,
                        Role::Names(_) => 2,
                    };
                    if rank < 2 && ask.as_ref().is_none_or(|(least, _)| rank < *least) {
                        ask = Some((rank, question));
                    }
                    left.push(law);
                }
            }
        }
        match (answer, ask) {
            (Some(law), Some((0, _))) => {
                // The other answers must be out: that is checked, not asked.
                let (others, rest): (Vec<_>, Vec<_>) = left
                    .into_iter()
                    .partition(|l| matches!(l.role, Role::Answers(_)));
                self.alone(&others, &rest, st)?;
                let mut laws = rest;
                laws.push(law);
                self.decide(laws, st, goal)
            }
            (_, Some((_, question))) => self.split(*question, left, st, goal),
            (answer, None) => self.leaf(answer, left, st, goal),
        }
    }

    /// What `when` comes to under `st`, up to what speaks of a name that a
    /// law of `laws` still has to give: that name, too.
    fn so_far(
        &self,
        when: &Option<Node>,
        laws: &[Cased],
        st: &State,
    ) -> Result<(Told, Option<String>)> {
        let Some(when) = when else {
            return Ok((Told::Yes, None));
        };
        let conds = match &when.kind {
            Kind::And(conds) => &conds[..],
            _ => std::slice::from_ref(when),
        };
        let unnamed = conds.iter().map(|cond| self.unnamed(cond, laws, st));
        match { unnamed }
            .enumerate()
            .find_map(|(at, name)| Some((at, name?)))
        {
            Some((at, name)) => Ok((self.all(&conds[..at], false, st)?, Some(name))),
            None => Ok((self.told(when, st)?, None)),
        }
    }

    /// Whether at most one of `laws` holds in every case, `rest` being the
    /// names they may speak of.
    fn alone(&self, laws: &[Cased], rest: &[Cased], st: &State) -> Result<()> {
        let mut yes: Option<&Cased> = None;
        let mut ask = None;
        for law in laws {
            let (is, unnamed) = self.so_far(&law.law.when, rest, st)?;
            if let (Told::Yes, Some(name)) = (&is, unnamed) {
                let mine = rest.iter().filter(|l| l.role == Role::Names(name.clone()));
                for named in mine {
                    match self.so_far(&named.law.when, rest, st)? {
                        (Told::No, _) | (Told::Yes, Some(_)) => {}
                        (Told::Yes, None) => {
                            let mut st = st.clone();
                            let right = named
                                .law
                                .right
                                .as_ref()
                                .expect("a name stands for something");
                            let is = match self.env.is_type(&name) {
                                true => super::types::named(&name),
                                false => self.env.infer(right, &st.scope()),
                            };
                            st.bind(&name, is);
                            return self.alone(laws, rest, &st);
                        }
                        (Told::Ask(question), _) => ask = Some(question),
                    }
                }
                continue;
            }
            match is {
                Told::No => {}
                Told::Yes => match yes {
                    Some(other) if !same(other, law) => {
                        return wrong(
                            format!(
                                "two answers{}: `{}` and `{}`",
                                st.way(),
                                said(&other.law),
                                said(&law.law)
                            ),
                            law.law.span,
                        )
                    }
                    _ => yes = Some(law),
                },
                Told::Ask(question) => ask = Some(question),
            }
        }
        let Some(question) = ask else { return Ok(()) };
        for (_, st) in self.ways(&question, laws, st)? {
            self.alone(laws, rest, &st)?;
        }
        Ok(())
    }

    /// The name that `node` speaks of and that a law still has to give.
    fn unnamed(&self, node: &Node, laws: &[Cased], st: &State) -> Option<String> {
        let names = laws.iter().filter_map(|law| match &law.role {
            Role::Names(name) if !st.names.contains_key(name) => Some(name),
            _ => None,
        });
        let mut names = names.filter(|name| self.speaks(node, name, st));
        names.next().cloned()
    }

    /// Whether `node` speaks of `name`, or of a part of it.
    fn speaks(&self, node: &Node, name: &str, st: &State) -> bool {
        let mut found = false;
        node.each(&mut |n| match &n.kind {
            Kind::Name(said) => {
                found |= said == name || {
                    !st.names.contains_key(said) && self.env.part(&named(name), said).is_some()
                }
            }
            // `Test(Entry)` calls the passage that Test is.
            Kind::Of(said, _) => {
                found |= said == name && self.env.known(name).passages.is_empty();
            }
            _ => {}
        });
        found
    }

    /// Give `name` its value, then go on.
    fn name_it(
        &self,
        names: &[&str],
        laws: Vec<Cased>,
        st: &State,
        goal: &[Ty],
    ) -> Result<Vec<Expr>> {
        let name = names[names.len() - 1];
        let (mine, rest): (Vec<_>, Vec<_>) = laws
            .into_iter()
            .partition(|l| l.role == Role::Names(name.to_string()));
        // What a name stands for may need another, said first.
        let first = |other: &str, laws| match names.contains(&other) {
            true => wrong(
                format!("what `{other}` stands for needs `{other}` itself"),
                mine[0].law.span,
            ),
            false => self.name_it(&[names, &[other]].concat(), laws, st, goal),
        };
        let mut said = Vec::new();
        for law in &mine {
            let all = || mine.iter().chain(&rest).cloned().collect();
            match self.so_far(&law.law.when, &rest, st)? {
                (Told::Ask(question), _) => return self.split(*question, all(), st, goal),
                (Told::Yes, Some(other)) => return first(&other, all()),
                (Told::Yes, None) => said.push(law.clone()),
                (Told::No, _) => {}
            }
        }
        let Some(Cased { law, .. }) = said.first() else {
            let message = format!("nothing says what `{name}` is{}", st.way());
            return wrong(message, mine[0].law.span);
        };
        let right = law.right.as_ref().expect("a name stands for something");
        if let Some(other) = self.unnamed(right, &rest, st) {
            let laws = said.iter().chain(&rest).cloned().collect();
            return first(&other, laws);
        }
        let span = law.span;
        let is_declared = self.env.names_type(name, span);
        let made = match is_declared {
            true => self.made(right, &named(name), st)?,
            false => None,
        };
        let (value, from) = match made {
            Some(value) => (value, named(name)),
            None if is_declared => self.valued(right, &named(name), st)?,
            None => self.value(right, st)?,
        };
        let is_known = from != Ty::Unknown && from.head().is_none_or(|of| !is_any(of));
        let fits = |of: &Ty| {
            self.env
                .fit(of, &named(name), &mut HashMap::new())
                .is_some()
        };
        let fits = fits(&from) || self.env.may(&from).is_some_and(|answers| fits(&answers[0]));
        if is_declared && is_known && !fits && !self.in_law.get() {
            let (is, from) = (self.env.root(&named(name)), spelled(&from));
            return wrong(
                format!(
                    "`{name}` is already a type, a `{}`, and this is a `{from}`: give this value another name",
                    spelled(&is)
                ),
                span,
            );
        }
        if let Some(again) = said.get(1) {
            return wrong(
                format!("`{name}` already stands for something"),
                again.law.span,
            );
        }
        // A stream is made where it is read, and may have no end.
        if said.len() == 1 && !self.in_law.get() && self.unfolds(right, st) {
            let mut inner = st.clone();
            let is = match is_declared {
                true => named(name),
                false => from,
            };
            inner.names.insert(name.to_string(), (is, value));
            return self.decide(rest, &inner, goal);
        }
        let mut own = name.to_string();
        let (value, is) = match is_declared {
            true => {
                // `Map = Inserted(…)` is of what the value is of.
                let is = match from.head() == Some(name) {
                    true => from.clone(),
                    false => named(name),
                };
                self.has_unit(&from, &is, span)?;
                (self.coerce(value, &from, &is, span), is)
            }
            false => {
                let (value, from) = match self.env.may(&from) {
                    Some(answers) => (self.climbing(value, &answers, span), answers[0].clone()),
                    None => (value, from),
                };
                own = self.set_aside(name, &from);
                (self.relabel(value, &own, span), from)
            }
        };
        let mut inner = st.clone();
        let core = var(&core::name(&own), Span::default());
        let pattern = match is_declared {
            true => self.core_ty(&is, span),
            false => plain(&core::name(&own), vec![], span),
        };
        inner.names.insert(name.to_string(), (is, core));
        let body = self.decide(rest, &inner, goal)?;
        let arms = vec![arm(pattern, &self.answers(goal, span), body, span)];
        Ok(vec![dispatch(value, arms, span)])
    }

    /// Whether `node` is a stream that a passage unfolds.
    fn unfolds(&self, node: &Node, st: &State) -> bool {
        match &node.kind {
            Kind::Of(name, _) if name == "Unfolded" => true,
            Kind::Of(name, of) if matches!(&name[..], "Mapped" | "Skipped" | "Taken") => {
                of.iter().any(|n| self.unfolds(n, st))
            }
            Kind::Name(name) => { st.names.get(name) }.is_some_and(|(of, value)| {
                let is_stream = self.env.root(of).head() == Some("Stream");
                is_stream && matches!(value, Expr::MethodCall { .. })
            }),
            _ => false,
        }
    }

    /// The core type of the answers.
    fn answers(&self, goal: &[Ty], span: Span) -> TypeExpr {
        match goal {
            [one] => self.core_ty(one, span),
            several => self.core_ty(&Ty::Or(several.to_vec()), span),
        }
    }

    /// The one answer left, after what acts.
    fn leaf(
        &self,
        answer: Option<Cased>,
        laws: Vec<Cased>,
        st: &State,
        goal: &[Ty],
    ) -> Result<Vec<Expr>> {
        let acts = laws.iter().filter(|l| l.role == Role::Acts).cloned();
        let (leaves, acts): (Vec<_>, Vec<_>) = acts.partition(|act| self.leaves(&act.law.left));
        let acts = [acts, leaves].concat();
        let speaks = answer.iter().chain(&acts).flat_map(|l| {
            let left = (l.role == Role::Acts).then_some(&l.law.left);
            left.into_iter().chain(&l.law.right)
        });
        for node in speaks {
            if let Some(name) = self.unnamed(node, &laws, st) {
                return self.name_it(&[&name], laws, st, goal);
            }
        }
        let mut out = Vec::new();
        for (at, act) in acts.iter().enumerate() {
            let before = acts[..at].iter().map(|act| &act.law.left);
            if let (true, Kind::New(place)) = (
                before.clone().any(|l| *l == act.law.left),
                &act.law.left.kind,
            ) {
                let place = printer::line(place);
                return wrong(
                    format!("two lines change `{place}`, and nothing says which is first: write `new {place} = old {place} then … then …`"),
                    act.law.span,
                );
            }
            self.act(&act.law, st, &mut out)?;
        }
        let Some(Cased { law, role }) = answer else {
            if self.env.root(&goal[0]) == Ty::Nothing {
                if goal.len() > 1 || out.is_empty() {
                    let nothing = var("Unit", Span::default());
                    out.push(self.wrapped(nothing, goal, 0, Span::default()));
                }
                return Ok(out);
            }
            if let Some(climbed) = self.climbed(&laws, st, goal)? {
                out.extend(climbed);
                return Ok(out);
            }
            let span = laws.first().map_or(Span::default(), |l| l.law.span);
            return wrong(format!("no answer{}", st.way()), span);
        };
        let span = law.span;
        let rank = match role {
            Role::Answers(rank) => rank,
            _ => 0,
        };
        let (value, from) = match &law.right {
            None if goal[rank] == Ty::Nothing => (var("Unit", span), Ty::Nothing),
            None => {
                let name = law.left.head().unwrap_or_default();
                match st.names.get(name) {
                    // The refusal of what was asked goes on.
                    Some((ty, value)) => (value.clone(), ty.clone()),
                    None => (make(&core::name(name), vec![], span), named(name)),
                }
            }
            Some(right) => match self.made(right, &goal[rank], st)? {
                Some(value) => (value, goal[rank].clone()),
                None => self.valued(right, &goal[rank], st)?,
            },
        };
        self.same_items(&from, &goal[rank], span)?;
        self.has_unit(&from, &goal[rank], span)?;
        if let (0, Some(name)) = (rank, goal[0].head()) {
            // A value that is one already has been asked.
            if !self.is_a(&from, &goal[0]) {
                self.ask(&value, None, name, span);
            }
        }
        let other = goal[1..].contains(&from);
        let other = other && self.env.fit(&from, &goal[0], &mut HashMap::new()).is_none();
        if rank == 0 && other && !self.in_law.get() {
            let name = spelled(&from);
            return wrong(
                format!("this answer is another: say it as `{name} when …`"),
                span,
            );
        }
        // The same answers, just as they come.
        if rank == 0 && goal.len() > 1 {
            // The solver reads what a law answers as it is written.
            if self.in_law.get() && self.env.may(&from).is_none() && from != Ty::Nothing {
                let side = goal.iter().position(|w| *w == from);
                // Any type at all is what no other answer is.
                let known = |w: &&Ty| !w.head().is_some_and(is_any);
                let is_one = |w: &Ty| known(&w) && self.is_a(&from, w);
                let side = side.or_else(|| goal.iter().position(is_one));
                let fits = self.env.fit(&from, &goal[0], &mut HashMap::new()).is_some();
                let side = side.or(fits.then_some(0));
                let side = side.or_else(|| goal.iter().position(|w| self.is_a(&from, w)));
                let side = side.unwrap_or(0);
                let value = self.named_as(value, &from, &goal[side], span);
                out.push(self.wrapped(value, goal, side, span));
                return Ok(out);
            }
            let answers = self.env.may(&from).filter(|a| self.is_as_is(a, goal));
            if answers.is_some_and(|a| !a.iter().zip(goal).any(|(a, b)| self.is_case(a, b))) {
                out.push(value);
                return Ok(out);
            }
            let value = self.coerce(value, &from, &goal[0], span);
            out.push(self.wrapped(value, goal, 0, span));
            return Ok(out);
        }
        let value = match (self.climbing_to(&from, &goal[rank]), rank) {
            (Some(_), _) if self.env.may(&goal[rank]).is_some() => value,
            (Some(answers), _) => {
                let climbed = self.climbing(value, &answers, span);
                match rank {
                    0 => climbed,
                    _ => self.coerce(climbed, &answers[0], &goal[rank], span),
                }
            }
            (None, 0) => self.named_as(value, &from, &goal[0], span),
            (None, _) => self.coerce(value, &from, &goal[rank], span),
        };
        out.push(match rank {
            0 => answering(value, &self.answers(goal, span)),
            _ => self.wrapped(value, goal, rank, span),
        });
        Ok(out)
    }

    /// An answer called as the header does, where it has another name.
    fn named_as(&self, value: Expr, from: &Ty, goal: &Ty, span: Span) -> Expr {
        let mut names = self.env.chain(goal).into_iter();
        let is_told = *from == Ty::Nothing && self.env.may(goal).is_some();
        let is_goal = !is_told && (from.head().is_none() || names.any(|t| t.head() == from.head()));
        match is_goal || self.in_property.get() {
            true => value,
            false => self.coerce(value, from, goal, span),
        }
    }

    /// Whether `node` ends the program: every other line comes before it.
    fn leaves(&self, node: &Node) -> bool {
        let known = node.head().map(|name| self.env.known(name));
        known.is_some_and(|known| {
            let mut world = known.passages.iter().map(|p| &p.world[..]);
            world.any(|w| matches!(w, [one] if one.head() == Some("Exit")))
        })
    }

    /// What an acting law does.
    fn act(&self, law: &Law, st: &State, out: &mut Vec<Expr>) -> Result<()> {
        let span = law.span;
        let (Kind::New(place), Some(right)) = (&law.left.kind, &law.right) else {
            out.push(self.main(&law.left, st)?.0);
            return Ok(());
        };
        let place = place.head().unwrap_or_default();
        let printed = match place {
            "Output" => "print",
            "Errors" => "eprint",
            _ => return wrong(format!("`{place}` is not a place"), span),
        };
        if !st.world.iter().any(|w| w == place) {
            return wrong(
                format!("`{place}` changes here: the header names it after `!`"),
                span,
            );
        }
        let items = match &right.kind {
            Kind::Then(items) if items[0].kind == Kind::Old(Box::new(Node::name(place, span))) => {
                &items[1..]
            }
            _ => {
                return wrong(
                    format!("what is on `{place}` stays: `new {place} = old {place} then …`"),
                    right.span,
                )
            }
        };
        for item in items {
            let mut said = item.clone();
            // A price is printed as its text.
            if self
                .env
                .measure(&self.env.infer(item, &st.scope()))
                .is_some()
            {
                said.kind = Kind::Of("Text".to_string(), vec![item.clone()]);
            }
            let (value, from) = self.main(&said, st)?;
            let done = self.env.item(&from).unwrap_or(from);
            match self.env.root(&done) {
                Ty::Nothing => out.push(value),
                _ => {
                    let place = var(&core::name(place), span);
                    out.push(pipe(value, printed, vec![place], span));
                }
            }
        }
        Ok(())
    }

    /// Whether `cond` holds under `st`.
    fn told(&self, cond: &Node, st: &State) -> Result<Told> {
        match &cond.kind {
            Kind::And(all) => self.all(all, false, st),
            Kind::Or(any) => Ok(not(self.all(any, true, st)?)),
            Kind::Compare(sides, signs) => {
                let mut ask = None;
                for (pair, sign) in sides.windows(2).zip(signs) {
                    match self.compared(&pair[0], *sign, &pair[1], st)? {
                        Told::No => return Ok(Told::No),
                        Told::Yes => {}
                        ask_it => {
                            ask.get_or_insert(ask_it);
                        }
                    }
                }
                Ok(ask.unwrap_or(Told::Yes))
            }
            _ => Ok(match self.inside(cond, st) {
                Some(it) => it,
                None => self.known_fact(cond, st),
            }),
        }
    }

    /// What `node` is made of is there: `None`, or what to ask for that.
    fn inside(&self, node: &Node, st: &State) -> Option<Told> {
        let (name, args) = match &node.kind {
            Kind::Of(name, args) => (&name[..], args.iter().collect()),
            Kind::Math(_, a, b) => ("", vec![&**a, &**b]),
            _ => return None,
        };
        if let Some(it) = args.iter().find_map(|arg| self.inside(arg, st)) {
            return Some(it);
        }
        let mut scope = st.scope();
        scope.told.retain(|(of, _)| !args.contains(&of));
        let tys: Vec<Ty> = args.iter().map(|a| self.env.infer(a, &scope)).collect();
        let taken = self.env.taken(name, &tys);
        for (i, (arg, of)) in args.iter().zip(&tys).enumerate() {
            let Some(answers) = self.env.may(of) else {
                continue;
            };
            let is_taken = |t: &Taken| !t.fills.contains(&(i, Fit::Climbs));
            if taken.as_ref().is_some_and(is_taken) {
                continue;
            }
            match st.told.iter().find(|(node, ..)| node == *arg) {
                Some((.., is)) if self.is_gone(arg, is, st) => return Some(Told::No),
                None if !self.climbs(&answers, st) => {
                    return Some(Told::Ask(Box::new(Question::Case(
                        (*arg).clone(),
                        of.clone(),
                    ))))
                }
                _ => {}
            }
        }
        None
    }

    /// Whether all of `conds` hold, or with `contrary` none.
    fn all(&self, conds: &[Node], contrary: bool, st: &State) -> Result<Told> {
        let mut ask = None;
        for cond in conds {
            let is = self.told(cond, st)?;
            match if contrary { not(is) } else { is } {
                Told::No => return Ok(Told::No),
                Told::Yes => {}
                it => {
                    ask.get_or_insert(it);
                }
            }
        }
        Ok(ask.unwrap_or(Told::Yes))
    }

    fn known_fact(&self, node: &Node, st: &State) -> Told {
        match st.facts.iter().find(|(of, _)| of == node) {
            Some((_, is)) => told(*is),
            None => Told::Ask(Box::new(Question::Fact(node.clone()))),
        }
    }

    fn compared(&self, a: &Node, sign: Sign, b: &Node, st: &State) -> Result<Told> {
        let equality = matches!(sign, Sign::Equal | Sign::NotEqual);
        let flip = |it: Told| if sign == Sign::NotEqual { not(it) } else { it };
        let is_literal = |n: &Node| {
            self.env.counted(n).is_some() || matches!(&n.kind, Kind::Text(p) if is_raw(p))
        };
        if is_literal(a) && !is_literal(b) {
            let sign = [
                Sign::Equal,
                Sign::NotEqual,
                Sign::Less,
                Sign::LessOrEqual,
                Sign::Greater,
                Sign::GreaterOrEqual,
            ]
            .into_iter()
            .find(|s| mask(*s) == swapped(mask(sign)));
            return self.compared(b, sign.expect("every sign turns"), a, st);
        }
        if let Kind::Without(..) = &a.kind {
            let message = format!("`{}` is not a value here", printer::line(a));
            return wrong(message, a.span);
        }
        if let Some(it) = [a, b].iter().find_map(|side| self.inside(side, st)) {
            return Ok(flip(it));
        }
        let scope = st.scope();
        let of = self.env.infer(a, &scope);
        if equality {
            let climbing = self.env.may(&of).filter(|answers| self.climbs(answers, st));
            let main = climbing.as_ref().map_or(&of, |answers| &answers[0]);
            let of_bool = !self.is_gone(a, &of, st) && self.env.root(main).head() == Some("Bool");
            match b.head() {
                Some("True") if of_bool => return Ok(flip(self.told(a, st)?)),
                Some("False") if of_bool => return Ok(flip(not(self.told(a, st)?))),
                _ => {}
            }
            match &b.kind {
                Kind::Or(options) => {
                    let each = options.iter().map(|o| self.compared(a, Sign::Equal, o, st));
                    let mut ask = None;
                    for option in each {
                        match option? {
                            Told::Yes => return Ok(flip(Told::Yes)),
                            Told::No => {}
                            it => {
                                ask.get_or_insert(it);
                            }
                        }
                    }
                    let is_refused = self.is_gone(a, &of, st) && of != Ty::Nothing;
                    let is_hidden = is_refused && !st.open;
                    return Ok(match ask {
                        None if is_hidden && !options.iter().any(|o| is_type(o, st)) => Told::No,
                        ask => flip(ask.unwrap_or(Told::No)),
                    });
                }
                Kind::Without(whole, except) => {
                    // `Text without "a"` is of the type asked about, or not.
                    let is = match self.case(a, &of, whole, st) {
                        Some(is) => is,
                        None => told(!self.is_gone(a, &of, st)),
                    };
                    let is = match is {
                        Told::Yes => not(self.compared(a, Sign::Equal, except, st)?),
                        is => is,
                    };
                    return Ok(flip(is));
                }
                _ if is_type(b, st) => {
                    if let Some(it) = self.case(a, &of, b, st) {
                        return Ok(flip(it));
                    }
                    let is_case = |name| matches!(self.env.said(name, &scope), Said::Constant);
                    let known = of != Ty::Nothing && of.head().is_some_and(|of| !is_any(of));
                    if known && !st.any && b.head().is_some_and(is_case) {
                        let (of, case) = (spelled(&of), printer::line(b));
                        return wrong(format!("a `{of}` is never `{case}`"), b.span);
                    }
                }
                _ => {}
            }
        }
        // What is missing is no other value. What is refused is none either,
        // and no comparison hides it: a law says so.
        if self.is_gone(a, &of, st) {
            let is_other = of == Ty::Nothing || st.open;
            return Ok(told(is_other && sign == Sign::NotEqual));
        }
        let of = match self.env.may(&of) {
            Some(answers) if self.climbs(&answers, st) => answers[0].clone(),
            Some(_) => return Ok(Told::Ask(Box::new(Question::Case(a.clone(), of)))),
            None => of,
        };
        let root = self.env.root(&of);
        self.alike(a, "a comparison", b, &scope, a.span)?;
        if root.head() == Some("Float") {
            let whole = Node::new(
                Kind::Compare(vec![a.clone(), b.clone()], vec![sign]),
                a.span,
            );
            return Ok(match sign {
                Sign::NotEqual => {
                    let equal = Kind::Compare(vec![a.clone(), b.clone()], vec![Sign::Equal]);
                    not(self.known_fact(&Node::new(equal, a.span), st))
                }
                _ => self.known_fact(&whole, st),
            });
        }
        if let (Some(n), Some("Int")) = (self.env.counted(b), root.head()) {
            let known = st.known(a);
            let within = cut(&known, mask(sign), n);
            return Ok(match within.is_empty() {
                true => Told::No,
                _ if within == known => Told::Yes,
                _ => Told::Ask(Box::new(Question::Number(a.clone(), mask(sign), b.clone()))),
            });
        }
        if let (Kind::Text(pieces), true) = (&b.kind, equality) {
            if is_raw(pieces) {
                let text = raw(pieces);
                let mut known = st.texts.iter().filter(|(of, _)| of == a);
                let it = known.find_map(|(_, is)| match is {
                    Is::One(is) => Some(told(*is == text)),
                    Is::NoneOf(not) => not.contains(&text).then_some(Told::No),
                });
                let ask = || Told::Ask(Box::new(Question::Text(a.clone())));
                return Ok(flip(it.unwrap_or_else(ask)));
            }
        }
        if a == b {
            return Ok(told(mask(sign) & EQUAL != 0));
        }
        let (mut known, mut asked) = (7, mask(sign));
        for (x, y, is) in &st.pairs {
            if (x, y) == (a, b) {
                known &= is;
            } else if (x, y) == (b, a) {
                known &= swapped(*is);
            }
        }
        asked &= known;
        Ok(match asked {
            0 => Told::No,
            _ if asked == known => Told::Yes,
            _ => Told::Ask(Box::new(Question::Pair(a.clone(), b.clone(), mask(sign)))),
        })
    }

    /// What was refused, or is missing, where no law speaks of it: it goes
    /// on if the header has a place for it.
    fn climbed(&self, laws: &[Cased], st: &State, goal: &[Ty]) -> Result<Option<Vec<Expr>>> {
        let last = |of: &Node| st.told.iter().rposition(|(node, ..)| node == of);
        let gone = { st.told.iter().enumerate().rev() }
            .find(|(at, (node, _, is))| last(node) == Some(*at) && self.is_gone(node, is, st));
        let Some((_, (node, value, is))) = gone else {
            return Ok(None);
        };
        if self.in_law.get() {
            return Ok(None);
        }
        if let Some(side) = { goal.iter().skip(1) }.position(|answer| self.is_a(is, answer)) {
            let (side, span) = (side + 1, node.span);
            let value = self.coerce(value.clone(), is, &goal[side], span);
            return Ok(Some(vec![self.wrapped(value, goal, side, span)]));
        }
        match self.env.root(is) {
            Ty::Choice(_) => {
                let question = Question::Case(node.clone(), is.clone());
                let said = laws.iter().filter(|l| l.role != Role::Acts).cloned();
                self.split(question, said.collect(), st, goal).map(Some)
            }
            _ => Ok(None),
        }
    }

    /// Whether `node` is known to be missing or refused, `is` being its type.
    fn is_gone(&self, node: &Node, is: &Ty, st: &State) -> bool {
        if !st.told.iter().any(|(of, ..)| of == node) {
            return false;
        }
        let mut scope = st.scope();
        scope.told.retain(|(of, _)| of != node);
        let Some(answers) = self.env.may(&self.env.infer(node, &scope)) else {
            return false;
        };
        let refusals = sides(&answers).2;
        *is == Ty::Nothing || !refusals.is_empty() && *is == self.refused(&refusals)
    }

    /// Whether the header has a place for each refusal of `answers`.
    fn climbs(&self, answers: &[Ty], st: &State) -> bool {
        if self.refused.borrow().is_some() {
            return true;
        }
        let (_, missing, refusals) = sides(answers);
        let takes = match &st.answers[..] {
            [] => return true,
            [one] => self.env.may(one).unwrap_or(vec![one.clone()]),
            several => several.to_vec(),
        };
        let (_, takes_missing, takes_refusals) = sides(&takes);
        (!missing || takes_missing) && (refusals.is_empty() || !takes_refusals.is_empty())
    }

    /// `a = Case`: whether it is that one; `None` where `case` is a value.
    fn case(&self, a: &Node, of: &Ty, case: &Node, st: &State) -> Option<Told> {
        let wanted = ty(case);
        // One of the first cases it had: the one it turned out to be, or not.
        if let Some((.., is)) = st.told.iter().find(|(node, ..)| node == a) {
            let mut scope = st.scope();
            scope.told.retain(|(node, _)| node != a);
            let first = match self.env.root(&self.env.infer(a, &scope)) {
                Ty::Or(cases) | Ty::Choice(cases) => cases,
                _ => vec![],
            };
            if first.iter().any(|c| same_case(c, &wanted)) {
                let several = match is {
                    Ty::Or(cases) => cases.iter().any(|c| same_case(c, &wanted)),
                    is => !first.contains(is) && self.cases_below(is).contains(&wanted),
                };
                if !several {
                    return Some(told(same_case(is, &wanted)));
                }
            } else if !same_case(is, &wanted)
                && self.env.chain(is).iter().any(|t| same_case(t, &wanted))
            {
                return Some(Told::Yes);
            }
        }
        let below = self.cases_below(of);
        if self.meant(&below, &wanted).is_none() {
            // Its case is known: the others are out.
            if st.told.iter().any(|(node, ..)| node == a) {
                let mut scope = st.scope();
                scope.told.retain(|(node, _)| node != a);
                let whole = self.cases_below(&self.env.infer(a, &scope));
                if let Some(meant) = self.meant(&whole, &wanted) {
                    let is_case = whole.iter().any(|c| same_case(c, of));
                    let known = self.env.chain(of);
                    return Some(told(match is_case {
                        true => same_case(of, &meant),
                        false => known.iter().any(|t| same_case(t, &meant)),
                    }));
                }
            }
            let bound = st.any || st.names.contains_key(case.head()?);
            let is_type = !bound && self.env.chain(of).iter().any(|t| same_case(t, &wanted));
            return is_type.then_some(Told::Yes);
        }
        Some(Told::Ask(Box::new(Question::Case(a.clone(), of.clone()))))
    }

    /// The case that `wanted` is, or is a name of the program's own for:
    /// `ByteAt(Text & 1) = FirstByte`; or the only case that is one:
    /// `Value(Ages & Key) = Int`.
    fn meant(&self, cases: &[Ty], wanted: &Ty) -> Option<Ty> {
        let chain = self.env.chain(wanted);
        let mut named = chain
            .iter()
            .filter_map(|t| cases.iter().find(|c| same_case(c, t)));
        let is_one = |c: &&Ty| self.env.chain(c).iter().any(|t| same_case(t, wanted));
        named.next().cloned().or_else(|| {
            let mut ones = cases.iter().filter(is_one);
            ones.next().filter(|_| ones.next().is_none()).cloned()
        })
    }

    /// The names of their own that `laws` have for the case `is` of `node`.
    fn renamed(&self, node: &Node, is: &Ty, laws: &[Cased], st: &State) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut cases = self.cases_below(&self.env.infer(node, &st.scope()));
        cases.push(is.clone());
        for when in laws.iter().filter_map(|l| l.law.when.as_ref()) {
            when.each(&mut |n| {
                let Kind::Compare(sides, _) = &n.kind else {
                    return;
                };
                let (true, Kind::Name(name)) = (sides[0] == *node, &sides[1].kind) else {
                    return;
                };
                let own = named(name);
                let (up, down) = (self.env.chain(&own), self.env.chain(is));
                let related = up.iter().any(|t| same_case(t, is));
                let is_other = cases.iter().any(|c| same_case(c, &own))
                    || matches!(&name[..], "False" | "True");
                if (related || down.contains(&own)) && !is_other {
                    out.push(name.clone());
                }
            });
        }
        out.sort();
        out.dedup();
        out
    }

    /// The cases a value of the type may still turn out to be.
    fn cases_below(&self, of: &Ty) -> Vec<Ty> {
        let mut out: Vec<Ty> = Vec::new();
        let mut next = vec![of.clone()];
        while let Some(ty) = next.pop() {
            if let Ty::Or(cases) | Ty::Choice(cases) = self.env.root(&ty) {
                for case in cases {
                    if !out.contains(&case) {
                        out.push(case.clone());
                        next.push(case);
                    }
                }
            }
        }
        out
    }

    /// Ask `question`, and go on with `laws` for each reply.
    fn split(
        &self,
        question: Question,
        laws: Vec<Cased>,
        st: &State,
        goal: &[Ty],
    ) -> Result<Vec<Expr>> {
        let question = self.numbers(question, &laws, st);
        let return_ty = self.answers(goal, Span::default());
        let mut st = st.clone();
        // What the arms bind takes the name of what is still spoken of.
        let mut aside: Vec<(String, Expr)> = Vec::new();
        for (pattern, _) in self.ways(&question, &laws, &st)? {
            let Some(name) = pattern.binds() else {
                continue;
            };
            let is_name = |e: &Expr| matches!(e, Expr::Ident(i) if i.name == name);
            let mine: Vec<String> = { st.names.iter() }
                .filter(|(_, (_, value))| is_name(value))
                .map(|(n, _)| n.clone())
                .collect();
            let asked = question.about();
            for said in mine {
                let needed = matches!(&asked.kind, Kind::Name(n) if *n == said);
                let speaks = |law: &Cased| {
                    let law = &law.law;
                    let when = law.when.as_ref().is_some_and(|w| self.reads(w, &said, &st));
                    let right = law
                        .right
                        .as_ref()
                        .is_some_and(|r| self.reads(r, &said, &st));
                    // What is known of `X(…)` is read by that name too.
                    let read = |of: &Node| laws_say(law, of);
                    let mut known = st.told.iter().filter(|(_, value, _)| is_name(value));
                    when || right
                        || self.reads(&law.left, &said, &st)
                        || known.any(|(of, ..)| of.head() != Some(&said) && read(of))
                };
                if needed || !laws.iter().any(speaks) {
                    continue;
                }
                // `Line = Text when First(Text) = Text`: which of the two?
                let is_both = |law: &&Cased| {
                    let tells = |n: &Node| {
                        matches!(&n.kind, Kind::Compare(sides, _) if sides[0] == *asked
                            && sides[1].kind == Kind::Name(said.clone()))
                    };
                    let when = law.law.when.as_ref().is_some_and(|w| match &w.kind {
                        Kind::And(all) => all.iter().any(tells),
                        _ => tells(w),
                    });
                    when && law
                        .law
                        .right
                        .as_ref()
                        .is_some_and(|r| says_past(r, &said, asked))
                };
                if let (Some(law), false) = (laws.iter().find(is_both), self.in_law.get()) {
                    let of = printer::line(asked);
                    return wrong(
                        format!(
                            "`{said}` is both what is given and what `{of}` is: \
                             one of the two needs a name of its own"
                        ),
                        law.law.right.as_ref().map_or(law.law.span, |r| r.span),
                    );
                }
                let (ty, value) = st.names[&said].clone();
                let set = self.put_aside(&said, &name, (&ty, value), &mut st, &mut aside);
                st.names.insert(said, (ty, set));
            }
            // What was asked before may be read by that name and by no other.
            let is_held = st.names.values().any(|(_, value)| is_name(value));
            let speaks = |of: &Node| laws.iter().any(|law| laws_say(&law.law, of));
            let mut known = st.told.iter();
            let known = known.find(|(of, value, _)| is_name(value) && speaks(of));
            if let (false, Some((_, value, ty))) = (is_held, known.cloned()) {
                let said = format!("{}{name}", st.told.len());
                self.put_aside(&said, &name, (&ty, value), &mut st, &mut aside);
            }
        }
        let span = question.about().span;
        let scrutinee = self.asked(&question, &st)?;
        let mut arms = Vec::new();
        for (pattern, mut inner) in self.ways(&question, &laws, &st)? {
            let known = match pattern {
                Pattern::Case(_) => inner.told.last().cloned(),
                _ => None,
            };
            let mut renamed = Vec::new();
            if let Some((node, value, is)) = known {
                for name in self.renamed(&node, &is, &laws, &st) {
                    if !st.names.contains_key(&name) {
                        inner.bind(&name, named(&name));
                        renamed.push((plain(&core::name(&name), vec![], span), value.clone()));
                    }
                }
                // The name of the case is free for another.
                if let (false, Some(name)) = (renamed.is_empty(), is.head()) {
                    if !st.names.contains_key(name) {
                        inner.names.remove(name);
                    }
                }
            }
            let mut body = self.decide(laws.clone(), &inner, goal)?;
            for (name, value) in renamed {
                let one = pipe(value, name.simple_name().unwrap_or_default(), vec![], span);
                body = vec![dispatch(one, vec![arm(name, &return_ty, body, span)], span)];
            }
            arms.push(pattern.arm(&return_ty, body, span));
        }
        let mut out = dispatch(scrutinee, merged(arms), span);
        for (name, value) in aside.into_iter().rev() {
            let letters = { self.minted.borrow()[&name].generic_params.iter() }
                .map(|letter| plain(&letter.name.name, vec![], span))
                .collect();
            let pattern = plain(&name, letters, span);
            let named = pipe(value, &name, vec![], span);
            let arms = vec![arm(pattern, &return_ty, vec![out], span)];
            out = dispatch(named, arms, span);
        }
        Ok(vec![out])
    }

    /// Reads a value that the core names `name` by a type of its own.
    fn put_aside(
        &self,
        said: &str,
        name: &str,
        (ty, value): (&Ty, Expr),
        st: &mut State,
        aside: &mut Vec<(String, Expr)>,
    ) -> Expr {
        let other = self.set_aside(&format!("Outer{said}"), ty);
        aside.push((other.clone(), value));
        let mut set = var(&other, Span::default());
        // The parts are read through the type that has them.
        if let (Ty::And(_), Some(own)) = (self.env.root(ty), ty.head()) {
            set = part(set, &core::name(own), Span::default());
        }
        for (_, value, _) in &mut st.told {
            if matches!(value, Expr::Ident(i) if i.name == name) {
                *value = set.clone();
            }
        }
        set
    }

    /// The type a value of `ty` goes by under `name`, two values of one name
    /// having two types.
    fn set_aside(&self, name: &str, ty: &Ty) -> String {
        let mut other = name.to_string();
        let core = self.core_ty(ty, Span::default());
        let text = ast::type_expr_canonical(&core);
        let mut count = 1;
        loop {
            let minted = self.minted.borrow();
            match minted.get(&other) {
                Some(def) if ast::type_expr_canonical(&def.body) != text => {
                    count += 1;
                    other = format!("{name}{count}");
                }
                _ => break,
            }
        }
        self.mint(&other, letters_of(ty), ty, Span::default());
        other
    }

    /// Whether `node` reads the value `name`, not where it names a case.
    fn reads(&self, node: &Node, name: &str, st: &State) -> bool {
        match &node.kind {
            Kind::Compare(sides, _)
                if matches!(&sides[1].kind, Kind::Name(n) if n == name) && sides.len() == 2 =>
            {
                self.reads(&sides[0], name, st)
            }
            Kind::And(all) | Kind::Or(all) => all.iter().any(|n| self.reads(n, name, st)),
            _ => {
                let mut found = false;
                each_name(node, &mut |said| {
                    found |= said == name || {
                        !st.names.contains_key(said)
                            && match self.env.said(said, &st.scope()) {
                                Said::Part(owner, _) => owner == name,
                                Said::Answer(from, _) => from.iter().any(|f| f == name),
                                _ => false,
                            }
                    }
                });
                found
            }
        }
    }

    /// `a op b`. What may be missing is compared as it is with another
    /// that may be, and climbs beside a value.
    fn compare(&self, a: &Node, op: &str, b: &Node, st: &State) -> Result<Expr> {
        let of = [a, b].map(|n| self.env.infer(n, &st.scope()));
        self.alike(a, "a comparison", b, &st.scope(), a.span)?;
        // A passage may compare them as they are.
        let taken = self.env.taken("Same", &of);
        let may = of.each_ref().map(|of| self.env.may(of).is_some());
        let whole = taken.as_ref().filter(|t| is_whole(t));
        let is_lifted = may[0] != may[1] && whole.is_none_or(|t| self.lifts(t, may[0]));
        if is_lifted && !self.in_law.get() {
            let side = usize::from(may[1]);
            let refusals = sides(&self.env.may(&of[side]).unwrap_or_default()).2;
            if !refusals.is_empty() {
                let refusals = refusals.iter().map(|ty| format!("`{}`", spelled(ty)));
                let refusals = refusals.collect::<Vec<_>>().join(" or ");
                let value = printer::line([a, b][side]);
                return wrong(
                    format!("`{value}` may be {refusals}, and a comparison would hide it: ask in a `when`"),
                    a.span,
                );
            }
        }
        let is_case = |case: &Ty, of: &Ty| {
            let fit = self.env.fit(case, of, &mut HashMap::new());
            matches!(fit, Some((_, Fit::Whole))) && self.is_case(case, of)
        };
        let (a_is, b_is) = match whole {
            // A case is compared with a choice as that choice.
            _ if is_case(&of[0], &of[1]) => (self.given(a, &of[1], st)?, self.value(b, st)?.0),
            _ if is_case(&of[1], &of[0]) => (self.value(a, st)?.0, self.given(b, &of[0], st)?),
            // One that may be missing is compared with what it may be.
            Some(_) if is_lifted => {
                let want = if may[0] { &of[0] } else { &of[1] };
                (self.given(a, want, st)?, self.given(b, want, st)?)
            }
            Some(_) => (self.value(a, st)?.0, self.value(b, st)?.0),
            None if may == [true, true] => (self.value(a, st)?.0, self.value(b, st)?.0),
            None => (self.main(a, st)?.0, self.main(b, st)?.0),
        };
        // The first says what every letter is.
        let letters = |t: &Taken, side: usize| {
            let at = t.fills.iter().position(|(i, _)| *i == side);
            let input = at.map(|at| &inputs(&t.passage.passages[t.index])[at]);
            input.map_or(0, |input| letters_of(&ty(input)).len())
        };
        let tells = taken.is_some_and(|t| letters(&t, 1) > letters(&t, 0));
        let turns = matches!(op, "eq" | "Ne") && may[1] && tells && !self.in_law.get();
        Ok(match turns {
            true => pipe(b_is, op, vec![a_is], a.span),
            false => pipe(a_is, op, vec![b_is], a.span),
        })
    }

    /// Whether the value that is there goes where one may be missing.
    fn lifts(&self, taken: &Taken, is_last: bool) -> bool {
        let fills = taken
            .fills
            .iter()
            .position(|(i, _)| *i == usize::from(is_last));
        fills.is_some_and(|input| self.env.may(&taken.inputs[input]).is_some())
    }

    /// The core expression a question looks at.
    fn asked(&self, question: &Question, st: &State) -> Result<Expr> {
        match question {
            Question::Case(of, _) => Ok(self.value(of, st)?.0),
            Question::Numbers(of, _) | Question::Text(of) => Ok(self.main(of, st)?.0),
            Question::Fact(of) => match &of.kind {
                Kind::Compare(sides, signs) => {
                    let (op, _) = operation(mask(signs[0]));
                    self.compare(&sides[0], op, &sides[1], st)
                }
                _ => Ok(self.main(of, st)?.0),
            },
            Question::Number(of, mask, n) => {
                let span = of.span;
                let (op, _) = operation(*mask);
                let n = number(self.env.counted(n).unwrap_or_default(), span);
                Ok(pipe(self.main(of, st)?.0, op, vec![n], span))
            }
            Question::Pair(a, b, mask) => {
                let (op, _) = operation(*mask);
                self.compare(a, op, b, st)
            }
        }
    }

    /// Every reply to `question`, and what is known after it.
    fn ways(
        &self,
        question: &Question,
        laws: &[Cased],
        st: &State,
    ) -> Result<Vec<(Pattern, State)>> {
        let st0 = st;
        let two = |yes: State, no: State, contrary: bool| {
            let (t, f) = if contrary { (no, yes) } else { (yes, no) };
            Ok(vec![(Pattern::Bool(false), f), (Pattern::Bool(true), t)])
        };
        match question {
            Question::Case(node, of) => Ok(self.replies(node, of, laws, st)),
            Question::Fact(node) => {
                let said = printer::line(node);
                let mut yes = st.with(format!("{said} = True"));
                let mut no = st.with(format!("{said} = False"));
                yes.facts.push((node.clone(), true));
                no.facts.push((node.clone(), false));
                two(yes, no, false)
            }
            Question::Number(node, mask, n) => {
                let known = st.known(node);
                let value = self.env.counted(n).unwrap_or_default();
                let reply = |mask: u8| st.within(node, cut(&known, mask, value), self.env.scale(n));
                two(reply(*mask), reply(7 & !mask), operation(*mask).1)
            }
            Question::Numbers(node, numbers) => {
                let mut left = st.known(node);
                let mut out = Vec::new();
                for n in numbers {
                    let st = st.within(node, vec![(*n, *n)], None);
                    out.push((Pattern::Literal(ast::ArmLiteral::Int(*n)), st));
                    left = cut(&left, LESS | GREATER, *n);
                }
                let st = st.within(node, left, None);
                let of = self.called_as(node, "Int", st0);
                out.push((Pattern::Other(core::name(&of)), st.given_by(node, &of)));
                Ok(out)
            }
            Question::Pair(a, b, mask) => {
                let reply = |mask: u8| {
                    let (x, y) = (printer::line(a), printer::line(b));
                    let mut st = st.with(format!("{x} {} {y}", sign(mask)));
                    st.pairs.push((a.clone(), b.clone(), mask));
                    st
                };
                two(reply(*mask), reply(7 & !mask), operation(*mask).1)
            }
            Question::Text(node) => {
                let texts = asked(laws, node, |of| match &of.kind {
                    Kind::Text(pieces) if is_raw(pieces) => Some(raw(pieces)),
                    _ => None,
                });
                let said = printer::line(node);
                let mut out = Vec::new();
                for text in &texts {
                    let mut st = st.with(format!("{said} = \"{text}\""));
                    st.texts.push((node.clone(), Is::One(text.clone())));
                    let is = ast::ArmLiteral::Str(text.clone());
                    out.push((Pattern::Literal(is), st));
                }
                let mut st = st.with(format!("{said} is another text"));
                st.texts.push((node.clone(), Is::NoneOf(texts)));
                let of = self.called_as(node, "Text", st0);
                out.push((Pattern::Other(core::name(&of)), st.given_by(node, &of)));
                Ok(out)
            }
        }
    }

    /// The name that a text or a number goes by where no arm names it.
    fn called_as(&self, node: &Node, root: &str, st: &State) -> String {
        let of = self.env.infer(node, &st.scope());
        match of.asked() {
            Ty::Named(name, args) if args.is_empty() && !is_any(name) => name.clone(),
            _ => root.to_string(),
        }
    }

    /// Which of several numbers something is, where the laws ask that.
    fn numbers(&self, question: Question, laws: &[Cased], st: &State) -> Question {
        let Question::Number(node, mask, n) = question else {
            return question;
        };
        if !matches!(n.kind, Kind::Int(_)) {
            return Question::Number(node, mask, n);
        }
        let known = st.known(&node);
        let mut numbers = asked(laws, &node, |of| match of.kind {
            Kind::Int(n) if !cut(&known, EQUAL, n).is_empty() => Some(n),
            _ => None,
        });
        numbers.sort();
        let left = numbers
            .iter()
            .fold(known, |left, n| cut(&left, LESS | GREATER, *n));
        let equality = mask == EQUAL || mask == LESS | GREATER;
        // What it takes to know the number is done once, for the arms too.
        let several = numbers.len() > 1 || !matches!(node.kind, Kind::Name(_));
        // An arm holds no number below zero.
        let several = several && numbers.iter().all(|n| *n >= 0);
        match equality && several && !left.is_empty() {
            true => Question::Numbers(node, numbers),
            false => Question::Number(node, mask, n),
        }
    }

    /// The cases of `node`, a value of type `of`.
    fn replies(&self, node: &Node, of: &Ty, laws: &[Cased], st: &State) -> Vec<(Pattern, State)> {
        let span = node.span;
        // `First(L) = "api" & At(L & 2) = Text`: the text is the second.
        let is_meant = |name: &str| {
            let is_told = |of: &Node| {
                let told = asked(laws, of, |is| {
                    (is.kind == Kind::Name(name.to_string())).then_some(())
                });
                !told.is_empty()
            };
            let Expr::Ident(held) = &st.names[name].1 else {
                return false;
            };
            let is_held = |value: &Expr| matches!(value, Expr::Ident(of) if of.name == held.name);
            let mut earlier = st.told.iter().filter(|(_, value, _)| is_held(value));
            is_told(node)
                && earlier
                    .next()
                    .is_some_and(|(of, ..)| of != node && !is_told(of))
        };
        let said = printer::line(node);
        let reply = |pattern: TypeExpr, name: Option<&str>, value: Expr, ty: Ty| {
            let mut inner = st.with(format!("{said} = {}", spelled(ty_case(&ty))));
            inner.told.push((node.clone(), value.clone(), ty.clone()));
            if let Some(name) = name {
                if !inner.names.contains_key(name)
                    || matches!(&node.kind, Kind::Name(n) if n == name)
                    || is_meant(name)
                {
                    inner.names.insert(name.to_string(), (ty.clone(), value));
                }
            }
            (Pattern::Case(pattern), inner)
        };
        let holding = |wrap: Option<&str>, ty: &Ty, case: Option<&str>| {
            let core = match case {
                Some(case) => plain(case, vec![], span),
                None => self.core_ty(ty, span),
            };
            let pattern = match wrap {
                Some(wrap) => plain(wrap, vec![core.clone()], span),
                None => core.clone(),
            };
            let name = match &core {
                TypeExpr::Named { name, .. } => name.clone(),
                _ => "Unit".to_string(),
            };
            let is_constant = matches!(ty, Ty::Named(n, _) if !is_any(n)
                && (self.env.root(&named(n)) == Ty::Nothing
                    || self.env.root(&named(n)) == *ty && !is_primitive(n)));
            let value = match (is_constant, ty.head()) {
                (true, Some(head)) => make(&core::name(head), vec![], span),
                _ => var(&name, span),
            };
            reply(pattern, ty.head(), value, ty.clone())
        };
        match self.env.root(of) {
            Ty::Or(answers) => {
                let (main, missing, refusals) = sides(&answers);
                if refusals.is_empty() {
                    let none = plain("None", vec![], span);
                    let none = reply(none, None, make("None", vec![], span), Ty::Nothing);
                    return vec![none, holding(Some("Some"), &main, None)];
                }
                let refused = self.refused(&refusals);
                let main = match missing {
                    true => Ty::Or(vec![main, Ty::Nothing]),
                    false => main,
                };
                let refused = holding(Some("Err"), &refused, None);
                vec![refused, holding(Some("Ok"), &main, None)]
            }
            Ty::Choice(cases) => {
                let (name, refusals) = several(&cases);
                let refused = |at| case_of(&name, at);
                let each = cases.iter().enumerate().map(|(at, case)| {
                    match of.head() == Some(&name) && refusals == cases {
                        true => holding(None, case, Some(&refused(at))),
                        false => holding(None, case, None),
                    }
                });
                each.collect()
            }
            _ => vec![],
        }
    }

    /// The two sides of an example, or what it says and `True`: which case
    /// it is, or what stands where a part of it is not refused.
    pub fn example(&self, left: &Node, right: &Node, st: &State) -> Result<(Expr, Expr)> {
        let is_asked = match right.head() {
            Some("Nothing" | "True" | "False") => self.inside(left, st).is_some(),
            _ => self.is_asked(left, right, st),
        };
        if is_asked {
            let sides = vec![left.clone(), right.clone()];
            let same = Node::new(Kind::Compare(sides, vec![Sign::Equal]), left.span);
            let is_true = Node::name("True", left.span);
            return Ok((self.fact(&same, st)?, self.value(&is_true, st)?.0));
        }
        let (value, from) = self.value(left, st)?;
        let is = match self.env.may(&from) {
            Some(_) => self.given(right, &from, st)?,
            None => self.main(right, st)?.0,
        };
        if let Expr::MethodCall {
            receiver, method, ..
        } = &is
        {
            let of = self.core_ty(&from, left.span);
            if let (true, TypeExpr::Named { generics, .. }) = (method.name == "Err", of) {
                return Ok((self.refusal(value, receiver, generics, left.span), {
                    let is_true = Node::name("True", left.span);
                    self.value(&is_true, st)?.0
                }));
            }
        }
        Ok((value, is))
    }

    /// Whether `value`, one of `sides`, is refused with `why`.
    fn refusal(&self, value: Expr, why: &Expr, sides: Vec<TypeExpr>, span: Span) -> Expr {
        let bool = plain("Bool", vec![], span);
        let why = pipe(
            var(sides[1].simple_name().unwrap_or_default(), span),
            "Eq",
            vec![why.clone()],
            span,
        );
        let [ok, err] = [("Ok", 0), ("Err", 1)].map(|(of, i)| {
            let side = plain(of, vec![sides[i].clone()], span);
            let is = match i {
                0 => make("False", vec![], span),
                _ => why.clone(),
            };
            arm(side, &bool, vec![is], span)
        });
        dispatch(value, vec![err, ok], span)
    }

    /// Whether `a = b` is a question on a case, or needs one first.
    fn is_asked(&self, a: &Node, b: &Node, st: &State) -> bool {
        match &b.kind {
            Kind::Or(_) | Kind::Without(..) => true,
            _ if is_type(b, st) => {
                let of = self.env.infer(a, &st.scope());
                self.case(a, &of, b, st).is_some()
            }
            _ => [a, b].iter().any(|side| self.inside(side, st).is_some()),
        }
    }

    /// A condition as a `Bool`.
    pub fn fact(&self, node: &Node, st: &State) -> Result<Expr> {
        let span = node.span;
        match &node.kind {
            Kind::And(all) | Kind::Or(all) => {
                let op = match node.kind {
                    Kind::And(_) => "And",
                    _ => "Or",
                };
                let mut facts = Vec::new();
                for one in all {
                    facts.push(match (&node.kind, &one.kind) {
                        // What the solver reads as "unless the first".
                        (Kind::Or(_), Kind::Compare(sides, signs))
                            if facts.is_empty() && self.in_law.get() && signs.len() == 1 =>
                        {
                            let contrary = vec![signs[0].contrary()];
                            let one = Node::new(Kind::Compare(sides.clone(), contrary), one.span);
                            pipe(self.fact(&one, st)?, "Not", vec![], span)
                        }
                        _ => self.fact(one, st)?,
                    });
                }
                let first = facts.remove(0);
                Ok(facts
                    .into_iter()
                    .fold(first, |a, b| pipe(a, op, vec![b], span)))
            }
            Kind::Called(..) => self.fact(&asserted(node.clone()), st),
            Kind::Compare(sides, signs) if signs.len() > 1 => {
                let pairs = sides.windows(2).zip(signs);
                let all = pairs
                    .map(|(pair, sign)| Node::new(Kind::Compare(pair.to_vec(), vec![*sign]), span));
                self.fact(&Node::new(Kind::And(all.collect()), span), st)
            }
            Kind::Compare(sides, signs) => {
                let of = self.env.infer(&sides[0], &st.scope());
                let is_equal = signs[0] == Sign::Equal;
                let is_true = match sides[1].head() {
                    _ if !self.in_law.get() && self.inside(&sides[0], st).is_some() => None,
                    _ if signs[0] != Sign::Equal && signs[0] != Sign::NotEqual => None,
                    _ if !self.is_fact(&sides[0], st) => None,
                    Some("True") => Some(is_equal),
                    Some("False") => Some(!is_equal),
                    _ => None,
                };
                if let Some(is_true) = is_true {
                    let fact = self.fact(&sides[0], st)?;
                    return Ok(match is_true {
                        true => fact,
                        false => pipe(fact, "Not", vec![], span),
                    });
                }
                let is_asked =
                    self.is_asked(&sides[0], &sides[1], st) || self.inside(&sides[0], st).is_some();
                if is_asked && matches!(signs[0], Sign::Equal | Sign::NotEqual) {
                    let law = |is: &str, when: Node| Cased {
                        law: Law {
                            acts: false,
                            left: Node::name("Bool", span),
                            right: Some(Node::name(is, span)),
                            when: Some(when),
                            span,
                        },
                        role: Role::Answers(0),
                    };
                    let contrary = match signs[0] {
                        Sign::Equal => Sign::NotEqual,
                        _ => Sign::Equal,
                    };
                    let other = Kind::Compare(sides.clone(), vec![contrary]);
                    let laws = vec![
                        law("True", node.clone()),
                        law("False", Node::new(other, span)),
                    ];
                    let mut body = self.decide(laws, st, &[named("Bool")])?;
                    return Ok(body.pop().expect("a fact"));
                }
                let is_scalar = |ty: &Ty| matches!(ty.head(), Some("Float" | "Int" | "Text"));
                // A name for one may say itself what is the same.
                let both = [of.clone(), self.env.infer(&sides[1], &st.scope())];
                let is_own = self.env.taken("Same", &both).is_some_and(|t| is_whole(&t));
                let (op, contrary) = match signs[0] {
                    Sign::NotEqual
                        if self.in_law.get() || is_scalar(&self.env.root(&of)) && !is_own =>
                    {
                        ("Ne", false)
                    }
                    sign => operation(mask(sign)),
                };
                let fact = self.compare(&sides[0], op, &sides[1], st)?;
                Ok(match contrary {
                    true => pipe(fact, "Not", vec![], span),
                    false => fact,
                })
            }
            _ => Ok(self.main(node, st)?.0),
        }
    }
}

/// How an arm is written.
enum Pattern {
    Bool(bool),
    Case(TypeExpr),
    Literal(ast::ArmLiteral),
    /// The texts, or the numbers, that no arm names, by their type.
    Other(String),
}

impl Pattern {
    /// The name the arm gives a value.
    fn binds(&self) -> Option<String> {
        match self {
            Pattern::Case(TypeExpr::Named { name, generics, .. }) => {
                let wrapped = matches!(&name[..], "Some" | "Ok" | "Err");
                match (wrapped, generics.first()) {
                    (true, Some(TypeExpr::Named { name, .. })) => Some(name.clone()),
                    _ => Some(name.clone()),
                }
            }
            Pattern::Other(of) => Some(of.clone()),
            _ => None,
        }
    }

    fn arm(self, return_ty: &TypeExpr, body: Vec<Expr>, span: Span) -> ast::MatchArm {
        match self {
            Pattern::Bool(is) => {
                let name = if is { "True" } else { "False" };
                arm(plain(name, vec![], span), return_ty, body, span)
            }
            Pattern::Case(ty) => arm(ty, return_ty, body, span),
            Pattern::Other(of) => arm(plain(&of, vec![], span), return_ty, body, span),
            Pattern::Literal(is) => {
                let of = match is {
                    ast::ArmLiteral::Int(_) => "Int",
                    ast::ArmLiteral::Str(_) => "String",
                };
                ast::MatchArm {
                    literals: vec![is],
                    ..arm(plain(of, vec![], span), return_ty, body, span)
                }
            }
        }
    }
}

impl Question {
    fn about(&self) -> &Node {
        match self {
            Question::Case(node, _)
            | Question::Fact(node)
            | Question::Number(node, ..)
            | Question::Numbers(node, _)
            | Question::Pair(node, ..)
            | Question::Text(node) => node,
        }
    }
}

/// Texts that lead to one body share an arm.
fn merged(arms: Vec<ast::MatchArm>) -> Vec<ast::MatchArm> {
    let mut out: Vec<ast::MatchArm> = Vec::new();
    let body = |arm: &ast::MatchArm| bare_body(&arm.body.exprs);
    for arm in arms {
        let same = out.iter_mut().find(|other| {
            !arm.literals.is_empty() && !other.literals.is_empty() && body(other) == body(&arm)
        });
        match same {
            Some(other) => other.literals.extend(arm.literals),
            None => out.push(arm),
        }
    }
    out
}

/// What is left of `known` where the number stands so to `n`.
fn cut(known: &[(i64, i64)], mask: u8, n: i64) -> Ranges {
    let mut wanted = Vec::new();
    if mask & LESS != 0 && n > i64::MIN {
        wanted.push((i64::MIN, n - 1));
    }
    if mask & EQUAL != 0 {
        wanted.push((n, n));
    }
    if mask & GREATER != 0 && n < i64::MAX {
        wanted.push((n + 1, i64::MAX));
    }
    let mut out = Ranges::new();
    for (a, b) in known {
        for (c, d) in &wanted {
            let (low, high) = (*a.max(c), *b.min(d));
            if low > high {
                continue;
            }
            match out.last_mut() {
                Some(last) if last.1 != i64::MAX && last.1 + 1 == low => last.1 = high,
                _ => out.push((low, high)),
            }
        }
    }
    out
}

fn sign(mask: u8) -> &'static str {
    match mask {
        LESS => "<",
        3 => "<=",
        EQUAL => "=",
        GREATER => ">",
        6 => ">=",
        _ => "!=",
    }
}

fn is_raw(pieces: &[Piece]) -> bool {
    pieces.iter().all(|p| matches!(p, Piece::Raw(_)))
}

fn raw(pieces: &[Piece]) -> String {
    let text = pieces.iter().map(|p| match p {
        Piece::Raw(text) => &text[..],
        Piece::Hole(_) => "",
    });
    text.collect()
}

/// The literals that `laws` ask `node` to be.
fn asked<T: PartialEq>(laws: &[Cased], node: &Node, read: impl Fn(&Node) -> Option<T>) -> Vec<T> {
    fn look(cond: &Node, node: &Node, say: &mut dyn FnMut(&Node)) {
        match &cond.kind {
            Kind::And(all) | Kind::Or(all) => all.iter().for_each(|c| look(c, node, say)),
            Kind::Compare(sides, signs) => {
                for (pair, sign) in sides.windows(2).zip(signs) {
                    let equality = matches!(sign, Sign::Equal | Sign::NotEqual);
                    if !equality || !pair.contains(node) {
                        pair.iter().for_each(|c| look(c, node, say));
                        continue;
                    }
                    for side in pair {
                        let side = match &side.kind {
                            Kind::Without(_, except) => except,
                            _ => side,
                        };
                        match &side.kind {
                            Kind::Or(of) => of.iter().for_each(&mut *say),
                            _ => say(side),
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for when in laws.iter().filter_map(|l| l.law.when.as_ref()) {
        look(when, node, &mut |side| {
            out.extend(read(side).filter(|is| !out.contains(is)));
        });
    }
    out
}

/// Whether `node` is written as a type is, no name of it being a value.
fn is_type(node: &Node, st: &State) -> bool {
    match &node.kind {
        Kind::Name(_) => true,
        Kind::Of(_, of) => { of.iter() }.all(|n| match &n.kind {
            Kind::Name(name) => !st.names.contains_key(name),
            _ => is_type(n, st),
        }),
        _ => false,
    }
}

fn same_case(a: &Ty, b: &Ty) -> bool {
    a == b || a.head().is_some() && a.head() == b.head()
}

fn ty_case(ty: &Ty) -> &Ty {
    match ty {
        Ty::Or(answers) => &answers[0],
        ty => ty,
    }
}

/// Whether `law` speaks of the very `node`.
fn laws_say(law: &Law, node: &Node) -> bool {
    let mut found = false;
    let all = [Some(&law.left), law.right.as_ref(), law.when.as_ref()];
    for one in all.into_iter().flatten() {
        one.each(&mut |n| found |= n == node);
    }
    found
}

/// Whether two laws say one thing.
fn same(a: &Cased, b: &Cased) -> bool {
    a.role == b.role && a.law.left == b.law.left && a.law.right == b.law.right
}

fn said(law: &Law) -> String {
    let left = printer::line(&law.left);
    match &law.right {
        Some(right) => format!("{left} = {}", printer::line(right)),
        None => left,
    }
}

/// Every name `node` says, a type's or a value's.
/// Whether `node` says `name` besides where it says `known`.
fn says_past(node: &Node, name: &str, known: &Node) -> bool {
    let count = |of: &Node| {
        let mut count = 0;
        each_name(of, &mut |said| count += usize::from(said == name));
        count
    };
    let mut again = 0;
    node.each(&mut |n| again += usize::from(n == known));
    count(node) > again * count(known)
}

pub fn each_name(node: &Node, say: &mut dyn FnMut(&str)) {
    node.each(&mut |n| {
        if let Kind::Name(name) | Kind::Of(name, _) = &n.kind {
            say(name);
        }
    });
}

/// Whether a passage takes what it is given as it is.
fn is_whole(taken: &Taken) -> bool {
    taken.fills.iter().all(|(_, fit)| *fit == Fit::Whole)
}
