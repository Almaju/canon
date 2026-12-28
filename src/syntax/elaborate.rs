//! From the tree of a source file to the core one, which the checker, the
//! law solver and the generators read.

use super::addresses;
use super::cases::{Cased, State};
use super::core::{self, *};
use super::printer;
use super::spans::bare_body;
use super::tables;
use super::tree::*;
use super::types::*;
use super::NAMELESS;
use crate::ast::{self, Expr, FunctionDef, LitPart, TypeDef, TypeExpr};
use crate::error::{CanonError, Result, Span};
use crate::settled::filled;
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};

pub struct Elaborator<'a> {
    pub env: &'a Env<'a>,
    /// The types no source names: what a header refuses, a value set aside.
    pub minted: RefCell<BTreeMap<String, TypeDef>>,
    /// The names that are operations: `Inserted(K & V) = Map(K & V)`.
    operations: HashSet<String>,
    /// Whether what is read now is a law for the solver.
    pub in_law: Cell<bool>,
    /// Whether that law is about an answer, and does not give it.
    pub in_property: Cell<bool>,
    /// What the header read now answers.
    header: RefCell<Vec<Ty>>,
    /// The name of that.
    gives: RefCell<String>,
    /// Whether that passage says which values are one.
    tells: Cell<bool>,
    /// The passages from what a value refuses to all that a header does.
    carried: RefCell<BTreeMap<(String, String), FunctionDef>>,
    /// The calls of the passage read now that touch the world.
    touching: RefCell<Vec<Node>>,
    /// What climbs out of a passage whose header is not written yet.
    pub refused: RefCell<Option<Vec<Ty>>>,
    /// The first refusal the passage read now sends to its header.
    climbed: Cell<Option<Span>>,
    /// The first value called a name whose condition is not met, or asked.
    unasked: RefCell<Option<CanonError>>,
}

/// Whether the compiler made `name`: no source writes a `0` before a capital.
pub fn is_made(name: &str) -> bool {
    let letters = name.as_bytes().windows(3);
    { letters }.any(|w| w[1] == b'0' && w[0].is_ascii_lowercase() && w[2].is_ascii_uppercase())
}

pub fn wrong<T>(message: String, span: Span) -> Result<T> {
    Err(CanonError::CheckError { message, span })
}

/// The declarations of `file`, as the core has them.
pub fn elaborate(file: &File, env: &Env) -> Result<ast::Module> {
    let mut this = Elaborator::new(env);
    let mut items = Vec::new();
    this.operations = { file.items.iter() }
        .filter_map(|item| match item {
            Item::Passage(p) if p.operation.is_some() => p.gives().map(str::to_string),
            _ => None,
        })
        .collect();
    // What a server's types ask is looked at where they are read and kept.
    let serves = addresses::entry(file).is_some();
    // Whether laws of the file say more than an answer.
    let told = !serves
        && file.items.iter().any(|item| match item {
            Item::Passage(p) => this.has_properties(p),
            Item::Type(_) | Item::Example(..) => false,
        });
    let asks = |item: &Item| matches!(item, Item::Type(t) if t.cond.is_some());
    let solved = told || !serves && file.items.iter().any(asks);
    let written = file.items.iter().map(|item| (item, true));
    for (item, is_written) in written.chain(file.made.iter().map(|item| (item, false))) {
        match item {
            // What it stands for is among those made.
            Item::Passage(p) if addresses::stands(p, env) => {}
            Item::Type(t) => {
                this.named(t, file)?;
                this.cases(t);
                if !this.operations.contains(&t.name) {
                    items.push(ast::Item::TypeDef(this.type_def(t)?));
                }
                if let (Some(cond), true) = (&t.cond, solved) {
                    this.holds(cond, &mut items)?;
                }
            }
            Item::Passage(p) => {
                let p = &this.tabled(p, &State::of(p).scope());
                let mut done = this.passage(p, (told, solved), &mut items);
                if is_written {
                    done = done.and_then(|()| p.laws.iter().try_for_each(|law| this.marked(law)));
                }
                done.map_err(|e| match e.span().line {
                    0 => e.moved(p.span),
                    _ => e,
                })?
            }
            Item::Example(left, right) => {
                let st = State::example();
                let (l, r) = this.example(left, right, &st)?;
                let end = left.span.end.max(right.span.end);
                let law = ast::equation(l, r, left.span, Span { end, ..left.span });
                items.push(ast::Item::Function(law));
            }
        }
    }
    let minted = this.minted.into_inner().into_values();
    items.extend(minted.map(ast::Item::TypeDef));
    let carried = this.carried.into_inner().into_values();
    items.extend(carried.map(ast::Item::Function));
    let imports = file.imports.iter().flat_map(|import| {
        import.names.iter().map(|(name, span)| ast::Import {
            name: ident(&core::name(name), *span),
            path: import.path.clone(),
        })
    });
    Ok(ast::Module {
        imports: imports.collect(),
        items,
        span: Span::default(),
        wit: None,
    })
}

/// How a passage of the file is told to the core.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    Constructor,
    /// `f = A => B`: an operation the solver reads as one.
    Operation,
}

impl<'a> Elaborator<'a> {
    pub fn new(env: &'a Env<'a>) -> Self {
        Elaborator {
            env,
            minted: RefCell::default(),
            operations: HashSet::new(),
            in_law: Cell::new(false),
            in_property: Cell::new(false),
            header: RefCell::default(),
            gives: RefCell::default(),
            tells: Cell::default(),
            carried: RefCell::default(),
            touching: RefCell::default(),
            refused: RefCell::default(),
            climbed: Cell::new(None),
            unasked: RefCell::default(),
        }
    }

    /// The declarations of `file`, the bodies left out.
    pub fn signatures(&self, file: &File) -> Result<Vec<ast::Item>> {
        let entry = addresses::entry(file);
        let each = file
            .items
            .iter()
            .chain(&entry)
            .filter_map(|item| match item {
                Item::Type(t) => Some(self.type_def(t).map(ast::Item::TypeDef)),
                Item::Passage(p) if addresses::stands(p, self.env) => None,
                Item::Passage(p) => {
                    let name = p.gives().unwrap_or("Run");
                    let header = self.header(p, Way::Constructor, name);
                    Some(header.map(ast::Item::Function))
                }
                Item::Example(..) => None,
            });
        each.collect()
    }

    pub fn type_def(&self, t: &Type) -> Result<TypeDef> {
        Ok(TypeDef {
            name: ident(&core::name(&t.name), t.span),
            generic_params: t.params.iter().map(|p| letter(p, None, t.span)).collect(),
            body: self.core_ty(&t.is(), t.span),
            function: false,
            span: t.span,
        })
    }

    /// A name that already says something else is no type's, unless the file
    /// has a passage to it.
    fn named(&self, t: &Type, file: &File) -> Result<()> {
        let again = file.items.iter().find_map(|item| match item {
            Item::Type(other) if other.name == t.name => Some(other.span != t.span),
            _ => None,
        });
        if again == Some(true) {
            return wrong(format!("`{}` is declared twice", t.name), t.span);
        }
        let cases: Vec<&str> = match &t.body.kind {
            Kind::Or(cases) => cases.iter().filter_map(Node::head).collect(),
            _ => vec![],
        };
        for names in [cases.clone(), t.params.iter().map(String::as_str).collect()] {
            let twice = (1..names.len()).find(|n| names[..*n].contains(&names[*n]));
            if let Some(n) = twice {
                return wrong(format!("`{}` is listed twice", names[n]), t.span);
            }
        }
        let given = file.items.iter().any(|item| match item {
            Item::Passage(p) => p.gives() == Some(&t.name),
            _ => false,
        });
        let operates = |name: &str| ast::is_builtin_pipe_vocabulary(&core::name(name));
        let (name, said, what) = match cases.into_iter().find(|case| operates(case)) {
            Some(case) => (case, "an operation of the library", "case"),
            None if is_any(&t.name) => (&t.name[..], "any type", "type"),
            None if !given && operates(&t.name) => {
                (&t.name[..], "an operation of the library", "type")
            }
            None => return Ok(()),
        };
        wrong(
            format!("`{name}` is {said}: give this {what} another name"),
            t.span,
        )
    }

    /// A case or a refusal nobody declares holds nothing.
    fn cases(&self, t: &Type) {
        if let Kind::Or(cases) = &t.body.kind {
            cases.iter().for_each(|case| self.mint_case(case));
        }
    }

    fn mint_case(&self, case: &Node) {
        let Kind::Name(name) = &case.kind else { return };
        let known = self.env.known(name);
        if known.ty.is_none() && name != "Nothing" && !is_any(name) && !is_primitive(name) {
            self.mint(name, vec![], &Ty::Nothing, case.span);
        }
    }

    pub fn mint(&self, name: &str, letters: Vec<String>, body: &Ty, span: Span) {
        let def = TypeDef {
            name: ident(&core::name(name), span),
            generic_params: letters.iter().map(|l| letter(l, None, span)).collect(),
            body: self.core_ty(body, span),
            function: false,
            span,
        };
        self.minted
            .borrow_mut()
            .entry(name.to_string())
            .or_insert(def);
    }

    /// The type that is one of several refusals. Each has a case of its
    /// own, `AOrB1` of `A`: a refusal is a type by itself too.
    pub fn refused(&self, refusals: &[Ty]) -> Ty {
        let (name, refusals) = several(refusals);
        if let [one] = &refusals[..] {
            return one.clone();
        }
        self.env.declare(&name, &refusals);
        let cases = refusals.iter().enumerate().map(|(i, refusal)| {
            let case = case_of(&name, i);
            self.mint(&case, vec![], refusal, Span::default());
            named(&case)
        });
        let cases = Ty::Choice(cases.collect());
        self.mint(&name, vec![], &cases, Span::default());
        named(&name)
    }

    /// `value`, a refusal, as the one of `refusals` it is.
    fn refusing(&self, value: Expr, refusal: &Ty, refusals: &[Ty], span: Span) -> Expr {
        let (name, refusals) = several(refusals);
        let at = refusals.iter().position(|r| r == refusal);
        match at.filter(|_| refusals.len() > 1) {
            Some(at) if self.env.root(refusal) == Ty::Nothing => {
                make(&case_of(&name, at), vec![], span)
            }
            Some(at) => make(&case_of(&name, at), vec![value], span),
            None => value,
        }
    }

    /// The answer of `value`, of which there are several; the others go to
    /// the header.
    pub fn climbing(&self, value: Expr, answers: &[Ty], span: Span) -> Expr {
        if let Some(climbed) = &mut *self.refused.borrow_mut() {
            for refusal in &answers[1..] {
                if !climbed.contains(refusal) {
                    climbed.push(refusal.clone());
                }
            }
        }
        let into = match &self.header.borrow()[..] {
            [] => vec![],
            answers => several(&sides(answers).2).1,
        };
        let (name, from) = several(&sides(answers).2);
        if !from.is_empty() && from.iter().all(|refusal| self.is_shown(refusal, 0)) {
            self.climbed.set(self.climbed.get().or(Some(span)));
        }
        let known = from.iter().all(|refusal| into.contains(refusal));
        if !from.is_empty() && from != into && into.len() > 1 && known {
            self.carry(&name, &from, &into, span);
        }
        climbing(value, span)
    }

    /// Whether the program can end by showing `of`: a text, and what is
    /// made of texts and numbers.
    fn is_shown(&self, of: &Ty, depth: usize) -> bool {
        let is_part = |of: &Ty| {
            let scalar = matches!(
                self.env.root(of).head(),
                Some("Bool" | "Float" | "Int" | "Text")
            );
            scalar || self.is_shown(of, depth + 1)
        };
        depth < 20
            && match self.env.root(of) {
                Ty::Named(name, _) => name == "Text",
                Ty::And(parts) => parts.iter().all(is_part),
                Ty::Choice(cases) => {
                    { cases.iter() }.all(|case| self.env.root(case) == Ty::Nothing || is_part(case))
                }
                _ => false,
            }
    }

