//! What is wrong in a loaded program, asked of `canonc`: its `Ruling`
//! (`canonc/src/checked/ruling.can`) reads the program packed, and answers
//! with the number of the declaration and, behind each dot, the number of
//! the piece in the one it is in: `4.2` is the second input of the fourth
//! declaration, and `4.0` its answer.

use crate::ast::*;
use crate::error::{CanonError, Span};
use crate::packed::packed;
use std::collections::{BTreeSet, HashMap};
use wit_parser::Resolve;

/// What a server answers, and what stands ahead of a program's own.
const ANSWER: &str = "Response";
const APART: &str = "own.";

/// What `canonc` says is wrong in `module`, whose own items start at
/// `start`; one with no entry is no error in a `library`.
pub fn ruled(module: &Module, start: usize, library: bool) -> Vec<CanonError> {
    let is_said = |item: &Item| matches!(item, Item::Function(f) if f.sides().is_some());
    // What a binding is asked by, and what it gives: `set`, a `Headers`.
    let bound = module.items.iter().filter_map(|item| match item {
        Item::Function(f) if f.extern_wasm.is_some() && f.name.name != "Self" => {
            let given = constructed_type_expr(&f.return_ty)?.simple_name()?;
            Some((&f.name.name[..], given))
        }
        _ => None,
    });
    let bound: HashMap<&str, &str> = bound.collect();
    // What the library's passages say was checked with the library: a program
    // needs only what they take and give.
    let mut items = module.items.clone();
    // A type of the program that has the name of what an entry answers is
    // not that answer.
    let is_answer = |item: &Item| matches!(item, Item::TypeDef(t) if t.name.name == ANSWER && !crate::loader::is_library(t.span.file));
    let apart = items.iter().any(is_answer);
    for (n, item) in items.iter_mut().enumerate() {
        if apart {
            rename_by(item, &|name, _| {
                (name == ANSWER).then(|| format!("{APART}{name}"))
            });
        }
        if let Item::Function(f) = item {
            if n < start && f.sides().is_none() && crate::loader::is_library(f.span.file) {
                f.body.exprs.clear();
            }
            unified(f);
            f.body.exprs.iter_mut().for_each(|e| asked(e, &bound));
        }
    }
    let (imported, own) = items.split_at(start);
    let (abroad, imported): (Vec<&Item>, Vec<&Item>) = imported.iter().partition(|i| is_said(i));
    let (equations, own): (Vec<&Item>, Vec<&Item>) = own.iter().partition(|i| is_said(i));
    let pack = |items: &[&Item]| {
        let items = items.iter().map(|item| match item {
            Item::Function(f) => Item::Function(written(f.clone())),
            item => Item::clone(item),
        });
        packed(&Module {
            imports: Vec::new(),
            items: items.collect(),
            span: module.span,
            wit: None,
        })
    };
    let operations = items.iter().filter_map(|item| match item {
        Item::TypeDef(t) if t.function => Some(&t.name.name[..]),
        _ => None,
    });
    let every = [&imported[..], &own, &equations, &abroad].concat();
    let bindings = every.iter().enumerate().filter_map(|(n, item)| match item {
        Item::Function(f) => Some(format!("{} {}", n + 1, f.extern_wasm.as_ref()?.path)),
        Item::TypeDef(_) => None,
    });
    let bindings: Vec<String> = bindings.collect();
    let mut capabilities: Vec<String> = super::capabilities(&module.items).into_iter().collect();
    capabilities.sort();
    let parts = [
        pack(&abroad),
        Some(capabilities.join(" ")),
        pack(&equations),
        pack(&imported),
        Some(if library { "library" } else { "" }.to_string()),
        Some(
            crate::loader::prelude_names()
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        Some(bindings.join(" ")),
        Some(operations.collect::<Vec<_>>().join(" ")),
        pack(&own),
        Some(include_str!("../canon_packages.txt").to_string()),
    ];
    let parts: Option<Vec<String>> = parts.into_iter().collect();
    let interfaces = interfaces(super::wit(module), &bindings);
    let brief = parts.map(|parts| {
        let parts = parts.iter().chain(&interfaces);
        parts.map(|part| format!("{}:{part}", part.len())).collect()
    });
    let ruling = brief.and_then(|brief| crate::codegen::canonc::said("ruling", brief));
    let error = |message: String, span| CanonError::CheckError { message, span };
    let Some(ruling) = ruling else {
        let message = "the checker stopped on this program".to_string();
        return vec![error(message, module.span)];
    };
    let mut places = Places::default();
    for (n, item) in every.into_iter().enumerate() {
        places.item(item, &(n + 1).to_string());
    }
    let faults = ruling.lines().filter_map(|line| line.split_once(' '));
    faults
        .map(|(place, message)| {
            let span = places.0.get(place).copied().unwrap_or(module.span);
            error(message.replace(APART, ""), span)
        })
        .collect()
}

/// The WIT of what `bindings` import, and of the types it names.
pub(crate) fn interfaces(resolve: &Resolve, bindings: &[String]) -> Option<String> {
    let of = |(id, _): &(wit_parser::InterfaceId, &wit_parser::Interface)| {
        let home = resolve.id_of(*id);
        home.is_some_and(|home| bindings.iter().any(|b| b.contains(&format!(" {home}#"))))
    };
    let mut wanted: Vec<_> = resolve
        .interfaces
        .iter()
        .filter(of)
        .map(|(id, _)| id)
        .collect();
    let mut seen = BTreeSet::new();
    let mut packages = Vec::new();
    while let Some(id) = wanted.pop() {
        if seen.insert(id) {
            wanted.extend(resolve.interface_direct_deps(id));
            packages.extend(resolve.interfaces[id].package);
        }
    }
    packages.sort();
    packages.dedup();
    let (first, others) = packages.split_first()?;
    let mut printer = wit_component::WitPrinter::default();
    printer.emit_docs(false);
    printer.print(resolve, *first, others).ok()?;
    Some(printer.output.into())
}

/// `f` as `canonc` has every passage: its inputs one by one, under the type
/// it constructs, or free for an entry.
pub(crate) fn unified(f: &mut FunctionDef) {
    if f.sides().is_none() && f.name.name != "Self" {
        if let Some(first) = f.receiver.take() {
            let param = Param {
                ty: named(&first.name, first.span),
                span: first.span,
            };
            f.params.insert(0, param);
        }
    }
    answering(f);
    let inputs = std::mem::take(&mut f.params).into_iter();
    f.params = inputs
        .flat_map(|p| match p.ty {
            TypeExpr::Product { fields, .. } => fields,
            ty => vec![ty],
        })
        .map(|ty| Param {
            span: ty.span(),
            ty,
        })
        .collect();
}

/// Names `f` after what it answers.
fn answering(f: &mut FunctionDef) {
    if f.sides().is_some() {
        return;
    }
    let Some(TypeExpr::Named { name, .. }) = constructed_type_expr(&f.return_ty) else {
        return;
    };
    let span = f.name.span;
    let ident = |name: &str| Ident {
        name: name.to_string(),
        span,
    };
    let entry = entry_world_of(&f.return_ty).filter(|_| f.extern_wasm.is_none());
    (f.receiver, f.name) = match entry {
        Some(EntryWorld::Cli) => (None, ident("main")),
        Some(EntryWorld::Http) => (None, ident("Response")),
        None => (Some(ident(name)), ident("Self")),
    };
    // A page and a key are looked for under what they are from.
    if let ("Html" | "JsonKey", [Param { ty, .. }]) = (&name[..], &f.params[..]) {
        if let TypeExpr::Named { name: from, .. } = ty {
            let from = Ident {
                name: from.clone(),
                span: ty.span(),
            };
            (f.receiver, f.name, f.params) = (Some(from), ident(name), Vec::new());
        }
    }
}

fn named(name: &str, span: Span) -> TypeExpr {
    TypeExpr::Named {
        name: name.to_string(),
        generics: Vec::new(),
        span,
    }
}

/// `f` as a source writes it, for the packer: what a binding waits for is
/// its answer, and it has no body. A law and an example are passages from
/// their inputs to what they say.
pub(crate) fn written(mut f: FunctionDef) -> FunctionDef {
    if f.sides().is_some() {
        f.name.name = "Self".to_string();
    }
    let from = f.receiver.take().filter(|_| f.name.name != "Self");
    f.params.extend(from.map(|r| Param {
        ty: named(&r.name, r.span),
        span: r.span,
    }));
    f.anonymous = true;
    if f.extern_wasm.as_ref().is_some_and(|e| e.is_async) {
        f.return_ty = TypeExpr::Named {
            name: "Future".to_string(),
            generics: vec![f.return_ty.clone()],
            span: f.return_ty.span(),
        };
    }
    f
}

#[derive(Default)]
pub(crate) struct Places(pub(crate) HashMap<String, Span>);

/// Where the type an answer constructs is.
fn made(ty: &TypeExpr, place: &str) -> String {
    match ty {
        TypeExpr::Named { name, generics, .. }
            if matches!(&name[..], "Option" | "Result") && !generics.is_empty() =>
        {
            made(&generics[0], &format!("{place}.1"))
        }
        _ => place.to_string(),
    }
}

/// The inputs `of` a passage, those written together one by one.
fn inputs<'a>(of: impl Iterator<Item = &'a TypeExpr>) -> Vec<TypeExpr> {
    let each = of.flat_map(|ty| match ty {
        TypeExpr::Product { fields, .. } => &fields[..],
        ty => std::slice::from_ref(ty),
    });
    each.cloned().collect()
}

