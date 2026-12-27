//! Where each piece of a program comes from in the source.

use crate::ast::*;
use crate::error::{Span, SOURCE};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

/// `module`, that `file` declares, with each of its pieces told apart from
/// any other.
pub fn numbered(mut module: Module, file: u32) -> Module {
    static LAST: AtomicU32 = AtomicU32::new(0);
    for item in &mut module.items {
        each_item(item, &mut |span| {
            span.file = match span.file & !SOURCE {
                0 => file,
                of => of,
            };
            span.piece = LAST.fetch_add(1, Ordering::Relaxed) + 1;
        });
    }
    module
}

/// Every piece of `item`.
pub fn pieces(mut item: Item) -> Vec<u32> {
    let mut out = Vec::new();
    each_item(&mut item, &mut |span| out.push(span.piece));
    out
}

/// `item` with no place.
pub fn bare(item: &Item) -> Item {
    let mut item = item.clone();
    each_item(&mut item, &mut |span| *span = crate::packed::NOWHERE);
    item
}

/// `body` with no place.
pub fn bare_body(body: &[Expr]) -> Vec<Expr> {
    let mut body = body.to_vec();
    let bare = &mut |span: &mut Span| *span = crate::packed::NOWHERE;
    body.iter_mut().for_each(|e| expr(e, bare));
    body
}

/// Gives the pieces of `found`, the bodies that the laws of `given` ask
/// for, the places they come from. What has no place of its own is where
/// the declaration before it is, or the first one; a part is still the one
/// that the file of its type says.
pub fn placed(found: &mut [Item], given: &[Item]) {
    let places = given.iter().map(|item| {
        let mut spans = Vec::new();
        each_item(&mut item.clone(), &mut |span| spans.push(*span));
        (key(item), spans)
    });
    let mut places: Vec<_> = places.collect();
    let mut last = given[0].span();
    let mut parts = HashMap::new();
    for item in given {
        each_part(&mut item.clone(), &mut |part| {
            parts.insert(part.name.clone(), part.span.file);
        });
    }
    for item in found {
        let this = key(item);
        let at = places.iter().position(|(key, _)| *key == this);
        let mut spans = at.map_or(vec![], |at| places.remove(at).1);
        last = spans.first().copied().unwrap_or(last);
        // What a body holds that the laws do not is of no other file.
        if spans.len() != pieces(item.clone()).len() {
            spans.iter_mut().for_each(|span| span.file = last.file);
        }
        let mut spans = spans.into_iter();
        each_item(item, &mut |span| *span = spans.next().unwrap_or(last));
        each_part(item, &mut |part| {
            part.span.file = *parts.get(&part.name).unwrap_or(&part.span.file);
        });
    }
}

/// Every part that `item` reads.
fn each_part(item: &mut Item, see: &mut dyn FnMut(&mut Ident)) {
    fn each(e: &mut Expr, see: &mut dyn FnMut(&mut Ident)) {
        if let Expr::FieldAccess { field, .. } = e {
            see(field);
        }
        within(e).into_iter().for_each(|e| each(e, see));
    }
    if let Item::Function(f) = item {
        f.body.exprs.iter_mut().for_each(|e| each(e, see));
    }
}

/// What an item is: a function by its header.
fn key(item: &Item) -> Item {
    let mut item = bare(item);
    if let Item::Function(f) = &mut item {
        if f.sides().is_none() {
            f.body.exprs.clear();
        }
    }
    item
}

fn each_item(item: &mut Item, see: &mut dyn FnMut(&mut Span)) {
    match item {
        Item::TypeDef(t) => {
            see(&mut t.span);
            see(&mut t.name.span);
            letters(&mut t.generic_params, see);
            ty(&mut t.body, see);
        }
        Item::Function(f) => {
            see(&mut f.span);
            see(&mut f.name.span);
            f.receiver.iter_mut().for_each(|r| see(&mut r.span));
            letters(&mut f.generic_params, see);
            params(&mut f.params, see);
            ty(&mut f.return_ty, see);
            block(&mut f.body, see);
        }
    }
}