    /// The passage from `name`, one of `from`, to one of `into`.
    fn carry(&self, name: &str, from: &[Ty], into: &[Ty], span: Span) {
        let refused = self.refused(into);
        let gives = self.core_ty(&refused, span);
        let from_core = var(&core::name(name), span);
        let body = match from {
            [one] => self.refusing(from_core, one, into, span),
            _ => {
                let arms = from.iter().enumerate().map(|(i, one)| {
                    let case = case_of(name, i);
                    let is = self.refusing(var(&case, span), one, into, span);
                    arm(plain(&case, vec![], span), &gives, vec![is], span)
                });
                dispatch(from_core, arms.collect(), span)
            }
        };
        let into = refused.head().unwrap_or_default().to_string();
        let def = FunctionDef {
            receiver: None,
            name: ident(&into, span),
            generic_params: vec![],
            params: params(vec![plain(&core::name(name), vec![], span)], span),
            return_ty: gives,
            body: block(vec![body], span),
            extern_wasm: None,
            anonymous: true,
            span,
        };
        self.carried
            .borrow_mut()
            .insert((name.to_string(), into), def);
    }

    pub fn core_ty(&self, ty: &Ty, span: Span) -> TypeExpr {
        typed(ty, span, &|refusals| self.refused(refusals))
    }

    /// Whether a law of `p` says more than an answer: `Reversed(Reversed(List)) = List`.
    pub fn has_properties(&self, p: &Passage) -> bool {
        p.laws.iter().any(|law| self.is_property(p, law))
    }

    fn is_property(&self, p: &Passage, law: &Law) -> bool {
        match &law.left.kind {
            _ if law.acts => false,
            Kind::Name(_) | Kind::Int(_) => false,
            Kind::Text(_) => false,
            Kind::Of(name, _) => law.right.is_some() || !self.refuses(p, name),
            _ => true,
        }
    }

    /// Whether `p` tells a list by its beginning, then by itself: the
    /// solver gathers one in place.
    fn gathers(&self, p: &Passage) -> bool {
        let is_told = |law: &Law| {
            let mut itself = false;
            law.right.iter().for_each(|right| {
                right.each(&mut |node| {
                    if let Kind::Then(items) = &node.kind {
                        itself |= matches!(&items[items.len() - 1].kind,
                            Kind::Of(name, _) if Some(&name[..]) == p.gives());
                    }
                });
            });
            itself
        };
        p.laws.iter().any(is_told) && self.env.item(&ty(&p.answers[0])).is_some()
    }

    fn refuses(&self, p: &Passage, name: &str) -> bool {
        p.answers.iter().any(|a| a.head() == Some(name))
    }

    /// What the passage `p` refuses, whatever its header says.
    pub fn refusals(&self, p: &Passage) -> Result<Vec<Ty>> {
        *self.refused.borrow_mut() = Some(vec![]);
        let p = self.tabled(p, &State::of(p).scope());
        let done = self.passage(&p, (false, false), &mut vec![]);
        let refused = self.refused.take().unwrap_or_default();
        done.map(|()| refused)
    }

    fn passage(
        &self,
        p: &Passage,
        (told, solved): (bool, bool),
        out: &mut Vec<ast::Item>,
    ) -> Result<()> {
        self.touching.borrow_mut().clear();
        p.answers[1..].iter().for_each(|a| self.mint_case(a));
        *self.header.borrow_mut() = self.goal(p);
        let name = p.gives().unwrap_or("Run").to_string();
        *self.gives.borrow_mut() = name.clone();
        let made = self.env.chain(&named(&name));
        let tells = matches!(inputs(p), [one] if made[1..].contains(&ty(one)));
        self.tells.set(tells);
        let ordered = is_ordered(p);
        let way = match ordered || self.operations.contains(&name) {
            true => Way::Operation,
            false => Way::Constructor,
        };
        let mut def = self.header(p, way, &name)?;
        if let Some(value) = binding(p) {
            if let Some((_, method)) = method(value) {
                let own = if method == "new" { &name } else { method };
                let fields: Vec<_> = { inputs(p).iter() }
                    .map(|input| self.core_ty(&ty(input), p.span))
                    .collect();
                let body = TypeExpr::Function {
                    generic_params: vec![],
                    params: match fields.len() {
                        0 | 1 => fields,
                        _ => vec![TypeExpr::Product {
                            fields,
                            span: p.span,
                        }],
                    },
                    return_ty: Box::new(def.return_ty),
                    span: p.span,
                };
                out.push(ast::Item::TypeDef(TypeDef {
                    name: ident(own, p.span),
                    generic_params: vec![],
                    body,
                    function: method != "new",
                    span: p.span,
                }));
                return Ok(());
            }
            def.body.exprs = vec![Expr::StringLit {
                value: value.to_string(),
                span: p.span,
            }];
            out.push(ast::Item::Function(def));
            return Ok(());
        }
        // A law speaks of any `Agenda(S & T)`: one of an `Agenda(Int & Int)`
        // alone is computed.
        let is_one = |input: &Node| match ty(input) {
            Ty::Named(_, of) => !of.is_empty() && !of.iter().all(|t| t.head().is_some_and(is_any)),
            _ => false,
        };
        // What a type is asked is asked by the solver.
        let known = self.env.known(&name);
        let is_asked = tells && known.ty.as_ref().is_some_and(|t| t.cond.is_some());
        let solved = solved && (told || is_asked) && !inputs(p).iter().any(is_one);
        let as_laws = p.world.is_empty()
            && (self.has_properties(p)
                || self.gathers(p)
                || solved && p.laws.iter().all(|l| !l.acts));
        if as_laws {
            out.push(ast::Item::Function(def));
            self.in_law.set(true);
            let done = self.equations(p, &name, out);
            self.in_law.set(false);
            return done;
        }
        if !p.laws.is_empty() || p.answers[0].kind == Kind::Int(0) {
            let st = State::of(p);
            let laws = p.laws.iter().map(|law| Cased::new(self, p, law));
            let laws = laws.collect::<Result<Vec<_>>>()?;
            self.climbed.set(None);
            self.unasked.take();
            def.body.exprs = self.decide(laws.clone(), &st, &self.goal(p))?;
            let fails = p.answers.iter().any(|a| a.kind == Kind::Int(1));
            if let (Kind::Int(0), false, Some(span)) =
                (&p.answers[0].kind, fails, self.climbed.get())
            {
                let message = "this may be refused, and the program then ends with 1: the header says `Run -> 0 | 1`";
                return wrong(message.to_string(), span);
            }
            if let Some(error) = self.unasked.take() {
                return Err(error);
            }
            self.unsaid(p, &laws, &def.body.exprs, &st)?;
        }
        out.push(ast::Item::Function(def));
        Ok(())
    }

    /// A refusal climbs by itself: a line that only says so says nothing.
    fn unsaid(&self, p: &Passage, laws: &[Cased], body: &[Expr], st: &State) -> Result<()> {
        for (at, law) in p.laws.iter().enumerate() {
            let is_refusal = |name| p.answers[1..].iter().any(|a| a.head() == Some(name));
            let itself = printer::line(&law.left);
            let is_another = |right| printer::line(right) != itself;
            if law.right.as_ref().is_some_and(is_another)
                || law.when.is_none()
                || !law.left.head().is_some_and(is_refusal)
            {
                continue;
            }
            let mut others = laws.to_vec();
            others.remove(at);
            let without = self.decide(others, st, &self.goal(p));
            if without.is_ok_and(|without| bare_body(&without) == bare_body(body)) {
                return wrong(
                    format!("`{itself}` climbs by itself: this line is not written"),
                    law.span,
                );
            }
        }
        Ok(())
    }

    /// A line that touches the world starts with `!`, and no other does.
    fn marked(&self, law: &Law) -> Result<()> {
        let touching = self.touching.borrow();
        let mut touches = matches!(law.left.kind, Kind::New(_));
        for side in [Some(&law.left), law.right.as_ref(), law.when.as_ref()] {
            let mut see = |n: &Node| touches |= touching.contains(n);
            side.into_iter().for_each(|side| side.each(&mut see));
        }
        match (touches, law.acts) {
            (true, false) => wrong(
                "this line touches the world: it starts with `!`".to_string(),
                law.span,
            ),
            // `! Written(…)` is done for its own sake.
            (false, true) if law.right.is_some() || matches!(law.left.kind, Kind::Name(_)) => {
                wrong(
                    "this line touches nothing of the world: it does not start with `!`"
                        .to_string(),
                    law.span,
                )
            }
            _ => Ok(()),
        }
    }

    fn header(&self, p: &Passage, way: Way, name: &str) -> Result<FunctionDef> {
        let span = p.span;
        let inputs: Vec<Ty> = inputs(p).iter().map(ty).collect();
        let entry = p.answers[0].kind == Kind::Int(0);
        let given = match entry {
            true => vec![],
            // What a message changes comes first; the host has its own order.
            false => match { self.message(p).filter(|_| binding(p).is_none()) }
                .map(|at| 1 - at)
                .or_else(|| self.leading(p))
            {
                Some(first) => {
                    let mut inputs = inputs;
                    inputs[..=first].rotate_right(1);
                    inputs
                }
                None => numbered_last(inputs, p),
            },
        };
        let mut fields = match self.core_ty(&Ty::And(given), span) {
            TypeExpr::Product { fields, .. } => fields,
            _ => vec![],
        };
        let world = p.world.iter().map(|w| self.core_ty(&ty(w), span));
        match binding(p).is_some() {
            true => fields.splice(..0, world).for_each(drop),
            false => fields.extend(world),
        }
        let mut answers: Vec<Ty> = match answer(&p.answers) {
            Ty::Or(answers) => answers,
            one => vec![one],
        };
        let operation = way == Way::Operation;
        if operation && name != "Order" {
            answers[0] = self.env.body(&answers[0]).unwrap_or(answers[0].clone());
        }
        let return_ty = match (entry, answers.len()) {
            (true, _) => plain("Run", vec![], span),
            (_, 1) => self.core_ty(&answers[0], span),
            _ => self.core_ty(&Ty::Or(answers), span),
        };
        let letters = letters(p).into_iter().map(|l| {
            let bound = p.bounds.iter().find(
                |b| matches!(&b.kind, Kind::Of(_, of) if of.iter().any(|x| x.head() == Some(&l))),
            );
            let bound = bound.and_then(|b| b.head()).map(|b| {
                let name = ast::lowercased(&operation_name(b));
                plain(&name, vec![], span)
            });
            letter(&l, bound, span)
        });
        let own = match operation {
            true => ast::lowercased(&operation_name(name)),
            false => core::name(name),
        };
        Ok(FunctionDef {
            receiver: None,
            name: ident(&own, span),
            generic_params: letters.collect(),
            params: params(fields, span),
            return_ty,
            body: block(vec![], span),
            extern_wasm: None,
            anonymous: !operation,
            span,
        })
    }

    /// The answers of a passage; for an operation, what its name is for.
    fn goal(&self, p: &Passage) -> Vec<Ty> {
        let mut goal = goal(p);
        if let Some(is) = self.env.done(p) {
            goal[0] = is;
        }
        goal
    }

    /// The laws of a passage whose body the solver finds.
    fn equations(&self, p: &Passage, name: &str, out: &mut Vec<ast::Item>) -> Result<()> {
        let given = State::of(p);
        let any = State::any();
        let named = inputs(p).iter().filter_map(|input| {
            let name = Node::name(input.head()?, input.span);
            Some(match input.kind {
                Kind::Nth(_, n) => Node::new(Kind::Nth(Box::new(name), n), input.span),
                _ => name,
            })
        });
        let subject = Node::new(Kind::Of(name.to_string(), named.collect()), p.span);
        // Laws that say one thing in several cases are one equation.
        let mut told: Vec<(Node, Vec<&Law>)> = Vec::new();
        for law in &p.laws {
            let left = match self.is_property(p, law) {
                true => law.left.clone(),
                false => subject.clone(),
            };
            match told.iter_mut().find(|(l, _)| *l == left) {
                Some((_, laws)) => laws.push(law),
                None => told.push((left, vec![law])),
            }
        }
        for (left, laws) in told {
            let span = laws[0].span;
            let property = self.is_property(p, laws[0]);
            self.in_property.set(property);
            if let ([law], true) = (&laws[..], property) {
                if law.right.is_none() && law.when.is_none() {
                    let (l, r) = self.stated(&law.left, &any)?;
                    out.push(ast::Item::Function(ast::equation(l, r, span, span)));
                    continue;
                }
            }
            let st = if property { any.clone() } else { given.clone() };
            let (l, from) = match (property, &left.kind) {
                (true, Kind::Of(of, args)) if of == name => self.answered(of, args, span, &st)?,
                (true, _) => self.value(&left, &st)?,
                (false, _) => (self.value(&left, &st)?.0, answer(&p.answers)),
            };
            let goal = match property {
                true => match from {
                    Ty::Or(answers) => answers,
                    one => vec![one],
                },
                false => self.goal(p),
            };
            let goal: Vec<Ty> = goal.iter().map(loose).collect();
            let of_text = matches!(&l, Expr::MethodCall { receiver, .. }
                if matches!(**receiver, Expr::FormatLit { .. }));
            let said = laws[0].right.clone().filter(|_| laws.len() == 1);
            let laws = laws.into_iter().map(|law| match property {
                true => Cased::said(law),
                false => Cased::new(self, p, law),
            });
            let mut body = self.decide(laws.collect::<Result<_>>()?, &st, &goal)?;
            let mut right = body.pop().expect("a law says something");
            // What is read piece by piece is written piece by piece.
            if let (true, true, Some(said)) = (of_text, property, said) {
                let from = self.env.infer(&said, &st.scope());
                right = match said.kind {
                    Kind::Text(_) => in_pieces(right),
                    Kind::Of(..) if goal.len() == 1 && !self.is_a(&from, &goal[0]) => {
                        self.coerce(right, &from, &goal[0], span)
                    }
                    _ => right,
                };
            }
            // What a fact is called says nothing to the solver.
            if self.env.root(&goal[0]).head() == Some("Bool") {
                right = match right {
                    Expr::MethodCall {
                        receiver,
                        method,
                        args,
                        ..
                    } if args.is_empty() && method.name == core::name(name) => *receiver,
                    right => right,
                };
            }
            out.push(ast::Item::Function(ast::equation(l, right, span, span)));
        }
        self.in_property.set(false);
        Ok(())
    }

