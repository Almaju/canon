//! From the tree of a source file to the core one, which the checker, the
//! law solver and the generators read.

use super::cases::{Cased, State};
use super::core::{self, *};
use super::printer;
use super::tree::*;
use super::types::*;
use crate::ast::{self, Expr, FunctionDef, TypeDef, TypeExpr};
use crate::error::{CanonError, Result, Span};
use std::cell::{Cell, RefCell};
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
}

pub fn wrong<T>(message: String, span: Span) -> Result<T> {
    Err(CanonError::CheckError { message, span })
}

/// The declarations of `file`, as the core has them.
pub fn elaborate(file: &File, env: &Env) -> Result<ast::Module> {
    let mut this = Elaborator::new(env);
    let mut items = Vec::new();
    this.operations = this.operations_of(file);
    let solved = file.items.iter().any(|item| match item {
        Item::Passage(p) => this.has_properties(p),
        _ => false,
    });
    for item in &file.items {
        match item {
            Item::Type(t) => {
                this.cases(t);
                if !this.operations.contains(&t.name) {
                    items.push(ast::Item::TypeDef(this.type_def(t)?));
                }
                if let (Some(cond), true) = (&t.cond, solved) {
                    this.holds(cond, &mut items)?;
                }
            }
            Item::Passage(p) => this.passage(p, solved, &mut items)?,
            Item::Example(left, right) => {
                let st = State::open();
                let (l, from) = this.value(left, &st)?;
                let r = match env.may(&from) {
                    Some(_) => this.given(right, &from, &st)?,
                    None => this.main(right, &st)?.0,
                };
                let law = ast::equation(l, r, left.span, left.span);
                items.push(ast::Item::Function(law));
            }
        }
    }
    let minted = this.minted.into_inner().into_values();
    items.extend(minted.map(ast::Item::TypeDef));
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
        }
    }

    /// The names for an operation: `Inserted(K & V) = Map(K & V)`, given by
    /// a passage that takes a map, and those of any type at all.
    fn operations_of(&self, file: &File) -> HashSet<String> {
        let mut out = HashSet::new();
        for item in &file.items {
            let Item::Passage(p) = item else { continue };
            let Some(name) = p.answers[0].head() else {
                continue;
            };
            let known = self.env.known(name);
            if known.passages.iter().any(is_trait) || core::SIGNS.contains(&name) {
                out.insert(name.to_string());
                continue;
            }
            let Some(body) = self.env.body(&ty(&p.answers[0])) else {
                continue;
            };
            let gives_back = inputs(p).iter().any(|i| ty(i) == body);
            let passages = || file.items.iter().filter_map(|item| match item {
                Item::Passage(p) => Some(p),
                _ => None,
            });
            let answering = passages().filter(|p| p.answers[0].head() == Some(name));
            let alone = answering.count() == 1 && p.answers.len() == 1;
            let taken = passages().any(|p| inputs(p).iter().any(|i| i.head() == Some(name)));
            let is_vocabulary = ast::is_builtin_pipe_vocabulary(&core::name(name));
            if is_vocabulary || gives_back && alone && !taken && self.has_properties(p) {
                out.insert(name.to_string());
            }
        }
        out.remove("Order");
        out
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

    /// The type that is one of several refusals.
    pub fn refused(&self, refusals: &[Ty]) -> Ty {
        if let [one] = refusals {
            return one.clone();
        }
        let mut names: Vec<&str> = refusals.iter().filter_map(Ty::head).collect();
        names.sort();
        let name = names.join("Or");
        self.env.declare(&name, refusals);
        self.mint(
            &name,
            vec![],
            &Ty::Choice(refusals.to_vec()),
            Span::default(),
        );
        named(&name)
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

    fn refuses(&self, p: &Passage, name: &str) -> bool {
        p.answers.iter().any(|a| a.head() == Some(name))
    }

    fn passage(
        &self,
        p: &Passage,
        solved: bool,
        out: &mut Vec<ast::Item>,
    ) -> Result<()> {
        p.answers[1..].iter().for_each(|a| self.mint_case(a));
        let name = p.answers[0].head().unwrap_or("Run").to_string();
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
        let as_laws = p.world.is_empty()
            && (self.has_properties(p) || solved && p.laws.iter().all(|l| !l.acts));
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
            def.body.exprs = self.decide(laws.collect::<Result<_>>()?, &st, &self.goal(p))?;
        }
        out.push(ast::Item::Function(def));
        Ok(())
    }

    fn header(&self, p: &Passage, way: Way, name: &str) -> Result<FunctionDef> {
        let span = p.span;
        let inputs: Vec<Ty> = inputs(p).iter().map(ty).collect();
        let entry = p.answers[0].kind == Kind::Int(0);
        let given = match entry {
            true => vec![],
            false => inputs,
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
            let bound = p.bounds.iter().find(|b| {
                matches!(&b.kind, Kind::Of(_, of) if of.iter().any(|x| x.head() == Some(&l)))
            });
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
        let is_operation = p.answers[0].head().is_some_and(|n| self.operations.contains(n));
        if is_operation {
            goal[0] = self.env.body(&goal[0]).unwrap_or(goal[0].clone());
        }
        goal
    }

    /// The laws of a passage whose body the solver finds.
    fn equations(
        &self,
        p: &Passage,
        name: &str,
        out: &mut Vec<ast::Item>,
    ) -> Result<()> {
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
            let laws = laws.into_iter().map(|law| match property {
                true => Cased::said(law),
                false => Cased::new(self, p, law),
            });
            let mut body = self.decide(laws.collect::<Result<_>>()?, &st, &goal)?;
            let right = body.pop().expect("a law says something");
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
        let (value, from) = self.value(node, st)?;
        Ok(self.coerce(value, &from, want, node.span))
    }

    /// A value of type `from` where a `want` is expected.
    pub fn coerce(&self, value: Expr, from: &Ty, want: &Ty, span: Span) -> Expr {
        let (given, wanted) = (self.env.may(from), self.env.may(want));
        match (given, wanted) {
            (_, None) if *want == Ty::Unknown || from == want => value,
            (Some(answers), None) => {
                self.coerce(climbing(value, span), &answers[0], want, span)
            }
            (None, None) => {
                let fit = self.env.fit(from, want, &mut Default::default());
                match (fit, want.head()) {
                    // A text in a law is the value itself, and a passage by
                    // the name would answer instead of naming it.
                    (Some((_, Fit::Called)), Some(name))
                        if !matches!(value, Expr::Lambda { .. })
                            && !self.is_written(&value)
                            && self.env.taken(name, std::slice::from_ref(from)).is_none() =>
                    {
                        self.relabel(value, name, span)
                    }
                    _ => value,
                }
            }
            (Some(given), Some(wanted)) => {
                if given.len() == wanted.len()
                    && given.iter().zip(&wanted).all(|(a, b)| self.is_a(a, b))
                {
                    return value;
                }
                let climbed = climbing(value, span);
                self.coerce(climbed, &given[0], want, span)
            }
            (None, Some(wanted)) => {
                let side = { wanted.iter() }
                    .position(|w| w == from)
                    .or_else(|| wanted.iter().position(|w| self.is_a(from, w)))
                    .unwrap_or(0);
                let value = match side {
                    0 => self.coerce(value, from, &wanted[0], span),
                    _ => value,
                };
                self.wrapped(value, &wanted, side, span)
            }
        }
    }

    /// Whether `value` is a text that a law writes.
    fn is_written(&self, value: &Expr) -> bool {
        self.in_law.get() && matches!(value, Expr::StringLit { .. } | Expr::FormatLit { .. })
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

    /// `value` as a `name`.
    pub fn relabel(&self, value: Expr, name: &str, span: Span) -> Expr {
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
                    type_args: args
                        .iter()
                        .map(|a| self.core_ty(&ty(a), span))
                        .collect(),
                    args: vec![],
                    span,
                },
                _ => return wrong("only a type is empty".into(), span),
            },
            Kind::Int(value) => Expr::IntLit {
                value: *value,
                span,
            },
            Kind::Float(value) => Expr::FloatLit {
                value: *value,
                span,
            },
            Kind::Measure(..) => return wrong("this unit has no type yet".into(), span),
            Kind::Text(pieces) => match &pieces[..] {
                [] => Expr::StringLit {
                    value: String::new(),
                    span,
                },
                [Piece::Raw(text)] => Expr::StringLit {
                    value: text.clone(),
                    span,
                },
                // Any two texts, one after the other.
                pieces if self.in_law.get() && pieces.len() > 1 && pieces.iter().all(|p| self.is_any_text(p, st)) => {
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
                pieces => Expr::FormatLit {
                    parts: self.pieces(pieces, st, |p| match p {
                        Ok(text) => ast::FormatLitPart::Static(text),
                        Err(hole) => ast::FormatLitPart::Interp(Box::new(hole)),
                    })?,
                    span,
                },
            },
            Kind::Json(pieces) => Expr::JsonLit {
                parts: self.pieces(pieces, st, |p| match p {
                    Ok(text) => ast::JsonLitPart::Static(text),
                    Err(hole) => ast::JsonLitPart::Interp(Box::new(hole)),
                })?,
                span,
            },
            Kind::Html(pieces) => Expr::HtmlLit {
                parts: self.pieces(pieces, st, |p| match p {
                    Ok(text) => ast::HtmlLitPart::Static(text),
                    Err(hole) => ast::HtmlLitPart::Interp(Box::new(hole)),
                })?,
                span,
            },
            Kind::Called(name, value) => {
                let (value, from) = self.main(value, st)?;
                let as_is = matches!(value, Expr::Lambda { .. }) || self.is_written(&value);
                match as_is || from.head() == Some(name) {
                    true => value,
                    false => self.relabel(value, name, span),
                }
            }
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
            Kind::Then(items) => return self.then(items, span, st),
            Kind::Math(sign, a, b) => {
                let name = match sign {
                    Operation::Difference => "difference",
                    Operation::Product => "product",
                    Operation::Sum => "sum",
                };
                pipe(self.main(a, st)?.0, name, vec![self.main(b, st)?.0], span)
            }
            Kind::Compare(..) | Kind::Or(_) => return Ok((self.fact(node, st)?, named("Bool"))),
            Kind::Passage(p) => {
                let mut inner = st.clone();
                inner.enter(p);
                let laws = p.laws.iter().map(|law| Cased::new(self, p, law));
                let laws = laws.collect::<Result<_>>()?;
                let return_ty = self.core_ty(&answer(&p.answers), span);
                let inputs: Vec<Ty> = inputs(p).iter().map(ty).collect();
                let fields = match self.core_ty(&Ty::And(inputs), span) {
                    TypeExpr::Product { fields, .. } => fields,
                    _ => vec![],
                };
                Expr::Lambda {
                    params: params(fields, span),
                    return_ty,
                    body: block(self.decide(laws, &inner, &goal(p))?, span),
                    span,
                }
            }
            Kind::With(..) | Kind::Without(..) | Kind::Old(_) | Kind::New(_) | Kind::Arrow(..) => {
                return wrong(
                    format!("`{}` is not a value here", printer::line(node)),
                    span,
                )
            }
        };
        Ok((value, is))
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
            Some(answers) => Ok((climbing(value, node.span), answers[0].clone())),
            None => Ok((value, from)),
        }
    }

    fn name(&self, name: &str, node: &Node, st: &State) -> Result<(Expr, Ty)> {
        let span = node.span;
        match self.env.said(name, &st.scope()) {
            Said::Bound(ty) => Ok((st.value(name, span), ty)),
            Said::Constant => Ok((make(&core::name(name), vec![], span), named(name))),
            Said::Part(owner, ty) => {
                let of = st.value(&owner, span);
                Ok((part(of, &core::name(name), span), ty))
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

    fn pieces<T>(
        &self,
        pieces: &[Piece],
        st: &State,
        make: impl Fn(std::result::Result<String, Expr>) -> T,
    ) -> Result<Vec<T>> {
        let mut out = Vec::new();
        for piece in pieces {
            out.push(make(match piece {
                Piece::Raw(text) => Ok(text.clone()),
                Piece::Hole(node) => Err(self.main(node, st)?.0),
            }));
        }
        Ok(out)
    }

    /// `A then B`: texts and lists one after the other, a value on its own
    /// being a list of one.
    fn then(&self, items: &[Node], span: Span, st: &State) -> Result<(Expr, Ty)> {
        let mut values = Vec::new();
        for item in items {
            values.push(self.main(item, st)?);
        }
        let is_text = |ty: &Ty| self.env.root(ty).head() == Some("Text");
        let listed = values.iter().find(|(_, ty)| self.env.item(ty).is_some());
        let whole = match listed {
            Some((_, ty)) => ty.clone(),
            None if is_text(&values[0].1) => named("Text"),
            None => list(values[0].1.clone()),
        };
        // A list of lists: each one written is an item of it.
        let is_whole = |ty: &Ty| match self.env.item(&whole) {
            None => true,
            Some(_) => self.env.item(ty).is_some(),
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
                (Some(out), _) => Some(pipe(
                    out,
                    "joined",
                    vec![make("List", items, span)],
                    span,
                )),
                (None, _) => Some(make("List", items, span)),
            };
        };
        for (value, ty) in values {
            if is_whole(&ty) {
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
            let first = values.remove(0);
            return Ok((pipe(first, &st.spelling(name), values, span), is));
        }
        if let [of] = &tys[..] {
            let of = env.may(of).map_or(of.clone(), |answers| answers[0].clone());
            if env.part(&of, name).is_some() {
                let value = self.main(&args[0], st)?.0;
                return Ok((part(value, &core::name(name), span), is));
            }
        }
        self.answered(name, args, span, st)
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
        if name == "List" && args.len() == 2 {
            // The passage that each item goes through comes after them.
            let each = tys.iter().position(|ty| matches!(env.root(ty), Ty::To(..)));
            if let Some(each) = each {
                let mut values = values(st)?;
                let each = values.remove(each);
                return Ok((pipe(values.remove(0), "List", vec![each], span), is));
            }
        }
        if let Some(taken) = env.taken(name, &tys) {
            let p = &taken.passage.passages[taken.index];
            let mut values = Vec::new();
            // The solver starts a law from the list, or from what the passage
            // gives back changed.
            let given_back = env.chain(&ty(&p.answers[0]));
            let changed = |i: &Node| given_back.iter().any(|t| t.head() == i.head());
            let list = inputs(p).iter().position(|i| i.head() == Some("List"));
            let list = list.or_else(|| inputs(p).iter().position(changed));
            let list = list.filter(|_| self.in_law.get());
            let any = |ty: &Ty| env.body(ty).is_some_and(|body| body.head().is_some_and(is_any));
            for ((i, fit), input) in taken.fills.iter().zip(inputs(p)) {
                let (value, from) = self.value(&args[*i], st)?;
                let wanted = ty(input);
                values.push(match fit {
                    Fit::Called if list.is_some() && any(&wanted) => value,
                    // Among several, only its name tells a text apart.
                    _ if args.len() > 1
                        && self.is_written(&value)
                        && env.known(wanted.head().unwrap_or_default()).ty.is_some() =>
                    {
                        self.relabel(value, wanted.head().unwrap_or_default(), args[*i].span)
                    }
                    // The letters of the header are whatever is given.
                    Fit::Whole if env.may(&wanted).is_none() => value,
                    Fit::Climbs => climbing(value, args[*i].span),
                    _ => self.coerce(value, &from, &wanted, args[*i].span),
                });
            }
            if let Some(list) = list {
                let list = values.remove(list);
                values.insert(0, list);
            }
            if let Some(message) = self.message(p) {
                let state = values.remove(1 - message);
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
            let own = match is_ordered(p) {
                true => "Ord".to_string(),
                false => core::method(name),
            };
            let mut world_values = Vec::new();
            for world in &p.world {
                let name = world.head().unwrap_or_default();
                if !st.world.iter().any(|w| w == name) && !st.open {
                    return wrong(
                        format!("`{name}` is touched here: the header says it, `! {name}`"),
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
            let is_literal = matches!(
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
        if !parts.is_empty() && env.known(name).ty.is_some() {
            let Some((_, fills, _)) = env.filling(&parts, &tys) else {
                return self.rebuilt(name, args, &parts, &tys, span, st);
            };
            let mut values = Vec::new();
            for ((i, _), wanted) in fills.iter().zip(&parts) {
                values.push(self.given(&args[*i], wanted, st)?);
            }
            return Ok((make(&core::name(name), values, span), is));
        }
        if let ("Option", [of]) = (name, args) {
            return Ok((pipe(self.main(of, st)?.0, "Some", vec![], span), is));
        }
        if name == "List" && args.len() < 2 {
            return Ok((make("List", values(st)?, span), is));
        }
        if env.builtin(name, &tys).is_some() {
            let mut values = values(st)?;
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
            return Ok((pipe(first, &core::method(name), values, span), is));
        }
        if let ([arg], [of]) = (args, &tys[..]) {
            if let Some(item) = env.item(of) {
                if env.known(name).ty.is_some() && env.each(name, &item) {
                    return self.each(name, arg, &item, is, span, st);
                }
            }
            let known = env.known(name);
            if known.ty.is_some() || is_primitive(name) || st.open {
                let value = self.main(arg, st)?.0;
                return Ok((self.relabel(value, name, span), is));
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
        let given: Vec<String> = tys.iter().map(|t| format!("`{}`", spelled(t))).collect();
        wrong(
            format!("nothing answers a `{name}` from {}", given.join(" and ")),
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
        let mut values = Vec::new();
        for (arg, given) in args.iter().zip(tys) {
            let wanted = parts.iter().find(|p| p.head() == given.head());
            if wanted.is_none() && self.env.chain(given).iter().all(|t| *t != named(name)) {
                let wanted: Vec<String> = parts.iter().map(|p| format!("`{}`", spelled(p))).collect();
                return wrong(
                    format!(
                        "a `{name}` is made of {}, not of `{}`",
                        wanted.join(" and "),
                        spelled(given)
                    ),
                    arg.span,
                );
            }
            values.push(self.main(arg, st)?.0);
        }
        Ok((make(&core::name(name), values, span), named(name)))
    }

    /// `X(Y)` on a list: the X of each item.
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
        let of = self.env.of(name, std::slice::from_ref(item), &inner.scope());
        let lambda = Expr::Lambda {
            params: params(vec![self.core_ty(&loose(item), span)], span),
            return_ty: self.core_ty(&loose(&of), span),
            body: block(vec![body], span),
            span,
        };
        Ok((pipe(list, "List", vec![lambda], span), ty))
    }

    /// Which input is a message, where a passage gives its other input
    /// back changed.
    fn message(&self, p: &Passage) -> Option<usize> {
        let [a, b] = inputs(p) else { return None };
        let answer = &p.answers[0];
        if p.answers.len() > 1 || matches!(a.kind, Kind::Nth(..)) {
            return None;
        }
        let (state, message, at) = match (a == answer, b == answer) {
            (true, false) => (a, b, 1),
            (false, true) => (b, a, 0),
            _ => return None,
        };
        let name = message.head()?;
        let is_part = self.env.part(&ty(state), name).is_some();
        let known = self.env.known(name).ty.is_some();
        (known && !is_part && !is_primitive(name)).then_some(at)
    }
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