fn letters(letters: &mut [GenericParam], see: &mut dyn FnMut(&mut Span)) {
    for letter in letters {
        see(&mut letter.span);
        see(&mut letter.name.span);
        letter.bound.iter_mut().for_each(|b| ty(b, see));
    }
}

fn params(params: &mut [Param], see: &mut dyn FnMut(&mut Span)) {
    for param in params {
        see(&mut param.span);
        ty(&mut param.ty, see);
    }
}

fn ty(of: &mut TypeExpr, see: &mut dyn FnMut(&mut Span)) {
    match of {
        TypeExpr::Named { generics, span, .. } => {
            see(span);
            generics.iter_mut().for_each(|g| ty(g, see));
        }
        TypeExpr::Union { variants, span } => {
            see(span);
            variants.iter_mut().for_each(|v| ty(v, see));
        }
        TypeExpr::Product { fields, span } => {
            see(span);
            fields.iter_mut().for_each(|f| ty(f, see));
        }
        TypeExpr::Repeat { ty: of, span, .. } => {
            see(span);
            ty(of, see);
        }
        TypeExpr::Function {
            generic_params,
            params,
            return_ty,
            span,
        } => {
            see(span);
            letters(generic_params, see);
            params.iter_mut().for_each(|p| ty(p, see));
            ty(return_ty, see);
        }
    }
}

fn block(of: &mut Block, see: &mut dyn FnMut(&mut Span)) {
    see(&mut of.span);
    of.exprs.iter_mut().for_each(|e| expr(e, see));
}

fn expr(of: &mut Expr, see: &mut dyn FnMut(&mut Span)) {
    let all = |of: &mut Vec<Expr>, see: &mut dyn FnMut(&mut Span)| {
        of.iter_mut().for_each(|e| expr(e, see));
    };
    match of {
        Expr::Ident(ident) => see(&mut ident.span),
        Expr::StringLit { span, .. } | Expr::IntLit { span, .. } | Expr::FloatLit { span, .. } => {
            see(span)
        }
        Expr::Constructor {
            name,
            type_args,
            args,
            span,
        } => {
            see(span);
            see(&mut name.span);
            type_args.iter_mut().for_each(|t| ty(t, see));
            all(args, see);
        }
        Expr::MethodCall {
            receiver,
            method,
            type_args,
            args,
            span,
            ..
        } => {
            see(span);
            see(&mut method.span);
            type_args.iter_mut().for_each(|t| ty(t, see));
            expr(receiver, see);
            all(args, see);
        }
        Expr::Match {
            scrutinee,
            arms,
            span,
        } => {
            see(span);
            expr(scrutinee, see);
            for arm in arms {
                see(&mut arm.span);
                ty(&mut arm.param_ty, see);
                ty(&mut arm.return_ty, see);
                block(&mut arm.body, see);
            }
        }
        Expr::Try { inner, span, .. } | Expr::Await { inner, span } => {
            see(span);
            expr(inner, see);
        }
        Expr::Lambda {
            params: inputs,
            return_ty,
            body,
            span,
        } => {
            see(span);
            params(inputs, see);
            ty(return_ty, see);
            block(body, see);
        }
        Expr::ProductValue { fields, span } => {
            see(span);
            all(fields, see);
        }
        Expr::FieldAccess {
            receiver,
            field,
            span,
        } => {
            see(span);
            see(&mut field.span);
            expr(receiver, see);
        }
        Expr::JsonLit { parts, span } => {
            see(span);
            for part in parts {
                if let LitPart::Interp(e) = part {
                    expr(e, see);
                }
            }
        }
        Expr::HtmlLit { parts, span } => {
            see(span);
            for part in parts {
                if let LitPart::Interp(e) = part {
                    expr(e, see);
                }
            }
        }
        Expr::FormatLit { parts, span } => {
            see(span);
            for part in parts {
                if let LitPart::Interp(e) = part {
                    expr(e, see);
                }
            }
        }
    }
}