impl Places {
    fn see(&mut self, span: &Span, place: &str) {
        self.0.entry(place.to_string()).or_insert(*span);
    }

    pub(crate) fn item(&mut self, item: &Item, place: &str) {
        match item {
            Item::TypeDef(t) => {
                self.see(&t.span, place);
                self.see(&t.name.span, place);
                self.see(&t.body.span(), place);
                let letters = t.generic_params.iter();
                letters.for_each(|g| self.see(&g.span, place));
                self.see(&t.name.span, &format!("{place}.name"));
                match &t.body {
                    TypeExpr::Union { variants: of, .. } | TypeExpr::Product { fields: of, .. } => {
                        self.types(of, place)
                    }
                    TypeExpr::Function {
                        params, return_ty, ..
                    } => {
                        self.types(&inputs(params.iter()), place);
                        self.ty(return_ty, &format!("{place}.0"));
                    }
                    body => self.ty(body, &format!("{place}.1")),
                }
            }
            Item::Function(f) => {
                let answer = format!("{place}.0");
                self.see(&f.span, place);
                self.ty(&f.return_ty, &answer);
                self.see(&f.name.span, &answer);
                self.see(&f.name.span, &format!("{place}.name"));
                for g in &f.generic_params {
                    self.see(&g.span, &format!("{place}.{}", g.name.name));
                }
                f.receiver.iter().for_each(|r| {
                    let at = match &f.name.name[..] {
                        "Self" => made(&f.return_ty, &answer),
                        _ => format!("{place}.1"),
                    };
                    self.see(&r.span, &at)
                });
                for (n, p) in f.params.iter().enumerate() {
                    self.see(&p.span, &format!("{place}.{}", n + 1));
                    self.ty(&p.ty, &format!("{place}.{}", n + 1));
                }
                // One with no input is packed with a lone `Unit`.
                self.body(&f.body, place, f.params.len().max(1));
            }
        }
    }