    /// A fact and what it is: `A != B` as `A = B` is false.
    fn stated(&self, fact: &Node, st: &State) -> Result<(Expr, Expr)> {
        let mut fact = fact.clone();
        let mut is = "True";
        if let Kind::Compare(_, signs) = &mut fact.kind {
            if signs[..] == [Sign::NotEqual] {
                *signs = vec![Sign::Equal];
                is = "False";
            }
        }
        let is = make(is, vec![], fact.span);
        Ok((self.fact(&fact, st)?, is))
    }

    /// What a type's values all satisfy, as laws.
    fn holds(&self, cond: &Node, out: &mut Vec<ast::Item>) -> Result<()> {
        let conds = match &cond.kind {
            Kind::And(conds) => &conds[..],
            _ => std::slice::from_ref(cond),
        };
        // `0 <= X <= 9` is two facts of X.
        let facts = conds.iter().flat_map(|cond| match &cond.kind {
            Kind::Compare(sides, signs) => {
                let pairs = sides.windows(2).zip(signs);
                let pairs = pairs.map(|(pair, sign)| {
                    let (a, b) = (pair[0].clone(), pair[1].clone());
                    let of = match matches!(b.kind, Kind::Name(_)) {
                        true => Kind::Compare(vec![b, a], vec![sign.turned()]),
                        false => Kind::Compare(vec![a, b], vec![*sign]),
                    };
                    Node::new(of, cond.span)
                });
                pairs.collect()
            }
            _ => vec![cond.clone()],
        });
        for cond in facts {
            let (fact, is) = self.stated(&cond, &State::any())?;
            let law = ast::equation(fact, is, cond.span, cond.span);
            out.push(ast::Item::Function(law));
        }
        Ok(())
    }

    /// The parts of a `want`, given without its name.
    pub fn made(&self, node: &Node, want: &Ty, st: &State) -> Result<Option<Expr>> {
        let (Kind::And(parts), Some(name)) = (&node.kind, want.head()) else {
            return Ok(None);
        };
        if self.env.known(name).ty.is_none() || parts.iter().all(|p| self.is_fact(p, st)) {
            return Ok(None);
        }
        Ok(Some(self.call(name, parts, node.span, st)?.0))
    }

    /// `node` as a value of the type `want`.
    pub fn given(&self, node: &Node, want: &Ty, st: &State) -> Result<Expr> {
        if let Some(value) = self.made(node, want, st)? {
            return Ok(value);
        }
        let (value, from) = self.valued(node, want, st)?;
        self.has_unit(&from, want, node.span)?;
        Ok(self.coerce(value, &from, want, node.span))
    }

    /// A value of type `from` where a `want` is expected.
    pub fn coerce(&self, value: Expr, from: &Ty, want: &Ty, span: Span) -> Expr {
        let (given, wanted) = (self.climbing_to(from, want), self.env.may(want));
        match (given, wanted) {
            (_, None) if *want == Ty::Unknown || from == want => value,
            (Some(answers), None) => {
                let value = self.climbing(value, &answers, span);
                self.coerce(value, &answers[0], want, span)
            }
            (None, None) => {
                let (value, from) = self.items_as(value, from, want, span);
                let from = &from;
                let fit = self.env.fit(from, want, &mut Default::default());
                if let (Some((_, Fit::Called)), Some(name)) = (fit, want.head()) {
                    self.ask(&value, Some(from), name, span);
                }
                match (fit, want.head()) {
                    // A passage from that very type is what is being told.
                    (Some((_, Fit::Called)), Some(name))
                        if !self.is_written(&value) && self.answers_itself(name, from) =>
                    {
                        let parts = self.env.parts(from);
                        if !parts.is_empty() {
                            // By its parts: the thing itself would be told again.
                            let names = parts.iter().filter_map(Ty::head).map(core::name);
                            let parts = names.map(|name| part(value.clone(), &name, span));
                            return make(&core::name(name), parts.collect(), span);
                        }
                        match &value {
                            // A list put together goes by no name yet.
                            Expr::MethodCall { method, .. }
                                if matches!(&method.name[..], "append" | "joined") =>
                            {
                                value
                            }
                            _ => self.relabel(self.bared(value, from, span), name, span),
                        }
                    }
                    // A text in a law is the value itself, and a passage by
                    // the name would answer instead of naming it.
                    (Some((_, Fit::Called)), Some(name))
                        if !matches!(value, Expr::Lambda { .. })
                            && !self.is_written(&value)
                            && !self.answers_from(name, from) =>
                    {
                        self.relabel(value, name, span)
                    }
                    // A passage takes what it goes by, whose name is left out.
                    (Some((_, Fit::Called)), Some(_)) if !self.in_law.get() => {
                        let root = self.env.root(from);
                        let is_named = |name| !is_primitive(name) && self.env.is_type(name);
                        let core = from.head().map(core::name);
                        let is_aside =
                            matches!(&value, Expr::Ident(i) if Some(&i.name) != core.as_ref());
                        let named = is_aside || from.head().is_some_and(is_named);
                        match root.head().filter(|_| named) {
                            Some(root) if is_primitive(root) => {
                                part(value, &core::name(root), span)
                            }
                            _ => value,
                        }
                    }
                    (Some((_, Fit::Whole)), Some(_)) if self.is_case(from, want) => {
                        self.chosen(value, from, want, span)
                    }
                    _ => value,
                }
            }
            (Some(given), Some(wanted)) => {
                if self.is_as_is(&given, &wanted) {
                    return self.renamed_as(value, from, want, span);
                }
                let climbed = climbing(value, span);
                self.coerce(climbed, &given[0], want, span)
            }
            (None, Some(wanted)) => {
                let fits = |w: &Ty| self.env.fit(from, w, &mut Default::default()).is_some();
                let side = { wanted.iter() }
                    .position(|w| w == from)
                    .or_else(|| wanted.iter().position(|w| self.is_a(from, w)))
                    .or_else(|| wanted.iter().position(fits))
                    .unwrap_or(0);
                let value = match side {
                    0 => self.coerce(value, from, &wanted[0], span),
                    _ => value,
                };
                let value = self.wrapped(value, &wanted, side, span);
                self.renamed_as(value, from, want, span)
            }
        }
    }

    /// The answers of a `from` that may be refused or missing, which climbs
    /// where a `want` is expected, unless it is a case of it by its name.
    pub fn climbing_to(&self, from: &Ty, want: &Ty) -> Option<Vec<Ty>> {
        let wanted = self.env.may(want).unwrap_or_else(|| vec![want.clone()]);
        let is_choice = |of: &Ty| matches!(self.env.root(of), Ty::Choice(_));
        let is_case = |of: &Ty| is_choice(of) && self.is_a(from, of);
        let is_named = from.head().is_some_and(|name| self.env.is_type(name));
        let answers = self.env.may(from)?;
        (!is_named || !wanted.iter().any(is_case)).then_some(answers)
    }

    /// Whether what a passage answers is, side by side, what is expected.
    pub fn is_as_is(&self, answers: &[Ty], wanted: &[Ty]) -> bool {
        let is_optional = |of: &Ty| self.env.may(of).is_some();
        let is_one = |(a, b)| self.is_a(a, b) && is_optional(a) == is_optional(b);
        answers.len() == wanted.len() && answers.iter().zip(wanted).all(is_one)
    }

    /// What may be missing, by the name `want` has for it.
    fn renamed_as(&self, value: Expr, from: &Ty, want: &Ty, span: Span) -> Expr {
        match want.head() {
            None | Some("Option" | "Result") => value,
            Some(name) if from.head() == Some(name) => value,
            Some(name) => self.relabel(value, name, span),
        }
    }

    /// Whether a passage answers a `name` from a `from` as it is.
    fn answers_from(&self, name: &str, from: &Ty) -> bool {
        let taken = self.env.taken(name, std::slice::from_ref(from));
        taken.is_some_and(|t| t.fills[0].1 != Fit::Called)
    }

    /// Whether a `from` is both a case of `want` and a name for one.
    fn names_choice(&self, from: &Ty, want: &Ty) -> bool {
        let Ty::Choice(cases) = self.env.root(want) else {
            return false;
        };
        !self.in_law.get()
            && from.head() != want.head()
            && cases.iter().any(|case| case.head() == from.head())
            && self.env.chain(from).iter().any(|t| t.head() == want.head())
    }

    /// Whether a passage goes from the very type `from` to a `name`.
    fn answers_itself(&self, name: &str, from: &Ty) -> bool {
        let known = self.env.known(name);
        let mut takes = known.passages.iter().map(inputs);
        from.head().is_some_and(|h| !is_primitive(h))
            && takes.any(|i| matches!(i, [one] if ty(one) == *from))
    }

    /// A case as the choice it is one of: `Circle(2)` where a `Shape` goes.
    fn chosen(&self, value: Expr, from: &Ty, want: &Ty, span: Span) -> Expr {
        let (value, from) = self.items_as(value, from, want, span);
        let from = &from;
        // A name of the thing asked for: the thing it names.
        let is_named = from != want && self.env.chain(from).contains(want);
        if let (Ty::And(_), Some(name), true) = (self.env.root(want), want.head(), is_named) {
            return self.part(value, from, name, span);
        }
        // A case of a choice that is itself a case: one, then the other.
        if let Some(between) = self.between(from, want) {
            let mut value = self.chosen(value, from, &between, span);
            // The case is the one the choice names, where it is declared.
            let choice = self.env.known(want.head().unwrap_or_default());
            if let (Expr::MethodCall { method, .. }, Some(choice)) = (&mut value, &choice.ty) {
                method.span.file = choice.span.file;
            }
            return self.chosen(value, &between, want, span);
        }
        let names = self.env.chain(want);
        let mut names: Vec<&str> = names.iter().filter_map(Ty::head).collect();
        if !self.is_case(from, want) {
            names.truncate(1);
        }
        if let Some(name) = want.head() {
            self.ask(&value, Some(from), name, span);
        }
        // `Final = Step`: the name of what a Step gives would ask for it.
        let asks = |at: usize| at > 0 && self.answers_itself(names[at - 1], &named(names[at]));
        let from = (1..names.len()).rev().find(|at| asks(*at)).unwrap_or(0);
        let name = |value, name: &&str| self.relabel(value, name, span);
        names[from..].iter().rev().fold(value, name)
    }

    /// The case of `want` that a `from`, which is none of them by its name,
    /// is a name for or a case of.
    fn between(&self, from: &Ty, want: &Ty) -> Option<Ty> {
        let Ty::Choice(cases) = self.env.root(want) else {
            return None;
        };
        let names = self.env.chain(from);
        let is_case = |name: &Ty| cases.iter().any(|case| case.head() == name.head());
        if self.in_law.get() || is_case(from) || names.contains(want) {
            return None;
        }
        let is_choice = |case: &Ty| matches!(self.env.root(case), Ty::Choice(_));
        let named = names.iter().find(|name| is_case(name));
        let of = || { cases.iter() }.find(|case| is_choice(case) && self.is_a(from, case));
        named.or_else(of).cloned()
    }

