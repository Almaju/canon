//! What a file read as the core declares, seen as the source would write
//! it: the packages still written that way, and the bindings.

use super::core::written;
use super::tree::*;
use super::types::Ty;
use crate::ast::{self, Param, TypeExpr};
use crate::error::Span;

/// The declarations of `items`, their bodies left out.
pub fn declared(items: &[ast::Item]) -> Vec<Item> {
    let each = items.iter().filter_map(|item| match item {
        ast::Item::TypeDef(t) => Some(Item::Type(Type {
            name: written(&t.name.name).to_string(),
            params: t
                .generic_params
                .iter()
                .map(|g| g.name.name.clone())
                .collect(),
            body: node(&t.body, true),
            cond: None,
            span: t.span,
        })),
        ast::Item::Function(f) if f.sides().is_some() => None,
        ast::Item::Function(f) => Some(Item::Passage(header(f))),
    });
    let mut items: Vec<Item> = each.collect();
    operate(&mut items, |p| p.operation.is_some());
    items
}

fn new(kind: Kind) -> Node {
    Node::new(kind, Span::default())
}

fn header(f: &ast::FunctionDef) -> Passage {
    let mut inputs = Vec::new();
    for Param { ty, .. } in &f.params {
        match node(ty, false) {
            Node {
                kind: Kind::And(parts),
                ..
            } => inputs.extend(parts),
            one => inputs.push(one),
        }
    }
    let nothing = |n: &Node| n.kind == Kind::Name("Nothing".to_string());
    inputs.retain(|i| !nothing(i));
    let is_world = |n: &Node| matches!(&n.kind, Kind::Name(name) if WORLD.contains(&&name[..]));
    let mut world = Vec::new();
    if inputs.len() > 1 {
        let (touched, rest): (Vec<_>, Vec<_>) = inputs.into_iter().partition(is_world);
        (world, inputs) = (touched, rest);
    }
    if inputs.is_empty() {
        inputs.push(new(Kind::Name("Nothing".to_string())));
    }
    let answers = match node(&f.return_ty, false).kind {
        Kind::Or(answers) => answers,
        kind => vec![new(kind)],
    };
    let bounds = f.generic_params.iter().filter_map(|g| {
        let bound = g.bound.as_ref()?.simple_name()?;
        let bound = if bound == "Ord" { "Order" } else { bound };
        let of = vec![Node::name(&g.name.name, g.span)];
        Some(new(Kind::Of(written(bound).to_string(), of)))
    });
    Passage {
        inputs,
        answers,
        world,
        bounds: bounds.collect(),
        // Its laws are elsewhere: it is no passage left to each type.
        laws: vec![Law {
            acts: false,
            left: new(Kind::Name("Nothing".to_string())),
            right: None,
            when: None,
            span: f.span,
        }],
        operation: (!f.anonymous && !ast::is_type_name(&f.name.name)).then_some(Ty::Unknown),
        span: f.span,
    }
}

/// What a passage may touch besides its inputs.
const WORLD: [&str; 14] = [
    "Client",
    "Clock",
    "Environment",
    "Errors",
    "Exit",
    "Input",
    "Insecure",
    "InsecureSeed",
    "MonotonicClock",
    "Output",
    "Preopens",
    "Random",
    "TerminalStdin",
    "TerminalStdout",
];

fn node(ty: &TypeExpr, top: bool) -> Node {
    let span = ty.span();
    let all = |of: &[TypeExpr]| of.iter().map(|t| node(t, false)).collect::<Vec<_>>();
    let kind = match ty {
        TypeExpr::Named { name, generics, .. } => match (&name[..], &generics[..]) {
            ("Option", [of]) => {
                let mut answers = answers(node(of, false));
                answers.push(Node::name("Nothing", span));
                Kind::Or(answers)
            }
            ("Result", [of, refusal]) if !top => {
                let mut out = answers(node(of, false));
                out.extend(answers(node(refusal, false)));
                Kind::Or(out)
            }
            (_, []) => Kind::Name(written(name).to_string()),
            _ => Kind::Of(written(name).to_string(), all(generics)),
        },
        TypeExpr::Union { variants, .. } => Kind::Or(all(variants)),
        TypeExpr::Product { fields, .. } => {
            let mut parts = Vec::new();
            for field in fields {
                match (node(field, false).kind, field) {
                    (Kind::And(of), TypeExpr::Repeat { .. }) => parts.extend(of),
                    (kind, _) => parts.push(Node::new(kind, span)),
                }
            }
            Kind::And(parts)
        }
        TypeExpr::Repeat { ty, count, .. } => {
            let of = node(ty, false);
            let each = (1..=*count as u32).map(|n| new(Kind::Nth(Box::new(of.clone()), n)));
            Kind::And(each.collect())
        }
        TypeExpr::Function {
            params, return_ty, ..
        } => {
            let mut inputs = all(params);
            let input = match inputs.len() {
                1 => inputs.remove(0),
                _ => new(Kind::And(inputs)),
            };
            Kind::Arrow(Box::new(input), Box::new(node(return_ty, false)))
        }
    };
    Node::new(kind, span)
}

fn answers(of: Node) -> Vec<Node> {
    match of.kind {
        Kind::Or(answers) => answers,
        kind => vec![Node::new(kind, of.span)],
    }
}