    fn types(&mut self, types: &[TypeExpr], place: &str) {
        for (n, ty) in types.iter().enumerate() {
            self.ty(ty, &format!("{place}.{}", n + 1));
        }
    }

    fn ty(&mut self, ty: &TypeExpr, place: &str) {
        self.see(&ty.span(), place);
        match ty {
            TypeExpr::Named { generics, .. } => self.types(generics, place),
            TypeExpr::Repeat { ty, .. } => self.ty(ty, place),
            TypeExpr::Product { fields, .. } => self.types(fields, place),
            _ => {}
        }
    }

    fn body(&mut self, body: &Block, place: &str, before: usize) {
        self.see(&body.span, place);
        self.exprs(body.exprs.iter(), place, before);
    }

    fn exprs<'a>(&mut self, of: impl Iterator<Item = &'a Expr>, place: &str, before: usize) {
        for (n, e) in of.enumerate() {
            self.expr(e, &format!("{place}.{}", before + n + 1));
        }
    }

    /// Where what `place` holds goes on to: its last step.
    fn expr(&mut self, e: &Expr, place: &str) -> usize {
        let step = |n: usize| format!("{place}.{n}");
        match e {
            Expr::MethodCall {
                receiver,
                method,
                type_args,
                args,
                span,
                ..
            } => {
                let n = self.expr(receiver, place) + 1;
                self.see(span, &step(n));
                self.see(&method.span, &step(n));
                self.types(type_args, &step(n));
                self.given(args, &step(n));
                n
            }
            Expr::Match {
                scrutinee,
                arms,
                span,
            } => {
                let n = self.expr(scrutinee, place) + 1;
                self.see(span, &step(n));
                for (k, arm) in arms.iter().enumerate() {
                    let at = format!("{}.{}", step(n), k + 1);
                    self.see(&arm.span, &at);
                    self.ty(&arm.param_ty, &format!("{at}.0"));
                    self.ty(&arm.return_ty, &format!("{at}.1"));
                    self.body(&arm.body, &at, 1);
                }
                n
            }
            Expr::Try { inner, span, .. } => {
                let n = self.expr(inner, place) + 1;
                self.see(span, &step(n));
                n
            }
            Expr::FieldAccess {
                receiver,
                field,
                span,
            } => {
                let n = self.expr(receiver, place) + 1;
                self.see(span, &step(n));
                self.see(&field.span, &step(n));
                n
            }
            first => {
                self.see(&first.span(), &step(0));
                match first {
                    Expr::Constructor {
                        name,
                        type_args,
                        args,
                        ..
                    } => {
                        self.see(&name.span, &step(0));
                        self.types(type_args, &step(0));
                        self.given(args, &step(0));
                    }
                    Expr::Lambda {
                        params,
                        return_ty,
                        body,
                        ..
                    } => {
                        let inputs = inputs(params.iter().map(|p| &p.ty));
                        self.types(&inputs, &step(0));
                        self.ty(return_ty, &format!("{}.0", step(0)));
                        self.body(body, &step(0), inputs.len());
                    }
                    Expr::JsonLit { parts, .. }
                    | Expr::HtmlLit { parts, .. }
                    | Expr::FormatLit { parts, .. } => {
                        for (k, part) in parts.iter().enumerate() {
                            if let LitPart::Interp(e) = part {
                                self.expr(e, &format!("{}.{}", step(0), k + 1));
                            }
                        }
                    }
                    _ => {}
                }
                0
            }
        }
    }

    fn given(&mut self, args: &[Expr], place: &str) {
        match args {
            [Expr::ProductValue { fields, span }] => {
                self.see(span, place);
                self.exprs(fields.iter(), place, 0);
            }
            args => self.exprs(args.iter(), place, 0),
        }
    }
}

/// Puts the arms of each dispatch in the order they are packed in, and asks
/// each binding by the type it gives.
fn asked(e: &mut Expr, bound: &HashMap<&str, &str>) {
    match e {
        Expr::Match { arms, .. } => arms.sort_by_key(|arm| arm.rank()),
        Expr::MethodCall { method, piped, .. } => {
            if let Some(given) = bound.get(&method.name[..]) {
                (method.name, *piped) = (given.to_string(), true);
            }
        }
        _ => {}
    }
    within(e).into_iter().for_each(|e| asked(e, bound));
}
