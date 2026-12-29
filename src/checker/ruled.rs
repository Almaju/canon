//! What is wrong in a loaded program, asked of `canonc`: its `Ruling`
//! (`canonc/src/checked/ruling.can`) reads its roster, and answers
//! with the number of the declaration and, behind each dot, the number of
//! the piece in the one it is in: `4.2` is the second input of the fourth
//! declaration, and `4.0` its answer.

use crate::ast::*;
use crate::error::{CanonError, Span};
use crate::reading::sheets;
use std::collections::{BTreeSet, HashMap};
use wit_parser::Resolve;

/// What `canonc` says is wrong in the program `roster` holds, which the items
/// of `module` make; one with no entry is no error in a `library`.
pub fn ruled(module: &Module, roster: &str, library: bool) -> Vec<CanonError> {
    let lexicon: Vec<&str> = crate::loader::prelude_names().collect();
    let parts = [
        if library { "library" } else { "" },
        &lexicon.join("\n"),
        include_str!("../canon_packages.txt"),
    ];
    let bindings = module.items.iter().filter_map(|item| match item {
        Item::Function(f) => Some(format!(" {}", f.extern_wasm.as_ref()?.path)),
        Item::TypeDef(_) => None,
    });
    let interfaces = interfaces(super::wit(module), &bindings.collect::<Vec<_>>());
    let question = roster.to_string() + &sheets(parts) + &sheets(interfaces.as_deref());
    match crate::codegen::canonc::said("ruling", question) {
        Some(ruling) => placed(module, &ruling),
        None => vec![CanonError::CheckError {
            message: "the checker stopped on this program".to_string(),
            span: module.span,
        }],
    }
}

/// The faults that `canonc` writes, each behind its place in `module`.
pub(crate) fn placed(module: &Module, faults: &str) -> Vec<CanonError> {
    if faults.is_empty() {
        return Vec::new();
    }
    let mut places = Places::default();
    for (n, item) in module.items.iter().enumerate() {
        places.item(item, &(n + 1).to_string());
    }
    let faults = faults.lines().filter_map(|line| line.split_once(' '));
    faults
        .map(|(place, message)| CanonError::CheckError {
            message: message.to_string(),
            span: places.at(place).unwrap_or(module.span),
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

/// `f` as a source writes it, for the packer: what a binding waits for is
/// its answer. A law and an example are passages from their inputs to what
/// they say.
pub(crate) fn written(mut f: FunctionDef) -> FunctionDef {
    if f.sides().is_some() {
        f.name.name = "Bool".to_string();
    }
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
struct Places(HashMap<String, Span>);

impl Places {
    /// Where `place` is, or what it is in.
    fn at(&self, mut place: &str) -> Option<Span> {
        loop {
            if let Some(span) = self.0.get(place) {
                return Some(*span);
            }
            place = place.rsplit_once('.')?.0;
        }
    }

    fn see(&mut self, span: &Span, place: &str) {
        self.0.entry(place.to_string()).or_insert(*span);
    }

    fn item(&mut self, item: &Item, place: &str) {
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
                        self.types(params, place);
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
                self.types(&f.params, place);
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
                    arm.return_ty
                        .iter()
                        .for_each(|ty| self.ty(ty, &format!("{at}.1")));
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
                        self.types(params, &step(0));
                        self.ty(return_ty, &format!("{}.0", step(0)));
                        self.body(body, &step(0), params.len());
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