    /// Whether a `from` is one of the cases of `want`, and not yet a `want`.
    pub fn is_case(&self, from: &Ty, want: &Ty) -> bool {
        let Ty::Choice(cases) = self.env.root(want) else {
            return false;
        };
        let same = |of: &[Ty]| of.iter().map(Ty::head).eq(cases.iter().map(Ty::head));
        let is_one = cases.iter().any(|case| case.head() == from.head());
        let is_named = matches!(self.env.root(from), Ty::Choice(of) if same(&of));
        !self.in_law.get() && (is_one || !is_named)
    }

    /// `node` where a `want` is expected, which tells the type of its items.
    pub fn valued(&self, node: &Node, want: &Ty, st: &State) -> Result<(Expr, Ty)> {
        let item = self.env.item(want);
        let item = item.filter(|item| !item.head().is_none_or(is_any));
        match (&node.kind, item) {
            // `Key(Item)` from the name of an Item: the Item itself.
            (Kind::Called(name, of), _) if !self.in_law.get() && Some(&name[..]) == want.head() => {
                let (value, is) = (self.called(of, want, node.span, st)?, want.clone());
                let from = self.env.infer(of, &st.scope());
                let body = self.env.body(want).unwrap_or(Ty::Unknown);
                let is_named =
                    |ty: &Ty, body: &str| self.env.chain(ty).iter().any(|t| t.head() == Some(body));
                let is_generic = matches!(want, Ty::Named(_, args) if !args.is_empty());
                match (body.head(), from.head(), value) {
                    (
                        Some(body),
                        Some(from),
                        Expr::MethodCall {
                            receiver,
                            method,
                            args,
                            ..
                        },
                    ) if is_generic
                        && from != body
                        && !is_any(body)
                        && is_named(&named(from), body) =>
                    {
                        let of = self.part(*receiver, &named(from), body, node.span);
                        Ok((pipe(of, &method.name, args, node.span), is))
                    }
                    (.., value) => Ok((value, is)),
                }
            }
            (Kind::Then(items), Some(_)) => {
                let (value, from) = self.then(items, Some(want), node.span, st)?;
                self.same_items(&from, want, node.span)?;
                Ok((value, from))
            }
            (Kind::Of(name, one), Some(item)) if name == "List" && one.len() == 1 => {
                let of = self.env.infer(&one[0], &st.scope());
                // A list can be an item: a case of a choice that holds one.
                let is_item = self.is_a(&of, &item) && !self.is_a(&of, want);
                match is_item || self.env.item(&of).is_none() {
                    true if self.env.taken(name, &[of]).is_none() => {
                        self.then(one, Some(want), node.span, st)
                    }
                    _ => self.value(node, st),
                }
            }
            // A list that holds refusals keeps them.
            (Kind::Of(name, two), None) if name == "List" && two.len() == 2 => {
                let item = self.env.item(want).filter(|of| self.env.may(of).is_some());
                match (item, self.through(two, node.span, st)?) {
                    (Some(item), Some((each, to))) if self.is_a(&to, &item) => {
                        Ok((each, list(item)))
                    }
                    _ => self.value(node, st),
                }
            }
            (Kind::Of(name, one), None) if one.len() == 1 && self.env.item(want).is_some() => {
                let item = self.env.item(want).unwrap_or(Ty::Unknown);
                let of = self.env.infer(&one[0], &st.scope());
                let of = self.env.each(name, of.asked());
                let answers = |of: &Ty| self.env.of(name, std::slice::from_ref(of), &st.scope());
                let is_same =
                    |of: &Ty| self.env.may(&item).is_some() && self.is_a(&answers(of), &item);
                match of.filter(is_same) {
                    Some(of) => self.each(name, &one[0], &of, list(item), node.span, st),
                    None => self.value(node, st),
                }
            }
            _ => self.value(node, st),
        }
    }

    /// A list goes where the list of what it holds is asked for.
    pub fn same_items(&self, from: &Ty, want: &Ty, span: Span) -> Result<()> {
        let env = self.env;
        let (Some(is), Some(asked)) = (env.item(from.asked()), env.item(want.asked())) else {
            return Ok(());
        };
        // `Cross then Naught` is a list of what both are cases of.
        let fits = |a, b| env.fit(a, b, &mut Default::default()).is_some();
        // An item missing or refused climbs out of no list.
        let climbs = env.may(&is).is_some() && env.may(&asked).is_none();
        let fits = !climbs && (fits(&is, &asked) || fits(&asked, &is));
        if fits || self.in_law.get() {
            return Ok(());
        }
        let (is, asked) = (spelled(&is), spelled(&asked));
        wrong(
            format!("a list of `{asked}` is asked for here, and this is one of `{is}`"),
            span,
        )
    }

    /// Whether `value` is a text that a law writes.
    fn is_written(&self, value: &Expr) -> bool {
        self.in_law.get() && matches!(value, Expr::StringLit { .. } | Expr::FormatLit { .. })
    }

    /// A list of a case, given for a list of the choice: each is the choice.
    fn items_as(&self, value: Expr, from: &Ty, want: &Ty, span: Span) -> (Expr, Ty) {
        let is_one = |is: &Ty, asked: &Ty| {
            is.head().is_some() && is != asked && self.is_a(is, asked) && self.is_case(is, asked)
        };
        match (self.env.item(from), self.env.item(want)) {
            (Some(is), Some(asked)) if is_one(&is, &asked) => {
                let one = var(&core::name(is.head().unwrap_or_default()), span);
                let lambda = Expr::Lambda {
                    params: params(vec![self.core_ty(&is, span)], span),
                    return_ty: self.core_ty(&asked, span),
                    body: block(vec![self.coerce(one, &is, &asked, span)], span),
                    span,
                };
                (pipe(value, "List", vec![lambda], span), list(asked))
            }
            _ => (value, from.clone()),
        }
    }

    /// Whether a `from` is a `to` as it stands.
    pub fn is_a(&self, from: &Ty, to: &Ty) -> bool {
        let fit = self.env.fit(from, to, &mut Default::default());
        matches!(fit, Some((_, Fit::Whole)))
    }

    /// The answer `side` of several, told as the core does.
    pub fn wrapped(&self, value: Expr, answers: &[Ty], side: usize, span: Span) -> Expr {
        let (_, missing, refusals) = sides(answers);
        if side > 0 && answers[side] != Ty::Nothing {
            let value = self.refusing(value, &answers[side], &refusals, span);
            return pipe(value, "Err", vec![], span);
        }
        let mut out = match (side, missing) {
            (0, true) => pipe(value, "Some", vec![], span),
            (0, false) => value,
            _ => make("None", vec![], span),
        };
        if !refusals.is_empty() {
            let nothing = matches!(&out, Expr::Ident(i) if i.name == "Unit");
            out = match nothing {
                true => make("Ok", vec![], span),
                false => pipe(out, "Ok", vec![], span),
            };
        }
        out
    }

    /// Say so where `value` is called a `name` whose condition it does not
    /// satisfy, or that a passage would ask.
    pub fn ask(&self, value: &Expr, from: Option<&Ty>, name: &str, span: Span) {
        if self.in_law.get() || self.unasked.borrow().is_some() {
            return;
        }
        for of in self.env.chain(&named(name)) {
            let Some(of) = of.head() else { continue };
            let known = self.env.known(of);
            let cond = known.ty.as_ref().and_then(|t| t.cond.as_ref());
            // Without a condition, only a passage that may refuse asks.
            let is_asked = |from| {
                let chain = self.env.chain(from);
                !chain.contains(&named(of)) && self.asks(of, 2, |one| chain.contains(one))
            };
            if cond.is_none() && !from.is_some_and(is_asked) {
                continue;
            }
            let message = match literal(value).zip(cond) {
                Some((is, cond)) => match satisfied(cond, of, &is) {
                    Some(true) => continue,
                    Some(false) => {
                        let cond = printer::line(cond);
                        format!("`{}` is no `{of}`: `{cond}`", printer::line(&is))
                    }
                    None if !self.asks(of, 1, |_| true) => continue,
                    None => format!("whether this is a `{of}` is asked: write `{of}(…)`"),
                },
                // Its own passage has asked, or there is none to ask.
                None if self.gives.borrow()[..] == *of && (cond.is_none() || self.tells.get())
                    || !self.asks(of, 1, |_| true) =>
                {
                    continue
                }
                None => format!("whether this is a `{of}` is asked: write `{of}(…)`"),
            };
            *self.unasked.borrow_mut() = Some(CanonError::CheckError { message, span });
            return;
        }
    }

    /// Whether a passage of `answers` or more gives a `name` from what it is
    /// made of, where that `is` what is given.
    fn asks(&self, name: &str, answers: usize, is: impl Fn(&Ty) -> bool) -> bool {
        let made = self.env.chain(&named(name));
        let known = self.env.known(name);
        known.passages.iter().any(|p| {
            let [one] = inputs(p) else { return false };
            p.answers.len() >= answers && made[1..].contains(&ty(one)) && is(&ty(one))
        })
    }

    /// `value` as a `name`.
    pub fn relabel(&self, value: Expr, name: &str, span: Span) -> Expr {
        self.ask(&value, None, name, span);
        let name = core::name(name);
        match value {
            Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {
                make(&name, vec![value], span)
            }
            value => pipe(value, &name, vec![], span),
        }
    }

    /// An expression, and its type.
    pub fn value(&self, node: &Node, st: &State) -> Result<(Expr, Ty)> {
        let span = node.span;
        if let Some((_, value, ty)) = st.told.iter().rev().find(|(of, ..)| of == node) {
            return Ok((value.clone(), ty.clone()));
        }
        let is = self.env.infer(node, &st.scope());
        let value = match &node.kind {
            Kind::Name(name) if name == "Nothing" => var("Unit", span),
            Kind::Name(name) => return self.name(name, node, st),
            Kind::Nth(of, n) => {
                let base = match (&of.kind, of.head()) {
                    (Kind::Name(name), _) => st.value(name, span),
                    (Kind::Of(_, args), _) if args.len() == 1 => self.main(&args[0], st)?.0,
                    _ => return wrong("only a name is numbered".into(), span),
                };
                part(base, &n.to_string(), span)
            }
            Kind::Of(name, args) => return self.call(name, args, span, st),
            Kind::Empty(of) => match &of.kind {
                Kind::Of(name, args) => Expr::Constructor {
                    name: ident(&core::name(name), span),
                    type_args: args.iter().map(|a| self.core_ty(&ty(a), span)).collect(),
                    args: vec![],
                    span,
                },
                _ => return wrong("only a type is empty".into(), span),
            },
            Kind::Int(_) | Kind::Measure(..) => self.literal(node)?,
            Kind::Float(value) => float(*value, span),
            Kind::Text(pieces) => match &pieces[..] {
                // Any two texts, one after the other.
                pieces
                    if self.in_law.get()
                        && pieces.len() > 1
                        && pieces.iter().all(|p| self.is_any_text(p, st)) =>
                {
                    let mut whole: Option<Expr> = None;
                    for piece in pieces {
                        let Piece::Hole(node) = piece else { continue };
                        let value = self.main(node, st)?.0;
                        whole = Some(match whole {
                            Some(whole) => pipe(whole, "joined", vec![value], span),
                            None => value,
                        });
                    }
                    whole.expect("a text has a piece")
                }
                pieces => filled(Expr::FormatLit {
                    parts: self.pieces(pieces, |of| self.hole(of, st))?,
                    span,
                }),
            },
            Kind::Json(pieces) => filled(Expr::JsonLit {
                parts: self.pieces(pieces, |of| self.written(of, st))?,
                span,
            }),
            Kind::Html(pieces) => filled(Expr::HtmlLit {
                parts: self.pieces(pieces, |of| self.hole(of, st))?,
                span,
            }),
            Kind::Called(name, value) => self.called(value, &named(name), span, st)?,
            Kind::And(items) if items.iter().all(|i| self.is_fact(i, st)) => {
                return Ok((self.fact(node, st)?, named("Bool")))
            }
            Kind::And(items) => Expr::ProductValue {
                fields: items
                    .iter()
                    .map(|i| Ok(self.main(i, st)?.0))
                    .collect::<Result<_>>()?,
                span,
            },
            Kind::Then(items) => return self.then(items, None, span, st),
            Kind::Math(..) => return self.math(node, st),
            // `IsKnown = (Contains(…) = True)`: what is so keeps its name.
            Kind::Compare(sides, signs)
                if signs[..] == [Sign::Equal]
                    && sides[1].head() == Some("True")
                    && !self.in_law.get()
                    && self.is_fact(&sides[0], st) =>
            {
                let of = self.env.infer(&sides[0], &st.scope());
                let of = self.env.may(&of).map_or(of, |answers| answers[0].clone());
                return Ok((self.fact(node, st)?, of));
            }
            Kind::Compare(..) | Kind::Or(_) => return Ok((self.fact(node, st)?, named("Bool"))),
            Kind::Passage(p) => {
                let mut inner = st.clone();
                inner.enter(p);
                let laws = p.laws.iter().map(|law| Cased::new(self, p, law));
                let laws = laws.collect::<Result<_>>()?;
                let return_ty = self.core_ty(&answer(&p.answers), span);
                let climbed = self.climbed.get();
                let body = self.decide(laws, &inner, &goal(p))?;
                self.climbed.set(climbed);
                let inputs: Vec<Ty> = inputs(p).iter().map(ty).collect();
                let fields = match self.core_ty(&Ty::And(inputs), span) {
                    TypeExpr::Product { fields, .. } => fields,
                    _ => vec![],
                };
                Expr::Lambda {
                    params: params(fields, span),
                    return_ty,
                    body: block(body, span),
                    span,
                }
            }
            Kind::With(..) => {
                let value = printer::line(node);
                return wrong(
                    format!("`{value}` is not a value here: `with` puts a row in a table"),
                    span,
                );
            }
            Kind::Without(..) | Kind::Old(_) | Kind::New(_) | Kind::Arrow(..) => {
                return wrong(
                    format!("`{}` is not a value here", printer::line(node)),
                    span,
                )
            }
        };
        Ok((value, is))
    }

