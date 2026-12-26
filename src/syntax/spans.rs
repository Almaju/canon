//! Where a piece of the core comes from in the source.

use crate::ast::*;
use crate::error::Span;
use crate::lexer::Scanner;
use crate::parser::Parser;

/// Each span of `text`, the core of `module`, with the span its piece has
/// in the source.
pub fn pairs(text: &str, module: &mut Module) -> Vec<(usize, usize, Span)> {
    let tokens = Scanner::new(text).scan_tokens().unwrap_or_default();
    let Ok(mut read) = Parser::surface(tokens).parse() else {
        return vec![];
    };
    let mut from = gather(&mut read);
    let mut to = gather(module);
    let mut out = Vec::new();
    for (key, core) in from.drain(..) {
        let Some(at) = to.iter().position(|(k, _)| *k == key) else {
            continue;
        };
        let (_, source) = to.remove(at);
        for (a, b) in core.iter().zip(source) {
            out.push((a.start, a.end, b));
        }
    }
    out
}

/// The spans of each item, by what the item is.
fn gather(module: &mut Module) -> Vec<(String, Vec<Span>)> {
    let items = module.items.iter_mut().map(|item| {
        let key = match &*item {
            Item::Function(f) if f.sides().is_none() => {
                let mut header = f.clone();
                header.body.exprs.clear();
                crate::emit::emit_item(&Item::Function(header))
            }
            item => crate::emit::emit_item(item),
        };
        let mut spans = Vec::new();
        each_item(item, &mut |span| spans.push(*span));
        // The solver writes an operation as a type.
        (key.to_lowercase(), spans)
    });
    items.collect()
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
                if let JsonLitPart::Interp(e) = part {
                    expr(e, see);
                }
            }
        }
        Expr::HtmlLit { parts, span } => {
            see(span);
            for part in parts {
                if let HtmlLitPart::Interp(e) = part {
                    expr(e, see);
                }
            }
        }
        Expr::FormatLit { parts, span } => {
            see(span);
            for part in parts {
                if let FormatLitPart::Interp(e) = part {
                    expr(e, see);
                }
            }
        }
    }
}
