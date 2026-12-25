//! The laws of a passage as one decision: each question is asked once, and
//! every way through it has exactly one answer.

use super::core::{self, *};
use super::elaborate::{spelled, wrong, Elaborator};
use super::printer;
use super::tree::*;
use super::types::*;
use crate::ast::{self, Expr, TypeExpr};
use crate::error::{Result, Span};
use std::collections::HashMap;

/// What is known at one point of the decision.
#[derive(Clone, Default)]
pub struct State {
    /// Each name, its type and how the core reads it.
    names: HashMap<String, (Ty, Expr)>,
    /// What an expression is, where its case has been asked.
    pub told: Vec<(Node, Expr, Ty)>,
    facts: Vec<(Node, bool)>,
    numbers: Vec<(Node, Vec<(i64, i64)>)>,
    /// How the first stands to the second: less, equal, greater.
    pairs: Vec<(Node, Node, u8)>,
    texts: Vec<(Node, Is)>,
    /// The way here, for an error.
    path: Vec<String>,
    /// What the header says it touches.
    pub world: Vec<String>,
    /// Whether a name nobody gives stands for any value of its type.
    pub open: bool,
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

    pub fn of(p: &Passage) -> Self {
        let mut st = State::default();
        st.enter(p);
        st
    }

    /// Bind what the header of `p` names.
    pub fn enter(&mut self, p: &Passage) {
        for input in inputs(p).iter().chain(&p.world) {
            let Some(head) = input.head() else { continue };
            self.bind(head, ty(input));
            if let Kind::Nth(..) = &input.kind {
                let one = part(var(&core::name(head), input.span), "1", input.span);
                let name = printer::line(input);
                self.names.insert(name, (ty(input), one));
            }
        }
        let world = p.world.iter().filter_map(Node::head);
        self.world.extend(world.map(str::to_string));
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

    fn way(&self) -> String {
        match self.path.is_empty() {
            true => String::new(),
            false => format!(" when {}", self.path.join(" & ")),
        }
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
    /// Gives a case of the answer asked for.
    Case,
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
                    matches!(cases, Ty::Choice(all) if all.contains(&named(name)))
                };
                match rank {
                    Some(rank) => Role::Answers(rank),
                    None if law.right.is_some() => Role::Names(name.clone()),
                    None if is_case() => Role::Case,
                    None => Role::Acts,
                }
            }
            _ if law.acts && law.right.is_none() => Role::Acts,
            _ => {
                return wrong(
                    format!("`{}` is not what this passage answers", printer::line(&law.left)),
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
    Number(Node, u8, i64),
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
        let mut left = Vec::new();
        let mut answer: Option<Cased> = None;
        let mut ask: Option<(usize, Box<Question>)> = None;
        for law in laws {
            let when = law.law.when.as_ref();
            if let Some(name) = when.and_then(|w| self.unnamed(w, &left, st)) {
                return self.name_it(&name, left, st, goal);
            }
            match when.map_or(Ok(Told::Yes), |w| self.told(w, st))? {
                Told::No => continue,
                Told::Yes => {
                    let mut law = law;
                    law.law.when = None;
                    let says = matches!(law.role, Role::Answers(_) | Role::Case);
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
                        Role::Answers(_) | Role::Case => 0,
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
                    .partition(|l| matches!(l.role, Role::Answers(_) | Role::Case));
                self.alone(&others, st)?;
                let mut laws = rest;
                laws.push(law);
                self.decide(laws, st, goal)
            }
            (_, Some((_, question))) => self.split(*question, left, st, goal),
            (answer, None) => self.leaf(answer, left, st, goal),
        }
    }

    /// Whether at most one of `laws` holds in every case.
    fn alone(&self, laws: &[Cased], st: &State) -> Result<()> {
        let mut yes: Option<&Cased> = None;
        let mut ask = None;
        for law in laws {
            let when = law.law.when.as_ref();
            match when.map_or(Ok(Told::Yes), |w| self.told(w, st))? {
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
            self.alone(laws, &st)?;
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
        each_name(node, &mut |said| {
            found |= said == name || {
                !st.names.contains_key(said)
                    && self.env.part(&named(name), said).is_some()
            }
        });
        found
    }

    /// Give `name` its value, then go on.
    fn name_it(
        &self,
        name: &str,
        laws: Vec<Cased>,
        st: &State,
        goal: &[Ty],
    ) -> Result<Vec<Expr>> {
        let (mine, rest): (Vec<_>, Vec<_>) = laws
            .into_iter()
            .partition(|l| l.role == Role::Names(name.to_string()));
        for law in &mine {
            let Some(when) = &law.law.when else { continue };
            if let Told::Ask(question) = self.told(when, st)? {
                let laws = mine.iter().chain(&rest).cloned().collect();
                return self.split(*question, laws, st, goal);
            }
        }
        let law = &mine[0].law;
        let right = law.right.as_ref().expect("a name stands for something");
        if let Some(other) = self.unnamed(right, &rest, st) {
            let laws = mine.iter().chain(&rest).cloned().collect();
            return self.name_it(&other, laws, st, goal);
        }
        let span = law.span;
        let (value, from) = self.value(right, st)?;
        let is_declared = self.env.known(name).ty.is_some();
        let (value, is) = match is_declared {
            true => {
                let is = named(name);
                (self.coerce(value, &from, &is, span), is)
            }
            false => {
                let (value, from) = match self.env.may(&from) {
                    Some(answers) => (climbing(value, span), answers[0].clone()),
                    None => (value, from),
                };
                self.mint(name, vec![], &from, span);
                (self.relabel(value, name, span), from)
            }
        };
        let mut inner = st.clone();
        inner.bind(name, is);
        let body = self.decide(rest, &inner, goal)?;
        let pattern = plain(&core::name(name), vec![], span);
        let arms = vec![arm(pattern, &self.answers(goal, span), body, span)];
        Ok(vec![dispatch(value, arms, span)])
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
        let acts: Vec<Cased> = { laws.iter() }
            .filter(|l| l.role == Role::Acts)
            .cloned()
            .collect();
        let speaks = answer.iter().chain(&acts).flat_map(|l| {
            let left = (l.role == Role::Acts).then_some(&l.law.left);
            left.into_iter().chain(&l.law.right)
        });
        for node in speaks {
            if let Some(name) = self.unnamed(node, &laws, st) {
                return self.name_it(&name, laws, st, goal);
            }
        }
        let mut out = Vec::new();
        for act in &acts {
            self.act(&act.law, st, &mut out)?;
        }
        let Some(Cased { law, role }) = answer else {
            if goal[0] == Ty::Nothing {
                if goal.len() > 1 || out.is_empty() {
                    let nothing = var("Unit", Span::default());
                    out.push(self.wrapped(nothing, goal, 0, Span::default()));
                }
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
                (make(&core::name(name), vec![], span), named(name))
            }
            Some(right) => {
                if let (Kind::And(parts), Some(name)) = (&right.kind, goal[rank].head()) {
                    (self.call(name, parts, span, st)?.0, goal[rank].clone())
                } else {
                    self.value(right, st)?
                }
            }
        };
        // The same answers, just as they come.
        if rank == 0 && goal.len() > 1 {
            let whole = Ty::Or(goal.to_vec());
            out.push(self.coerce(value, &from, &whole, span));
            return Ok(out);
        }
        let value = match (self.env.may(&from), rank) {
            (Some(_), _) if self.env.may(&goal[rank]).is_some() => value,
            (Some(answers), _) => {
                let climbed = climbing(value, span);
                match rank {
                    0 => climbed,
                    _ => self.coerce(climbed, &answers[0], &goal[rank], span),
                }
            }
            (None, 0) => value,
            (None, _) => self.coerce(value, &from, &goal[rank], span),
        };
        out.push(match rank {
            0 => value,
            _ => self.wrapped(value, goal, rank, span),
        });
        Ok(out)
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
                format!("`{place}` changes here: the header says it, `! {place}`"),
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
            let (value, from) = self.main(item, st)?;
            match from {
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
            _ => Ok(self.known_fact(cond, st)),
        }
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
            matches!(n.kind, Kind::Int(_)) || matches!(&n.kind, Kind::Text(p) if is_raw(p))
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
        let scope = st.scope();
        let of = self.env.infer(a, &scope);
        if equality {
            let of_bool = self.env.root(&of).head() == Some("Bool");
            match b.head() {
                Some("True") if of_bool => return Ok(flip(self.told(a, st)?)),
                Some("False") if of_bool => return Ok(flip(not(self.told(a, st)?))),
                _ => {}
            }
            match &b.kind {
                Kind::Or(options) => {
                    let options = options.iter().map(|o| self.compared(a, Sign::Equal, o, st));
                    let mut ask = None;
                    for option in options {
                        match option? {
                            Told::Yes => return Ok(flip(Told::Yes)),
                            Told::No => {}
                            it => {
                                ask.get_or_insert(it);
                            }
                        }
                    }
                    return Ok(flip(ask.unwrap_or(Told::No)));
                }
                Kind::Without(_, except) => {
                    return Ok(flip(not(self.compared(a, Sign::Equal, except, st)?)));
                }
                Kind::Name(_) | Kind::Of(..) => {
                    if let Some(it) = self.case(a, &of, b, st) {
                        return Ok(flip(it));
                    }
                }
                _ => {}
            }
        }
        if let Some(answers) = self.env.may(&of) {
            // A refusal climbs, once it is known that the header takes it.
            let _ = answers;
        }
        let of = match self.env.may(&of) {
            Some(answers) => answers[0].clone(),
            None => of,
        };
        let root = self.env.root(&of);
        if root.head() == Some("Float") {
            let whole = Node::new(Kind::Compare(vec![a.clone(), b.clone()], vec![sign]), a.span);
            return Ok(match sign {
                Sign::NotEqual => {
                    let equal = Kind::Compare(vec![a.clone(), b.clone()], vec![Sign::Equal]);
                    not(self.known_fact(&Node::new(equal, a.span), st))
                }
                _ => self.known_fact(&whole, st),
            });
        }
        if let (Kind::Int(n), Some("Int")) = (&b.kind, root.head()) {
            let known = st.numbers.iter().find(|(of, _)| of == a);
            let all = [(i64::MIN, i64::MAX)];
            let known = known.map_or(&all[..], |(_, known)| &known[..]);
            let within = cut(known, mask(sign), *n);
            return Ok(match within.is_empty() {
                true => Told::No,
                _ if within == known => Told::Yes,
                _ => Told::Ask(Box::new(Question::Number(a.clone(), mask(sign), *n))),
            });
        }
        if let (Kind::Text(pieces), true) = (&b.kind, equality) {
            if is_raw(pieces) {
                let text = raw(pieces);
                let known = st.texts.iter().find(|(of, _)| of == a);
                let it = match known {
                    Some((_, Is::One(is))) => told(*is == text),
                    Some((_, Is::NoneOf(not))) if not.contains(&text) => Told::No,
                    _ => Told::Ask(Box::new(Question::Text(a.clone()))),
                };
                return Ok(flip(it));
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

    /// `a = Case`: whether it is that one; `None` where `case` is a value.
    fn case(&self, a: &Node, of: &Ty, case: &Node, st: &State) -> Option<Told> {
        let wanted = ty(case);
        let below = self.cases_below(of);
        let is_case = below.iter().any(|c| same_case(c, &wanted));
        if !is_case {
            let name = case.head()?;
            let bound = st.names.contains_key(name);
            let is_type = !bound && self.env.chain(of).iter().any(|t| same_case(t, &wanted));
            let told_case = st.told.iter().any(|(node, ..)| node == a);
            let is_one = self.env.known(name).ty.is_some()
                || matches!(wanted, Ty::Nothing)
                || self.env.known(name).passages.is_empty();
            return match is_type {
                true => Some(Told::Yes),
                false if told_case && is_one && !bound => Some(Told::No),
                false => None,
            };
        }
        Some(Told::Ask(Box::new(Question::Case(
            a.clone(),
            of.clone(),
        ))))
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
        let return_ty = self.answers(goal, Span::default());
        let mut st = st.clone();
        // What the arms bind takes the name of what is still spoken of.
        let mut aside: Vec<(String, Expr)> = Vec::new();
        for (pattern, _) in self.ways(&question, &laws, &st)? {
            let Some(name) = pattern.binds() else { continue };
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
                    let right = law.right.as_ref().is_some_and(|r| self.reads(r, &said, &st));
                    when || right || self.reads(&law.left, &said, &st)
                };
                if needed || !laws.iter().any(speaks) {
                    continue;
                }
                let (ty, value) = st.names[&said].clone();
                let (other, letters) = self.set_aside(&said, &ty);
                let _ = letters;
                aside.push((other.clone(), value));
                let set = var(&other, Span::default());
                for (_, value, _) in &mut st.told {
                    if is_name(value) {
                        *value = set.clone();
                    }
                }
                st.names.insert(said, (ty, set));
            }
        }
        let span = question.about().span;
        let scrutinee = self.asked(&question, &st)?;
        let mut arms = Vec::new();
        for (pattern, inner) in self.ways(&question, &laws, &st)? {
            let body = self.decide(laws.clone(), &inner, goal)?;
            arms.push(pattern.arm(self, &return_ty, body, span));
        }
        let mut out = dispatch(scrutinee, merged(arms), span);
        for (name, value) in aside.into_iter().rev() {
            let pattern = plain(&name, vec![], span);
            let named = pipe(value, &name, vec![], span);
            let arms = vec![arm(pattern, &return_ty, vec![out], span)];
            out = dispatch(named, arms, span);
        }
        Ok(vec![out])
    }

    /// A name of its own for the value `name`, while another takes its.
    fn set_aside(&self, name: &str, ty: &Ty) -> (String, Vec<String>) {
        let mut other = format!("Outer{name}");
        let core = self.core_ty(ty, Span::default());
        let text = ast::type_expr_canonical(&core);
        let mut count = 1;
        loop {
            let minted = self.minted.borrow();
            match minted.get(&other) {
                Some(def) if ast::type_expr_canonical(&def.body) != text => {
                    count += 1;
                    other = format!("Outer{name}{count}");
                }
                _ => break,
            }
        }
        self.mint(&other, vec![], ty, Span::default());
        (other, vec![])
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

    /// The core expression a question looks at.
    fn asked(&self, question: &Question, st: &State) -> Result<Expr> {
        let compare = |a: &Node, op: &str, b: Expr| -> Result<Expr> {
            Ok(pipe(self.main(a, st)?.0, op, vec![b], a.span))
        };
        match question {
            Question::Case(of, _) => Ok(self.value(of, st)?.0),
            Question::Text(of) => Ok(self.main(of, st)?.0),
            Question::Fact(of) => match &of.kind {
                Kind::Compare(sides, signs) => {
                    let (op, _) = operation(mask(signs[0]));
                    compare(&sides[0], op, self.main(&sides[1], st)?.0)
                }
                _ => Ok(self.main(of, st)?.0),
            },
            Question::Number(of, mask, n) => {
                let span = of.span;
                let (op, _) = operation(*mask);
                compare(of, op, Expr::IntLit { value: *n, span })
            }
            Question::Pair(a, b, mask) => {
                let (op, _) = operation(*mask);
                compare(a, op, self.main(b, st)?.0)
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
        let two = |yes: State, no: State, contrary: bool| {
            let (t, f) = if contrary { (no, yes) } else { (yes, no) };
            Ok(vec![(Pattern::Bool(false), f), (Pattern::Bool(true), t)])
        };
        match question {
            Question::Case(node, of) => Ok(self.replies(node, of, st)),
            Question::Fact(node) => {
                let said = printer::line(node);
                let mut yes = st.with(format!("{said} = True"));
                let mut no = st.with(format!("{said} = False"));
                yes.facts.push((node.clone(), true));
                no.facts.push((node.clone(), false));
                two(yes, no, false)
            }
            Question::Number(node, mask, n) => {
                let all = vec![(i64::MIN, i64::MAX)];
                let known = st.numbers.iter().find(|(of, _)| of == node);
                let known = known.map_or(all, |(_, known)| known.clone());
                let reply = |mask: u8| {
                    let mut st = st.with(format!("{} {} {n}", printer::line(node), sign(mask)));
                    st.numbers.retain(|(of, _)| of != node);
                    st.numbers.push((node.clone(), cut(&known, mask, *n)));
                    st
                };
                two(reply(*mask), reply(7 & !mask), operation(*mask).1)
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
                let mut texts = Vec::new();
                for law in laws {
                    if let Some(when) = &law.law.when {
                        texts_of(when, node, &mut texts);
                    }
                }
                let said = printer::line(node);
                let mut out = Vec::new();
                for text in &texts {
                    let mut st = st.with(format!("{said} = \"{text}\""));
                    st.texts.push((node.clone(), Is::One(text.clone())));
                    out.push((Pattern::Text(text.clone()), st));
                }
                let mut st = st.with(format!("{said} is another text"));
                st.texts.push((node.clone(), Is::NoneOf(texts)));
                out.push((Pattern::Other, st));
                Ok(out)
            }
        }
    }

    /// The cases of `node`, a value of type `of`.
    fn replies(&self, node: &Node, of: &Ty, st: &State) -> Vec<(Pattern, State)> {
        let span = node.span;
        let said = printer::line(node);
        let reply = |pattern: TypeExpr, name: Option<&str>, value: Expr, ty: Ty| {
            let mut inner = st.with(format!("{said} = {}", spelled(ty_case(&ty))));
            inner.told.push((node.clone(), value.clone(), ty.clone()));
            if let Some(name) = name {
                if !inner.names.contains_key(name) || matches!(&node.kind, Kind::Name(n) if n == name)
                {
                    inner.names.insert(name.to_string(), (ty.clone(), value));
                }
            }
            (Pattern::Case(pattern), inner)
        };
        let holding = |wrap: Option<&str>, ty: &Ty| {
            let core = self.core_ty(ty, span);
            let pattern = match wrap {
                Some(wrap) => plain(wrap, vec![core.clone()], span),
                None => core.clone(),
            };
            let name = match &core {
                TypeExpr::Named { name, .. } => name.clone(),
                _ => "Unit".to_string(),
            };
            let is_constant = matches!(ty, Ty::Named(n, _) if self.env.root(&named(n)) == Ty::Nothing
                    || self.env.root(&named(n)) == *ty && !is_primitive(n));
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
                    return vec![none, holding(Some("Some"), &main)];
                }
                let refused = self.refused(&refusals);
                let main = match missing {
                    true => Ty::Or(vec![main, Ty::Nothing]),
                    false => main,
                };
                vec![holding(Some("Err"), &refused), holding(Some("Ok"), &main)]
            }
            Ty::Choice(cases) => cases.iter().map(|case| holding(None, case)).collect(),
            _ => vec![],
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
                    facts.push(self.fact(one, st)?);
                }
                let first = facts.remove(0);
                Ok(facts
                    .into_iter()
                    .fold(first, |a, b| pipe(a, op, vec![b], span)))
            }
            Kind::Compare(sides, signs) if signs.len() > 1 => {
                let pairs = sides.windows(2).zip(signs);
                let all = pairs.map(|(pair, sign)| {
                    Node::new(Kind::Compare(pair.to_vec(), vec![*sign]), span)
                });
                self.fact(&Node::new(Kind::And(all.collect()), span), st)
            }
            Kind::Compare(sides, signs) => {
                let of = self.env.infer(&sides[0], &st.scope());
                let is_case = match &sides[1].kind {
                    Kind::Or(_) | Kind::Without(..) => true,
                    Kind::Name(_) | Kind::Of(..) => self.case(&sides[0], &of, &sides[1], st).is_some(),
                    _ => false,
                };
                if is_case && matches!(signs[0], Sign::Equal | Sign::NotEqual) {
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
                let (op, contrary) = match signs[0] {
                    Sign::NotEqual => ("Ne", false),
                    sign => operation(mask(sign)),
                };
                debug_assert!(!contrary);
                let a = self.main(&sides[0], st)?;
                let (b, from) = self.main(&sides[1], st)?;
                let _ = from;
                Ok(pipe(a.0, op, vec![b], span))
            }
            _ => Ok(self.main(node, st)?.0),
        }
    }
}

/// How an arm is written.
enum Pattern {
    Bool(bool),
    Case(TypeExpr),
    Text(String),
    /// The texts no arm names.
    Other,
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
            Pattern::Other => Some("String".to_string()),
            _ => None,
        }
    }

    fn arm(
        self,
        _of: &Elaborator,
        return_ty: &TypeExpr,
        body: Vec<Expr>,
        span: Span,
    ) -> ast::MatchArm {
        match self {
            Pattern::Bool(is) => {
                let name = if is { "True" } else { "False" };
                arm(plain(name, vec![], span), return_ty, body, span)
            }
            Pattern::Case(ty) => arm(ty, return_ty, body, span),
            Pattern::Other => arm(plain("String", vec![], span), return_ty, body, span),
            Pattern::Text(text) => ast::MatchArm {
                literals: vec![ast::ArmLiteral::Str(text)],
                ..arm(plain("String", vec![], span), return_ty, body, span)
            },
        }
    }
}

impl Question {
    fn about(&self) -> &Node {
        match self {
            Question::Case(node, _)
            | Question::Fact(node)
            | Question::Number(node, ..)
            | Question::Pair(node, ..)
            | Question::Text(node) => node,
        }
    }
}

/// Texts that lead to one body share an arm.
fn merged(arms: Vec<ast::MatchArm>) -> Vec<ast::MatchArm> {
    let mut out: Vec<ast::MatchArm> = Vec::new();
    let body = |arm: &ast::MatchArm| {
        let exprs = arm.body.exprs.iter();
        exprs.map(|e| crate::formatter::emit_expr(e, 0)).collect::<Vec<_>>()
    };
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
fn cut(known: &[(i64, i64)], mask: u8, n: i64) -> Vec<(i64, i64)> {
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
    let mut out: Vec<(i64, i64)> = Vec::new();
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

/// The texts `cond` compares `node` with.
fn texts_of(cond: &Node, node: &Node, out: &mut Vec<String>) {
    let mut gather = |of: &Node| {
        if let Kind::Text(pieces) = &of.kind {
            if is_raw(pieces) && !out.contains(&raw(pieces)) {
                out.push(raw(pieces));
            }
        }
    };
    match &cond.kind {
        Kind::And(all) | Kind::Or(all) => all.iter().for_each(|c| texts_of(c, node, out)),
        Kind::Compare(sides, _) if sides.contains(node) => {
            for side in sides {
                match &side.kind {
                    Kind::Or(of) => of.iter().for_each(&mut gather),
                    Kind::Without(_, except) => match &except.kind {
                        Kind::Or(of) => of.iter().for_each(&mut gather),
                        _ => gather(except),
                    },
                    _ => gather(side),
                }
            }
        }
        Kind::Compare(sides, _) => sides.iter().for_each(|c| texts_of(c, node, out)),
        _ => {}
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
pub fn each_name(node: &Node, say: &mut dyn FnMut(&str)) {
    match &node.kind {
        Kind::Name(name) => say(name),
        Kind::Of(name, args) => {
            say(name);
            args.iter().for_each(|a| each_name(a, say));
        }
        Kind::Nth(of, _) | Kind::Empty(of) | Kind::Old(of) | Kind::New(of) => each_name(of, say),
        Kind::Called(_, of) => each_name(of, say),
        Kind::And(of) | Kind::Or(of) | Kind::Then(of) | Kind::Compare(of, _) => {
            of.iter().for_each(|n| each_name(n, say))
        }
        Kind::With(a, b) | Kind::Without(a, b) | Kind::Math(_, a, b) | Kind::Arrow(a, b) => {
            each_name(a, say);
            each_name(b, say);
        }
        Kind::Text(pieces) | Kind::Json(pieces) | Kind::Html(pieces) => {
            for piece in pieces {
                if let Piece::Hole(node) = piece {
                    each_name(node, say);
                }
            }
        }
        Kind::Passage(p) => {
            for law in &p.laws {
                let all = [Some(&law.left), law.right.as_ref(), law.when.as_ref()];
                all.into_iter().flatten().for_each(|n| each_name(n, say));
            }
        }
        Kind::Int(_) | Kind::Float(_) | Kind::Measure(..) => {}
    }
}