    /// `node` as a `want`, by its name.
    fn called(&self, node: &Node, want: &Ty, span: Span, st: &State) -> Result<Expr> {
        let (mut value, mut from) = self.valued(node, want, st)?;
        self.has_unit(&from, want, node.span)?;
        let may = self.env.may(want).is_some();
        if let (Some(answers), false) = (self.climbing_to(&from, want), may) {
            value = self.climbing(value, &answers, span);
            from = answers[0].clone();
        }
        if self.has_passage(&from, want) {
            return Ok(self.unasked_as(value, &from, want, span));
        }
        // `Map = Fleet`, whose name says what the Map is of.
        let is_generic =
            matches!(want, Ty::Named(name, of) if !of.is_empty() && !is_primitive(name));
        let is_itself = is_generic && self.env.chain(&from).contains(want);
        let is_told = is_itself || self.is_written(&value);
        let as_is = matches!(value, Expr::Lambda { .. }) || is_told;
        // `Big = (Int then Big)`: the core puts together a list.
        let is_list = |ty: &Ty| matches!(ty.head(), Some("List" | "Text"));
        if matches!(node.kind, Kind::Then(_)) && from.head() == want.head() && !is_list(want) {
            return Ok(self.relabel(value, want.head().unwrap_or_default(), span));
        }
        Ok(match as_is || from.head() == want.head() {
            true => value,
            false if may => self.coerce(value, &from, want, span),
            false => self.becoming(value, &from, want, span)?,
        })
    }

    /// Whether a passage answers a `want` from a `from`, both one thing under
    /// two names: `Shout = "hi"` names the text, `Shout("hi")` asks.
    fn has_passage(&self, from: &Ty, want: &Ty) -> bool {
        let (Ty::Named(is, of), Some(name)) = (from, want.head()) else {
            return false;
        };
        let is_same = is != name && of.is_empty() && self.env.root(from) == self.env.root(want);
        let taken = self.env.taken(name, std::slice::from_ref(from));
        !self.in_law.get() && is_same && taken.is_some_and(|taken| taken.answers.len() == 1)
    }

    /// `value`, a `from`, without its name.
    fn bared(&self, value: Expr, from: &Ty, span: Span) -> Expr {
        // A handle has no name but the resource's.
        let is_named = |ty: &&Ty| ty.head().is_some_and(|name| name != "Handle");
        let root = self.env.chain(from).into_iter().rfind(|ty| is_named(&ty));
        let root = root.unwrap_or_else(|| from.clone());
        match root.head().filter(|_| *from != root) {
            Some(root) => self.part(value, from, root, span),
            None => value,
        }
    }

    /// `value`, a `from`, under the name `want`: a passage of its own says
    /// so, from a mark that tells it from the one that asks.
    fn unasked_as(&self, value: Expr, from: &Ty, want: &Ty, span: Span) -> Expr {
        self.mint(NAMELESS, vec![], &named("Int"), span);
        let (is, name) = (spelled(from), spelled(want));
        let inputs = [&named(NAMELESS), from].map(|ty| self.core_ty(ty, span));
        let itself = var(&core::name(&is), span);
        let def = FunctionDef {
            receiver: None,
            name: ident(&core::name(&name), span),
            generic_params: vec![],
            params: params(inputs.to_vec(), span),
            return_ty: self.core_ty(want, span),
            body: block(vec![self.bared(itself, from, span)], span),
            extern_wasm: None,
            anonymous: true,
            span,
        };
        let key = (format!("{NAMELESS} & {is}"), name.clone());
        self.carried.borrow_mut().insert(key, def);
        let mark = Expr::IntLit { value: 0, span };
        let mark = make(NAMELESS, vec![mark], span);
        pipe(mark, &core::name(&name), vec![value], span)
    }

    /// `value` as a `want`, when something can be one.
    fn becoming(&self, value: Expr, from: &Ty, want: &Ty, span: Span) -> Result<Expr> {
        let (is, name) = (self.env.root(want), spelled(want));
        if *from == Ty::Nothing && !matches!(is, Ty::Choice(_) | Ty::Nothing | Ty::Unknown) {
            let message =
                format!("a `{name}` is never missing: this asks for a `{name} | Nothing`");
            return wrong(message, span);
        }
        // From a `Json`, the list is read.
        let one = self.env.item(from).is_none() && !self.is_a(from, &named("Json"));
        let item = self.env.item(want).filter(|item| item.head().is_some());
        if one && item.is_some_and(|item| self.is_a(from, &item)) {
            let message = format!(
                "a `{name}` is a list: one `{}` goes in a `List(…)`",
                spelled(from)
            );
            return wrong(message, span);
        }
        Ok(self.chosen(value, from, want, span))
    }

    /// Whether `piece` stands for a text that nothing more is known of.
    fn is_any_text(&self, piece: &Piece, st: &State) -> bool {
        match piece {
            Piece::Raw(_) => false,
            Piece::Hole(node) => match node.kind {
                Kind::Of(..) => true,
                _ => self.env.infer(node, &st.scope()) == named("Text"),
            },
        }
    }

    pub fn is_fact(&self, node: &Node, st: &State) -> bool {
        let is = self.env.infer(node, &st.scope());
        matches!(is.head(), Some("False" | "True")) || self.env.root(&is).head() == Some("Bool")
    }

    /// A value whose refusals climb.
    pub fn main(&self, node: &Node, st: &State) -> Result<(Expr, Ty)> {
        let (value, from) = self.value(node, st)?;
        match self.env.may(&from) {
            Some(answers) => {
                let value = self.climbing(value, &answers, node.span);
                Ok((value, answers[0].clone()))
            }
            None => Ok((value, from)),
        }
    }

    fn name(&self, name: &str, node: &Node, st: &State) -> Result<(Expr, Ty)> {
        let span = node.span;
        match self.env.said(name, &st.scope()) {
            Said::Bound(ty) => Ok((st.value(name, span), ty)),
            Said::Constant => Ok((make(&core::name(name), vec![], span), named(name))),
            Said::Part(owner, ty) => {
                let is = self.env.infer(&Node::name(&owner, span), &st.scope());
                let of = st.value(&owner, span);
                Ok((self.part(of, &is, name, span), ty))
            }
            Said::Answer(from, _) => {
                let args: Vec<Node> = from.iter().map(|n| Node::name(n, span)).collect();
                self.call(name, &args, span, st)
            }
            Said::Free if st.open => Ok((var(&core::name(name), span), named(name))),
            Said::Free => wrong(
                format!("`{name}` is not known here: nothing the header names has one"),
                span,
            ),
        }
    }

    fn pieces(
        &self,
        pieces: &[Piece],
        hole: impl Fn(&Node) -> Result<Expr>,
    ) -> Result<Vec<LitPart>> {
        let parts = pieces.iter().map(|piece| match piece {
            Piece::Raw(text) => Ok(LitPart::Static(text.clone())),
            Piece::Hole(node) => Ok(LitPart::Interp(Box::new(hole(node)?))),
        });
        parts.collect()
    }

    /// What stands between braces: a price is told with its unit, whatever
    /// its name.
    fn hole(&self, node: &Node, st: &State) -> Result<Expr> {
        let (value, from) = self.main(node, st)?;
        Ok(match self.env.measure(&from) {
            Some(of) if from.head() != Some(&of) => self.relabel(value, &of, node.span),
            _ => value,
        })
    }

    /// What stands between braces in a JSON: what a type says may be missing
    /// is written too, as `null`.
    fn written(&self, node: &Node, st: &State) -> Result<Expr> {
        let is = self.env.infer(node, &st.scope());
        let is_optional = is.head().is_some_and(|name| self.env.is_type(name))
            && matches!(self.env.may(&is).as_deref(), Some([_, Ty::Nothing]));
        match is_optional {
            true => Ok(self.value(node, st)?.0),
            false => self.hole(node, st),
        }
    }

    /// `value` in a list of `want`, whose items all go by that name.
    fn item(&self, value: Expr, from: &Ty, want: &Ty, span: Span) -> Result<Expr> {
        self.same_items(&list(from.clone()), &list(want.clone()), span)?;
        let value = self.coerce(value, from, want, span);
        Ok(match want.head().filter(|name| self.env.is_type(name)) {
            Some(name)
                if from.head() != Some(name)
                    && self.is_a(from, want)
                    && !self.is_case(from, want) =>
            {
                self.relabel(value, name, span)
            }
            _ => value,
        })
    }

    /// `A then B`: texts and lists one after the other, a value on its own
    /// being a list of one, and each item a `want`.
    fn then(
        &self,
        items: &[Node],
        want: Option<&Ty>,
        span: Span,
        st: &State,
    ) -> Result<(Expr, Ty)> {
        let mut values = Vec::new();
        let tys: Vec<Ty> = items
            .iter()
            .map(|i| self.env.infer(i, &st.scope()))
            .collect();
        let is_table = |ty: &Ty| {
            ty.head()
                .is_some_and(|t| tables::table(self.env, t).is_some())
        };
        if want.is_some_and(|want| want.head() != Some("List")) && is_table(&tys[0]) {
            let message = format!(
                "`{}` is a table: a row goes in it by `with`",
                spelled(&tys[0])
            );
            return wrong(message, span);
        }
        let mixed = self.env.mixed(&tys);
        let item = want.and_then(|list| self.env.item(list)).or(mixed);
        // `Line then Line` where a list of lines is asked for.
        let is_one = |from: &Ty| match (want, &item) {
            (Some(list), Some(item)) => self.is_a(from, item) && !self.is_a(from, list),
            _ => false,
        };
        let want = item.as_ref();
        for item in items {
            // `List(X)` among others is an item of its own: a list of lists.
            if let Kind::Of(name, one) = &item.kind {
                let of = one
                    .iter()
                    .map(|one| self.env.infer(one, &st.scope()))
                    .collect::<Vec<_>>();
                let is_one = of.len() == 1 && self.env.item(&of[0]).is_some();
                if name == "List" && is_one && self.env.taken(name, &of).is_none() {
                    let (value, from) = self.main(&one[0], st)?;
                    let is = want.unwrap_or(&from);
                    let value = self.item(value, &from, is, item.span)?;
                    values.push((value, is.clone(), true));
                    continue;
                }
            }
            values.push(match want {
                Some(want) if self.env.may(want).is_some() => {
                    let (value, from) = self.value(item, st)?;
                    let value = self.coerce(value, &from, want, item.span);
                    (value, want.clone(), false)
                }
                want => {
                    let (value, from) = self.main(item, st)?;
                    let is_one = is_one(&from);
                    match want.filter(|_| is_one || self.env.item(&from).is_none()) {
                        Some(want) => {
                            let value = self.item(value, &from, want, item.span)?;
                            (value, want.clone(), is_one)
                        }
                        None => {
                            if let Some(want) = want {
                                self.same_items(&from, &list(want.clone()), item.span)?;
                            }
                            (value, from, false)
                        }
                    }
                }
            });
        }
        let listed = values
            .iter()
            .find(|(_, ty, is_one)| !is_one && self.env.item(ty).is_some());
        let whole = match listed {
            Some((_, ty, _)) => ty.clone(),
            None => list(values[0].1.clone()),
        };
        let mut out: Option<Expr> = None;
        let mut run: Vec<Expr> = Vec::new();
        let close = |out: &mut Option<Expr>, run: &mut Vec<Expr>| {
            let items = std::mem::take(run);
            *out = match (out.take(), items.len()) {
                (out, 0) => out,
                (Some(out), 1) => {
                    let item = items.into_iter().next();
                    Some(pipe(out, "append", item.into_iter().collect(), span))
                }
                (Some(out), _) => Some(pipe(out, "joined", vec![make("List", items, span)], span)),
                (None, _) => Some(make("List", items, span)),
            };
        };
        for (value, ty, is_one) in values {
            if !is_one && self.env.item(&ty).is_some() {
                close(&mut out, &mut run);
                out = Some(match out {
                    Some(out) => pipe(out, "joined", vec![value], span),
                    None => value,
                });
            } else {
                run.push(value);
            }
        }
        close(&mut out, &mut run);
        Ok((out.expect("something then something"), whole))
    }

    /// The `name` that `of`, the type of `value`, holds or is a name for. The
    /// file which declares that type says what `name` is, not the one read now.
    fn part(&self, value: Expr, of: &Ty, name: &str, span: Span) -> Expr {
        let mut part = part(value, &core::name(name), span);
        let chain = self.env.chain(of);
        let is_it = |ty: &Ty| ty.head() == Some(name);
        let above = chain.iter().skip(1).position(is_it);
        let above = above.map_or(chain.len(), |at| at + 1);
        let owner = chain[..above].iter().rev().find_map(Ty::head);
        let owner = owner.and_then(|owner| self.env.known(owner).ty.clone());
        if let (Expr::FieldAccess { field, .. }, Some(owner)) = (&mut part, owner) {
            field.span.file = owner.span.file;
        }
        part
    }

    /// `X(…)`.
    pub fn call(&self, name: &str, args: &[Node], span: Span, st: &State) -> Result<(Expr, Ty)> {
        let env = self.env;
        let scope = st.scope();
        let tys: Vec<Ty> = args.iter().map(|a| env.infer(a, &scope)).collect();
        let is = env.of(name, &tys, &scope);
        let values = |st: &State| -> Result<Vec<Expr>> {
            args.iter().map(|a| Ok(self.main(a, st)?.0)).collect()
        };
        if env.called(name, &scope).is_some() {
            let mut values = values(st)?;
            if values.is_empty() {
                values.push(var("Unit", span));
            }
            let first = values.remove(0);
            return Ok((pipe(first, &st.spelling(name), values, span), is));
        }
        if let [of] = &tys[..] {
            let of = env.may(of).map_or(of.clone(), |answers| answers[0].clone());
            if env.part(&of, name).is_some() {
                let value = self.main(&args[0], st)?.0;
                // `Now = Instant`, whose parts are read through it.
                let through = env.chain(&of).into_iter().rfind(|t| t.head().is_some());
                let value = match through.as_ref().and_then(Ty::head) {
                    Some(through) if of.head() != Some(through) => {
                        self.part(value, &of, through, span)
                    }
                    _ => value,
                };
                return Ok((self.part(value, &of, name, span), is));
            }
        }
        self.answered(name, args, span, st)
    }

    /// The items that each go through a passage, `List(Numbers & Each)`, and
    /// what it gives.
    fn through(&self, args: &[Node], span: Span, st: &State) -> Result<Option<(Expr, Ty)>> {
        let env = self.env;
        let tys: Vec<Ty> = args.iter().map(|a| env.infer(a, &st.scope())).collect();
        let is_each = |ty: &Ty| matches!(ty.head(), None | Some("Each"));
        let each = |ty: &Ty| env.goes_to(ty).filter(|_| is_each(ty));
        let ([a, b], [x, y]) = (args, &tys[..]) else {
            return Ok(None);
        };
        let (list, each, to) = match (each(x), each(y)) {
            (Some(to), _) => (b, a, to),
            (None, Some(to)) => (a, b, to),
            _ => return Ok(None),
        };
        let (list, each) = (self.main(list, st)?.0, self.main(each, st)?.0);
        Ok(Some((pipe(list, "List", vec![each], span), to)))
    }

    /// `X(…)`, from a passage where one answers it, and not a part.
    fn answered(&self, name: &str, args: &[Node], span: Span, st: &State) -> Result<(Expr, Ty)> {
        let env = self.env;
        let scope = st.scope();
        let tys: Vec<Ty> = args.iter().map(|a| env.infer(a, &scope)).collect();
        let is = env.of(name, &tys, &scope);
        let values = |st: &State| -> Result<Vec<Expr>> {
            args.iter().map(|a| Ok(self.main(a, st)?.0)).collect()
        };
        if let ("Int", [of]) = (name, &tys[..]) {
            self.has_unit(of, &is, span)?;
        }
        if name == "List" {
            if let Some((list, _)) = self.through(args, span, st)? {
                return Ok(match env.item(&is) {
                    Some(_) => (list, is),
                    None => (pipe(list, "Gathered", vec![], span), is),
                });
            }
        }
        if !self.in_law.get() && env.is_already(name, &tys) {
            let value = self.main(&args[0], st)?.0;
            return Ok((part(value, &core::name(name), span), is));
        }
        if let Some(taken) = env.taken(name, &tys) {
            let p = &taken.passage.passages[taken.index];
            let wanted: Vec<Ty> = inputs(p).iter().map(ty).collect();
            if let ([of], [want], [(_, Fit::Called)]) = (&tys[..], &wanted[..], &taken.fills[..]) {
                let is_named = env.fit(of, &named(name), &mut Default::default()).is_some();
                if is_named && !self.in_law.get() && called(&args[0]).is_none() {
                    let (of, want) = (spelled(of), spelled(want));
                    return wrong(
                        format!("a `{of}` is not a `{want}`: write `{name}({want} = …)`, or name it `{name} = …`"),
                        span,
                    );
                }
            }
            self.said(name, &wanted, &tys, &taken.fills, span)?;
            let mut values = Vec::new();
            // The solver starts a law from the list, and anything from what
            // the passage gives back changed.
            let given_back = env.chain(&ty(&p.answers[0]));
            let changed = |i: &Node| given_back.iter().any(|t| t.head() == i.head());
            let list = inputs(p).iter().position(|i| i.head() == Some("List"));
            let list = list.filter(|_| self.in_law.get());
            let changed = inputs(p).iter().position(changed);
            let is_told = |at: &usize| self.message(p).is_some() || self.starts_one(p, *at);
            let first = list.or(changed.filter(is_told));
            let first = first.or_else(|| self.leading(p));
            // The host's own method is asked of what it is a method of.
            let of = binding(p).and_then(method).map(|(of, _)| of);
            let first = match of {
                Some(of) => inputs(p).iter().position(|i| i.head() == Some(of)),
                None => first,
            };
            // Another passage may take these too: what it has no input for
            // tells them apart, by coming first.
            let is_rival = |other: &&Passage| {
                let inputs: Vec<Ty> = inputs(other).iter().map(ty).collect();
                inputs != wanted && env.filling(&inputs, &tys).is_some()
            };
            let is_asked = tys.len() > 1 && !self.in_law.get() && self.message(p).is_none();
            let rivals = taken.passage.passages.iter().filter(|_| is_asked);
            let rivals: Vec<&Passage> = rivals.filter(is_rival).collect();
            let is_own = |i: &Node| {
                let mut theirs = rivals.iter().flat_map(|other| inputs(other));
                theirs.all(|other| other.head() != i.head())
            };
            let own = inputs(p).iter().position(is_own);
            let own = own.filter(|_| !rivals.is_empty() && of.is_none());
            let first = own.or(first);
            // What another input is a name for is told apart by coming first.
            let is_named = |i: &Node| {
                let mut others = inputs(p).iter().filter(|other| *other != i);
                others.any(|other| env.chain(&ty(other))[1..].contains(&ty(i)))
            };
            let known = inputs(p).iter().position(is_named);
            let first = first.or(known.filter(|at| self.starts_one(p, *at)));
            // The first says what every letter is.
            let letters = |i: &Node| letters_of(&ty(i)).len();
            let most = inputs(p).iter().map(letters).max();
            let tells = |i: &Node| self.in_law.get() || Some(letters(i)) == most;
            let first = first.filter(|at| tells(&inputs(p)[*at]));
            let first = first.or_else(|| inputs(p).iter().position(tells));
            let any = |ty: &Ty| {
                env.body(ty)
                    .is_some_and(|body| body.head().is_some_and(is_any))
            };
            let inner = taken.inputs.iter();
            for (((i, fit), input), given) in taken.fills.iter().zip(inputs(p)).zip(inner) {
                let wanted = ty(input);
                if let (Kind::Called(name, of), true) =
                    (&args[*i].kind, list.is_some() && any(&wanted))
                {
                    if Some(&name[..]) == wanted.head() {
                        values.push(self.main(of, st)?.0);
                        continue;
                    }
                }
                // The case an arm has told is what the passage takes.
                let is_told = |n: &str| {
                    let is = named(n);
                    let mut told = st.told.iter();
                    let bare = |value: &Expr| matches!(value, Expr::Constructor { args, .. } if args.is_empty());
                    wanted == is && told.any(|(_, value, ty)| *ty == is && bare(value))
                };
                if let (Kind::Name(n), true) = (&args[*i].kind, !self.in_law.get()) {
                    if is_told(n) {
                        values.push(var(&core::name(n), args[*i].span));
                        continue;
                    }
                }
                let (value, from) = self.valued(&args[*i], given, st)?;
                self.same_items(&from, given, args[*i].span)?;
                self.has_unit(&from, given, args[*i].span)?;
                values.push(match fit {
                    Fit::Called if list.is_some() && any(&wanted) => value,
                    // What a letter stands for says which passage it is.
                    _ if !self.in_law.get() && env.root(&from).head().is_some_and(is_any) => value,
                    // Among several, only its name tells a text apart.
                    _ if args.len() > 1
                        && self.is_written(&value)
                        && env.known(wanted.head().unwrap_or_default()).ty.is_some() =>
                    {
                        self.relabel(value, wanted.head().unwrap_or_default(), args[*i].span)
                    }
                    // Another passage takes it for what it is a name for.
                    Fit::Whole
                        if !rivals.is_empty()
                            && from.head() != wanted.head()
                            && matches!(&wanted, Ty::Named(name, of) if of.is_empty() && !is_any(name)) =>
                    {
                        self.part(value, &from, wanted.head().unwrap_or_default(), args[*i].span)
                    }
                    // The letters of the header are whatever is given.
                    Fit::Whole
                        if env.may(&wanted).is_none()
                            && !self.is_case(&from, &wanted) =>
                    {
                        value
                    }
                    Fit::Climbs => {
                        let answers = env.may(&from).unwrap_or_default();
                        self.climbing(value, &answers, args[*i].span)
                    }
                    _ => self.coerce(value, &from, &wanted, args[*i].span),
                });
            }
            match first {
                Some(first) => values[..=first].rotate_right(1),
                None => values = numbered_last(values, p),
            }
            // A passage given as a value is handed over, not started from.
            values.sort_by_key(|value| matches!(value, Expr::Lambda { .. }));
            if let Some(message) = self.message(p) {
                // The state comes first: it is what is given back changed.
                let state = values.remove(0);
                let given = values.remove(0);
                let name = inputs(p)[message].head().unwrap_or_default();
                let given = match given {
                    // `Put = "a"`, or `Clear`.
                    Expr::Constructor { name: of, args, .. }
                        if !self.in_property.get()
                            && (args.is_empty() || of.name == core::name(name)) =>
                    {
                        args
                    }
                    Expr::MethodCall {
                        receiver,
                        method,
                        args,
                        ..
                    } if !self.in_property.get() && method.name == core::name(name) => {
                        let mut all = vec![*receiver];
                        all.extend(args);
                        all
                    }
                    given => vec![given],
                };
                return Ok((pipe(state, &core::name(name), given, span), is));
            }
            let is_world = |arg: &Node| matches!(&arg.kind, Kind::Name(n) if env.is_world(n));
            if !p.world.is_empty() || args.iter().any(is_world) {
                let call = Kind::Of(name.to_string(), args.to_vec());
                self.touching.borrow_mut().push(Node::new(call, span));
            }
            let own = match (is_ordered(p), &p.operation) {
                (true, _) => "Ord".to_string(),
                (_, Some(_)) => ast::lowercased(&core::name(name)),
                _ => core::method(name),
            };
            let mut world_values = Vec::new();
            for world in &p.world {
                let name = world.head().unwrap_or_default();
                if !st.world.iter().any(|w| w == name) && !st.open {
                    return wrong(
                        format!("`{name}` is touched here: the header names it after `!`"),
                        span,
                    );
                }
                world_values.push(var(&core::name(name), span));
            }
            match binding(p).is_some() {
                true => values.splice(..0, world_values).for_each(drop),
                false => values.extend(world_values),
            }
            if values.is_empty() {
                return Ok((make(&core::name(name), vec![], span), is));
            }
            if let Some((_, method)) = binding(p).and_then(method) {
                let several = |mut values: Vec<Expr>| match values.len() {
                    0 | 1 => values.pop().into_iter().collect(),
                    _ => vec![Expr::ProductValue {
                        fields: values,
                        span,
                    }],
                };
                if method == "new" {
                    return Ok((make(&core::name(name), several(values), span), is));
                }
                let receiver = Box::new(values.remove(0));
                let call = Expr::MethodCall {
                    receiver,
                    method: ident(method, span),
                    type_args: vec![],
                    args: several(values),
                    piped: false,
                    span,
                };
                return Ok((call, is));
            }
            let first = values.remove(0);
            let is_literal = p.operation.is_none()
                && matches!(
                    first,
                    Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. }
                );
            let call = match is_literal && values.is_empty() {
                true => make(&own, vec![first], span),
                false => pipe(first, &own, values, span),
            };
            return Ok((call, is));
        }
        let parts = env.parts(&named(name));
        let is_read = matches!(&tys[..], [one] if env.is_read(name, one));
        if !parts.is_empty() && env.known(name).ty.is_some() && !is_read {
            let Some((_, fills, _)) = env.filling(&parts, &tys) else {
                if let ([arg], [of]) = (args, &tys[..]) {
                    if let Some(item) = env.each(name, of.asked()) {
                        return self.each(name, arg, &item, is, span, st);
                    }
                }
                return self.rebuilt(name, args, &parts, &tys, span, st);
            };
            self.said(name, &parts, &tys, &fills, span)?;
            let mut values = Vec::new();
            for ((i, _), wanted) in fills.iter().zip(&parts) {
                values.push(self.given(&args[*i], wanted, st)?);
            }
            // Two parts of one type go in the order they are written.
            let is_twice = |(i, part): (usize, &Ty)| parts[..i].contains(part);
            return Ok((
                match parts.iter().enumerate().any(is_twice) {
                    true => pipe(values.remove(0), &core::name(name), values, span),
                    false => make(&core::name(name), values, span),
                },
                is,
            ));
        }
        if let ("Option", [of]) = (name, args) {
            return Ok((pipe(self.main(of, st)?.0, "Some", vec![], span), is));
        }
        if name == "List" {
            return match args.len() < 2 {
                true => Ok((make("List", values(st)?, span), is)),
                false => wrong("a list of several is written `1 then 2`".to_string(), span),
            };
        }
        if env.builtin(name, &tys).is_some() {
            if let ("Quotient" | "Remainder", [a, b]) = (name, args) {
                if env.measure(&tys[1]).is_some() {
                    self.alike(a, &format!("`{name}`"), b, &scope, span)?;
                }
            }
            let mut values = values(st)?;
            // Among several, only its name tells a text apart.
            for (value, arg) in values.iter_mut().zip(args) {
                if let (Kind::Called(name, _), true) = (&arg.kind, self.is_written(value)) {
                    *value = self.relabel(value.clone(), name, arg.span);
                }
            }
            let order = |ty: &Ty| match env.root(ty) {
                Ty::Named(n, _) if n == "List" || n == "Stream" || n == "Text" => 0,
                Ty::To(..) => 2,
                _ => 1,
            };
            if !matches!(name, "Difference" | "Quotient" | "Remainder") {
                let mut ordered: Vec<_> = values.into_iter().zip(&tys).collect();
                ordered.sort_by_key(|(_, ty)| order(ty));
                values = ordered.into_iter().map(|(value, _)| value).collect();
            }
            if values.is_empty() {
                return Ok((make(&core::name(name), values, span), is));
            }
            let first = values.remove(0);
            let value = pipe(first, &core::method(name), values, span);
            // What is left of `Numbers` is `Numbers`.
            let kept = match &is {
                Ty::Named(kept, of) if of.is_empty() && !self.in_property.get() => Some(kept),
                _ => None,
            };
            let kept = kept.filter(|_| matches!(name, "Skipped" | "Taken"));
            let value = match kept.filter(|kept| !is_primitive(kept)) {
                Some(kept) => pipe(value, &core::name(kept), vec![], span),
                None if matches!(name, "Quotient" | "Remainder") => {
                    self.as_measure(value, &is, span)
                }
                None => value,
            };
            return Ok((value, is));
        }
        if let ([arg], [of]) = (args, &tys[..]) {
            if let Some(item) = env.each(name, of.asked()) {
                return self.each(name, arg, &item, is, span, st);
            }
            if env.may(&named(name)).is_some() {
                return Ok((self.given(arg, &named(name), st)?, is));
            }
            let known = env.known(name);
            if let Some(missing) = self.missing(name, of).filter(|_| !st.open) {
                return wrong(
                    format!("a `{name}` from a `{}` misses {missing}", spelled(of)),
                    span,
                );
            }
            if known.ty.is_some() || is_primitive(name) || st.open {
                let (value, from) = match &arg.kind {
                    Kind::Then(_) => self.valued(arg, &is, st)?,
                    Kind::Of(list, _) if list == "List" => self.valued(arg, &is, st)?,
                    _ => self.main(arg, st)?,
                };
                self.has_unit(&from, &named(name), arg.span)?;
                return Ok((self.becoming(value, &from, &named(name), span)?, is));
            }
        }
        if args.is_empty() {
            return Ok((make(&core::name(name), vec![], span), is));
        }
        if st.open {
            let mut values = values(st)?;
            let first = values.remove(0);
            return Ok((pipe(first, &core::method(name), values, span), is));
        }
        let known = env.known(name);
        if known.ty.is_none() && known.passages.is_empty() && !is_any(name) {
            return wrong(format!("`{name}` is not known here"), span);
        }
        let given: Vec<String> = tys.iter().map(|t| format!("`{}`", spelled(t))).collect();
        wrong(
            format!(
                "nothing gives a `{name}` from {}{}",
                given.join(" and "),
                self.givers(name, &tys)
            ),
            span,
        )
    }

    /// What a passage to `name` that takes an `of` asks for beside it. One
    /// that changes a `name` is no way to make it.
    fn missing(&self, name: &str, of: &Ty) -> Option<String> {
        let is = self.env.chain(of.asked());
        if self.in_law.get() || is.contains(&named(name)) {
            return None;
        }
        let takes = |input: &Ty| {
            let is_named = !input.head().is_none_or(is_primitive);
            input == of.asked() || is_named && is.contains(input)
        };
        let known = self.env.known(name);
        let (p, others) = known.passages.iter().find_map(|p| {
            let mut inputs: Vec<Ty> = inputs(p).iter().map(ty).collect();
            let at = inputs.iter().position(takes)?;
            inputs.remove(at);
            (!inputs.is_empty() && !inputs.contains(&named(name))).then_some((p, inputs))
        })?;
        let others = others.iter().map(|other| format!("`{}`", spelled(other)));
        let others = others.collect::<Vec<_>>().join(" and ");
        Some(format!("{others}: there is `{}`", printer::header(p)))
    }

    /// What does give a `name`, after a message that says what does not:
    /// its passages, or those that take one to give back one of `given`.
    fn givers(&self, name: &str, given: &[Ty]) -> String {
        let known = self.env.known(name);
        let touches = |ty: &&Ty| {
            { known.passages.iter() }.any(|p| {
                p.world
                    .iter()
                    .any(|w| w.head().is_some() && w.head() == ty.head())
            })
        };
        if let Some(world) = given.iter().find(touches).and_then(Ty::head) {
            return format!(
                ": `{world}` is not given, the header of this passage names it after `!`"
            );
        }
        let mut headers: Vec<String> = known.passages.iter().map(printer::header).collect();
        for of in given.iter().filter_map(|ty| ty.asked().head()) {
            let of = self.env.known(of);
            let takes = |p: &&Passage| inputs(p).iter().any(|i| i.head() == Some(name));
            headers.extend(of.passages.iter().filter(takes).map(printer::header));
        }
        headers.dedup();
        match (&headers[..], &known.ty) {
            ([], Some(t)) if t.is() != Ty::Nothing => {
                format!(": a `{name}` is a `{}`", spelled(&t.is()))
            }
            ([], _) => String::new(),
            _ => {
                headers.truncate(4);
                format!(": there is `{}`", headers.join("` and `"))
            }
        }
    }

    /// The order of the values never says which is which, nor whether a
    /// `Neg = Expr`, itself a case of `Expr`, is that case or what it holds.
    fn said(
        &self,
        name: &str,
        inputs: &[Ty],
        args: &[Ty],
        fills: &[(usize, Fit)],
        span: Span,
    ) -> Result<()> {
        let mut given = fills.iter().map(|(i, _)| &args[*i]).zip(inputs);
        if let Some((is, want)) = given.find(|(is, want)| self.names_choice(is, want)) {
            let (is, want) = (spelled(is), spelled(want));
            return wrong(
                format!("a `{is}` is a case of `{want}` and holds one: write `{want} = …` for the case, `{want}({is})` for what it holds"),
                span,
            );
        }
        let Some((one, other)) = self.env.unsaid(inputs, args, fills) else {
            return Ok(());
        };
        let (one, other) = (spelled(one), spelled(other));
        wrong(
            format!("which is the `{one}` and which is the `{other}` is not said: write `{name}({one} = … & {other} = …)`"),
            span,
        )
    }

    /// `Triple(Triple & Count)`: the same, but for a part.
    fn rebuilt(
        &self,
        name: &str,
        args: &[Node],
        parts: &[Ty],
        tys: &[Ty],
        span: Span,
        st: &State,
    ) -> Result<(Expr, Ty)> {
        let (mut whole, mut values) = (None, Vec::new());
        // A part given by its name is not given again.
        let is_named = |part: &&Ty| tys.iter().any(|ty| ty.head() == part.head());
        let mut told: Vec<&Ty> = parts.iter().filter(is_named).collect();
        for (arg, given) in args.iter().zip(tys) {
            let same = parts.iter().find(|p| p.head() == given.head());
            let is_whole = same.is_none() && self.env.chain(given).contains(&named(name));
            let fits = |p: &&Ty| !is_whole && !told.contains(p) && self.is_a(given, p);
            let wanted = same.or_else(|| parts.iter().find(fits));
            told.extend(wanted);
            if wanted.is_none() && !is_whole {
                let wanted: Vec<String> =
                    parts.iter().map(|p| format!("`{}`", spelled(p))).collect();
                return wrong(
                    format!(
                        "a `{name}` is made of {}, not of `{}`",
                        wanted.join(" and "),
                        spelled(given)
                    ),
                    arg.span,
                );
            }
            match (wanted, same) {
                (Some(part), None) if self.env.may(part).is_none() => {
                    let value = self.main(arg, st)?.0;
                    values.push(self.relabel(value, part.head().unwrap_or_default(), arg.span));
                }
                (Some(part), _) => values.push(self.given(arg, part, st)?),
                (None, _) => {
                    let value = self.main(arg, st)?.0;
                    whole = Some(match given.head() == Some(name) {
                        true => value,
                        false => part(value, &core::name(name), arg.span),
                    });
                }
            }
        }
        let own = core::name(name);
        let value = match whole {
            Some(whole) => pipe(whole, &own, values, span),
            None => make(&own, values, span),
        };
        Ok((value, named(name)))
    }

    /// `X(Y)` on a list: the X of each item, or the first refusal.
    fn each(
        &self,
        name: &str,
        arg: &Node,
        item: &Ty,
        ty: Ty,
        span: Span,
        st: &State,
    ) -> Result<(Expr, Ty)> {
        let list = self.main(arg, st)?.0;
        let Some(of) = item.head() else {
            return wrong(format!("an item has no `{name}`"), span);
        };
        let mut inner = State::open();
        inner.bind(of, item.clone());
        let one = Node::name(of, span);
        let (body, _) = self.call(name, std::slice::from_ref(&one), span, &inner)?;
        let of = self
            .env
            .of(name, std::slice::from_ref(item), &inner.scope());
        let lambda = Expr::Lambda {
            params: params(vec![self.core_ty(&loose(item), span)], span),
            return_ty: self.core_ty(&loose(&of), span),
            body: block(vec![body], span),
            span,
        };
        let each = pipe(list, "List", vec![lambda], span);
        Ok(match self.env.item(&ty) {
            Some(_) => (each, ty),
            None => (pipe(each, "Gathered", vec![], span), ty),
        })
    }

    /// The input a passage starts from where it takes several: the first
    /// that holds others.
    fn leading(&self, p: &Passage) -> Option<usize> {
        if inputs(p).iter().any(|i| matches!(i.kind, Kind::Nth(..))) {
            return None;
        }
        let holds = |i: &Node| match self.env.root(&ty(i)) {
            Ty::Named(name, _) => name == "List" || name == "Stream",
            _ => true,
        };
        let starts = |i: &&Node| !matches!(self.env.root(&ty(i)), Ty::To(..) | Ty::Nothing);
        let first = inputs(p).iter().take_while(starts).position(holds);
        let first = first.filter(|at| self.starts_one(p, *at));
        first.or_else(|| self.telling(p))
    }

    /// The input that no other passage of the name takes, where what comes
    /// first does not tell them apart.
    fn telling(&self, p: &Passage) -> Option<usize> {
        if inputs(p).len() < 2 || self.starts_one(p, 0) {
            return None;
        }
        let known = self.env.known(p.gives().unwrap_or_default());
        let others = || known.passages.iter().filter(|other| *other != p);
        let is_own = |i: &Node| {
            let mut theirs = others().flat_map(inputs);
            theirs.all(|other| other.head() != i.head())
        };
        inputs(p).iter().position(is_own)
    }

    /// Whether no other passage of the name starts from what `p` takes at
    /// `at`: the core tells them apart by what comes first.
    fn starts_one(&self, p: &Passage, at: usize) -> bool {
        let known = self.env.known(p.gives().unwrap_or_default());
        let mut others = known.passages.iter().filter(|other| *other != p);
        others.all(|other| inputs(other).first().and_then(Node::head) != inputs(p)[at].head())
    }

    /// Which input is a message, where a passage gives its other input
    /// back changed.
    fn message(&self, p: &Passage) -> Option<usize> {
        let [a, b] = inputs(p) else { return None };
        let answer = &p.answers[0];
        if p.answers.contains(&Node::name("Nothing", p.span)) || matches!(a.kind, Kind::Nth(..)) {
            return None;
        }
        let (state, message, at) = match (a == answer, b == answer) {
            (true, false) => (a, b, 1),
            (false, true) => (b, a, 0),
            _ => return None,
        };
        let name = message.head()?;
        let is_part = self.env.part(&ty(state), name).is_some();
        (!is_any(name) && !is_part && !is_primitive(name)).then_some(at)
    }
}

/// The names for an operation: `Inserted(K & V) = Map(K & V)`, given by a
/// passage that takes a map, and those of any type at all.
pub fn operations(file: &File) -> HashSet<String> {
    let env = Env::new(|name| super::declaring(file, name));
    let this = Elaborator::new(&env);
    let mut out = HashSet::new();
    let passages = || {
        file.items.iter().filter_map(|item| match item {
            Item::Passage(p) => Some(p),
            _ => None,
        })
    };
    for p in passages() {
        let Some(name) = p.gives() else { continue };
        let known = env.known(name);
        if known.passages.iter().any(is_trait) || core::SIGNS.contains(&name) {
            out.insert(name.to_string());
            continue;
        }
        let Some(body) = env.body(&ty(&p.answers[0])) else {
            continue;
        };
        let gives_back = inputs(p).iter().any(|i| ty(i) == body);
        let alone = passages().filter(|p| p.gives() == Some(name)).count() == 1;
        let alone = alone && p.answers.len() == 1;
        let taken = passages().any(|p| inputs(p).iter().any(|i| i.head() == Some(name)));
        let is_vocabulary = ast::is_builtin_pipe_vocabulary(&core::name(name));
        let is_vocabulary = is_vocabulary && !letters(p).is_empty();
        if is_vocabulary || gives_back && alone && !taken && this.has_properties(p) {
            out.insert(name.to_string());
        }
    }
    out.remove("Order");
    out
}

/// The name of a type that is one of `refusals`, and them in order.
pub fn several(refusals: &[Ty]) -> (String, Vec<Ty>) {
    let mut refusals = refusals.to_vec();
    refusals.sort_by_key(|r| r.head().map(str::to_string));
    let names: Vec<&str> = refusals.iter().filter_map(Ty::head).collect();
    (names.join("Or"), refusals)
}

/// The case of the refusal at `i` in the type `name`.
pub fn case_of(name: &str, i: usize) -> String {
    format!("{name}{}", i + 1)
}

/// The name the host gives the function `p` is: a text alone.
fn binding(p: &Passage) -> Option<&str> {
    let [law] = &p.laws[..] else { return None };
    match (&law.left.kind, &law.right) {
        (Kind::Text(text), None) => match &text[..] {
            [Piece::Raw(text)] => Some(text),
            _ => None,
        },
        _ => None,
    }
}

/// What goes with the inputs of `p`, those of two of one type after the rest.
fn numbered_last<T>(of: Vec<T>, p: &Passage) -> Vec<T> {
    let is_nth = inputs(p).iter().map(|i| matches!(i.kind, Kind::Nth(..)));
    let mut all: Vec<(bool, T)> = is_nth.zip(of).collect();
    all.sort_by_key(|(is_nth, _)| *is_nth);
    all.into_iter().map(|(_, one)| one).collect()
}

/// `Request.path`: a method the host has on one of its things.
fn method(binding: &str) -> Option<(&str, &str)> {
    binding.split_once('.').filter(|_| !binding.contains('['))
}

/// A type without its letters, where no header names them.
fn loose(ty: &Ty) -> Ty {
    match ty {
        Ty::Named(name, args) if args.iter().any(|a| a.head().is_some_and(is_any)) => named(name),
        ty => ty.clone(),
    }
}

/// The answers a passage gives.
pub fn goal(p: &Passage) -> Vec<Ty> {
    if p.answers[0].kind == Kind::Int(0) {
        return vec![Ty::Nothing, named("Text")];
    }
    match answer(&p.answers) {
        Ty::Or(answers) => answers,
        one => vec![one],
    }
}

/// A passage over any type, which each type gives: `T 1 & T 2 -> Order`.
/// Whether `p` says how two things of one type compare.
pub fn is_ordered(p: &Passage) -> bool {
    p.answers[0].head() == Some("Order") && matches!(p.inputs[0].kind, Kind::Nth(..))
}

pub fn is_trait(p: &Passage) -> bool {
    let any = |i: &Node| match &i.kind {
        Kind::Nth(of, _) => of.is_any(),
        _ => i.is_any(),
    };
    p.laws.is_empty() && p.inputs.iter().any(any)
}

fn operation_name(name: &str) -> String {
    match name {
        "Order" => "Ord".to_string(),
        name => core::name(name),
    }
}

/// The letters a header names, in the order of the alphabet.
fn letters(p: &Passage) -> Vec<String> {
    fn gather(node: &Node, out: &mut Vec<String>) {
        match &node.kind {
            Kind::Name(name) if is_any(name) => out.push(name.clone()),
            Kind::Nth(of, _) => gather(of, out),
            Kind::Of(_, of) | Kind::And(of) | Kind::Or(of) => {
                of.iter().for_each(|n| gather(n, out))
            }
            Kind::Arrow(a, b) => {
                gather(a, out);
                gather(b, out);
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    let all = p.inputs.iter().chain(&p.answers);
    all.for_each(|n| gather(n, &mut out));
    out.sort();
    out.dedup();
    out
}

/// A type as the source writes it.
pub fn spelled(ty: &Ty) -> String {
    let all = |of: &[Ty], sign: &str| of.iter().map(spelled).collect::<Vec<_>>().join(sign);
    match ty {
        Ty::Named(name, args) if args.is_empty() => name.clone(),
        Ty::Named(name, args) => format!("{name}({})", all(args, " & ")),
        Ty::Nothing => "Nothing".to_string(),
        Ty::Or(of) | Ty::Choice(of) => all(of, " | "),
        Ty::And(of) => all(of, " & "),
        Ty::To(a, b) => format!("{} -> {}", spelled(a), spelled(b)),
        Ty::Unknown => "?".to_string(),
    }
}

/// The literal that `value` is.
fn literal(value: &Expr) -> Option<Node> {
    let kind = match value {
        Expr::IntLit { value, .. } => Kind::Int(*value),
        Expr::StringLit { value, .. } => Kind::Text(vec![Piece::Raw(value.clone())]),
        // `number` writes `-7` so.
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } if method.name == "difference" => match (&**receiver, &args[..]) {
            (Expr::IntLit { value: 0, .. }, [Expr::IntLit { value, .. }]) => Kind::Int(-value),
            _ => return None,
        },
        _ => return None,
    };
    Some(Node::new(kind, value.span()))
}

/// Whether the literal `is` satisfies `cond`, said of a `name`; `None`
/// where that takes more than looking.
fn satisfied(cond: &Node, name: &str, is: &Node) -> Option<bool> {
    let is_text = |n: &Node, of: &str| n.kind == Kind::Name(of.to_string());
    let read = |side: &Node| match &side.kind {
        _ if is_text(side, name) => Some(is.kind.clone()),
        Kind::Of(of, args) if of == "Length" && is_text(&args[0], name) => match &is.kind {
            Kind::Text(pieces) => match &pieces[..] {
                [Piece::Raw(text)] => Some(Kind::Int(text.len() as i64)),
                _ => Some(Kind::Int(0)),
            },
            _ => None,
        },
        Kind::Int(_) | Kind::Text(_) => Some(side.kind.clone()),
        _ => None,
    };
    match &cond.kind {
        Kind::And(all) => {
            { all.iter() }.try_fold(true, |so, c| Some(so && satisfied(c, name, is)?))
        }
        Kind::Or(any) => {
            { any.iter() }.try_fold(false, |so, c| Some(so || satisfied(c, name, is)?))
        }
        Kind::Compare(sides, signs) => {
            { sides.windows(2).zip(signs) }.try_fold(true, |so, (pair, sign)| {
                let order = match (read(&pair[0])?, read(&pair[1])?) {
                    (Kind::Int(a), Kind::Int(b)) => a.cmp(&b),
                    (a, b) if matches!(sign, Sign::Equal | Sign::NotEqual) => match a == b {
                        true => Ordering::Equal,
                        false => Ordering::Less,
                    },
                    _ => return None,
                };
                let holds = match sign {
                    Sign::Equal => order.is_eq(),
                    Sign::Greater => order.is_gt(),
                    Sign::GreaterOrEqual => order.is_ge(),
                    Sign::Less => order.is_lt(),
                    Sign::LessOrEqual => order.is_le(),
                    Sign::NotEqual => order.is_ne(),
                };
                Some(so && holds)
            })
        }
        _ => None,
    }
}

/// Two texts put together, as one with two holes.
fn in_pieces(value: Expr) -> Expr {
    match value {
        Expr::MethodCall {
            receiver,
            method,
            mut args,
            span,
            ..
        } if method.name == "joined" => {
            let parts = vec![*receiver, args.remove(0)].into_iter();
            filled(Expr::FormatLit {
                parts: parts.map(|part| LitPart::Interp(Box::new(part))).collect(),
                span,
            })
        }
        value => value,
    }
}
