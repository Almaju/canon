//! The text of a value that a failing example shows: what its type says of
//! it, or its cases and their parts.

use super::{
    effective_call_arity, expr_type_name_in_scope, list_elem_type, method_known_via_aliases,
    method_return_type, SymbolTable,
};
use crate::ast::{type_expr_canonical, Expr, Item, Module, TypeExpr};
use crate::error::Span;
use crate::made;
use std::collections::HashMap;

/// The payload of a literal variant's absent side (`Ok(42)` has no
/// `Err` payload to type).
const UNKNOWN: &str = "<unknown>";

/// A union variant: its name and the payload type it carries (`None`
/// for a zero-data variant like `None`).
struct Variant {
    name: String,
    payload: Option<TypeExpr>,
}

struct Teller<'a> {
    symbols: &'a SymbolTable,
    bodies: HashMap<String, TypeExpr>,
}

/// The text of what each of `values` gives, where its type has one: of the
/// value the passes read, and of the same as its file writes it. The value
/// asked whether it is a case (`Colour(2) = Red`) is what is shown.
pub fn shown(module: &Module, values: Vec<(Expr, Expr)>) -> Vec<Option<[Expr; 2]>> {
    let symbols = super::symbol_table(module);
    let planner = Teller::over(module, &symbols);
    let asked = |value| match value {
        Expr::Match { scrutinee, .. } => *scrutinee,
        value => value,
    };
    let of_value = |(read, written)| {
        let read = asked(read);
        let ty = planner.type_of(&read)?;
        let told = |value| {
            let told = planner.told(value, &ty, 3)?;
            Some(crate::syntax::core::answering(told, &made::ty("String")))
        };
        Some([told(read)?, told(asked(written))?])
    };
    values.into_iter().map(of_value).collect()
}

impl<'a> Teller<'a> {
    fn over(module: &Module, symbols: &'a SymbolTable) -> Self {
        let bodies = module.items.iter().filter_map(|item| match item {
            Item::TypeDef(td) if td.generic_params.is_empty() => {
                Some((td.name.name.clone(), td.body.clone()))
            }
            _ => None,
        });
        Teller {
            symbols,
            bodies: bodies.collect(),
        }
    }

    /// The text of `value`, a `ty`, its cases told `depth` types deep.
    fn told(&self, value: Expr, ty: &TypeExpr, depth: usize) -> Option<Expr> {
        let depth = depth.checked_sub(1)?;
        let name = type_expr_canonical(ty);
        match self.symbols.resolve_alias(&name) {
            "Bool" => return Some(value.choosing(made::text("False"), made::text("True"))),
            "Int" | "Float" => return Some(value.to("String")),
            "String" => {
                let quote = || made::raw("\"");
                return Some(made::phrase(vec![quote(), made::hole(value), quote()]));
            }
            _ if method_known_via_aliases(&name, "String", 0, self.symbols) => {
                return Some(value.to("String"));
            }
            _ => {}
        }
        let arms = self.variants_of(ty)?.into_iter().map(|v| {
            let called = |name: &str| made::text(crate::syntax::written(name));
            let held = v.payload.as_ref().and_then(TypeExpr::simple_name);
            let said = v.payload.as_ref().zip(held);
            let said = said.and_then(|(of, held)| self.told(made::var(held), of, depth));
            Some(match (&v.name[..], &v.payload) {
                ("None", _) => made::arm(made::ty("None"), made::text("Nothing")),
                ("Err", Some(of)) => made::arm(made::of("Err", vec![of.clone()]), called(held?)),
                (name @ ("Ok" | "Some"), Some(of)) => {
                    let said = said.or_else(|| held.map(called))?;
                    made::arm(made::of(name, vec![of.clone()]), said)
                }
                (name, _) => made::arm(made::ty(name), said.unwrap_or_else(|| called(name))),
            })
        });
        Some(value.told(arms.collect::<Option<_>>()?))
    }

    /// The full type of a `?`'s operand, as far as signatures say.
    fn type_of(&self, expr: &Expr) -> Option<TypeExpr> {
        let symbols = self.symbols;
        // A member keyed by the receiver's type or one of its aliases; a
        // generic receiver (`Stream`) matches its applications
        // (`Stream<String>`). With the call's `arity` known, a family
        // with no member taking that many inputs relabels instead
        // (`body -> Reply` beside `Body * Endpoint => Reply`), as the
        // checker types it.
        let walk = |start: &str, name: &str, arity: Option<usize>| -> Option<TypeExpr> {
            let mut current = start.to_string();
            for _ in 0..20 {
                let key = (current.clone(), name.to_string());
                if symbols.types.contains(name)
                    && arity.is_some_and(|a| {
                        symbols
                            .member_arities
                            .get(&key)
                            .is_some_and(|arities| !arities.contains(&a))
                    })
                {
                    return Some(named(name, Vec::new()));
                }
                if let Some(sig) = symbols.methods.get(&key) {
                    return Some(sig.returns.clone());
                }
                let applied = format!("{current}<");
                if let Some(((_, _), sig)) = symbols
                    .methods
                    .iter()
                    .find(|((recv, n), _)| n == name && recv.starts_with(&applied))
                {
                    return Some(sig.returns.clone());
                }
                current = symbols.aliases.get(&current)?.clone();
            }
            None
        };
        match expr {
            Expr::Constructor { name, args, .. } => {
                // A literal variant: the other side's payload is never
                // there, so any type stands for it.
                let arg = || match args.first() {
                    Some(a) => self
                        .type_of(a)
                        .unwrap_or_else(|| named(UNKNOWN, Vec::new())),
                    None => named("Unit", Vec::new()),
                };
                let unknown = || named(UNKNOWN, Vec::new());
                match name.name.as_str() {
                    "Ok" => return Some(named("Result", vec![arg(), unknown()])),
                    "Err" => return Some(named("Result", vec![unknown(), arg()])),
                    "Some" => return Some(named("Option", vec![arg()])),
                    "None" => return Some(named("Option", vec![unknown()])),
                    _ => {}
                }
                if let Some(sig) = symbols.free_funcs.get(&name.name) {
                    return Some(sig.returns.clone());
                }
                if let Some(arg) = args.first() {
                    if let Some(t) = walk(&expr_type_name_in_scope(arg, symbols), &name.name, None)
                    {
                        return Some(t);
                    }
                }
                if let Some(sig) = symbols.methods.get(&(name.name.clone(), "Self".into())) {
                    return Some(sig.returns.clone());
                }
                Some(named(&name.name, Vec::new()))
            }
            Expr::MethodCall {
                receiver,
                method,
                args,
                ..
            } => {
                if matches!(
                    crate::ast::builtin_method_alias(&method.name),
                    Some("get" | "first")
                ) {
                    if let Some(elem) = list_elem_type(receiver, symbols) {
                        return Some(named("Option", vec![named(&elem, Vec::new())]));
                    }
                }
                if let Some(sig) = symbols.functions.get(&method.name) {
                    if crate::ast::applies_function(&method.name, args) {
                        return Some(sig.returns.clone());
                    }
                }
                let recv = expr_type_name_in_scope(receiver, symbols);
                if crate::ast::builtin_method_alias(&method.name) == Some("byteAt")
                    && symbols.resolve_alias(&recv) == "String"
                {
                    return Some(named("Option", vec![named("Byte", Vec::new())]));
                }
                if let Some(sig) = symbols.message_sig(&recv, &method.name) {
                    return Some(sig.returns.clone());
                }
                if let Some(t) = walk(&recv, &method.name, Some(effective_call_arity(args))) {
                    return Some(t);
                }
                // A pipe into a type the value shares a root with is a
                // relabel; only otherwise is the family's own member
                // what runs.
                if symbols.resolve_alias(&recv) == symbols.resolve_alias(&method.name) {
                    return Some(named(&method.name, Vec::new()));
                }
                if let Some(sig) = symbols.methods.get(&(method.name.clone(), "Self".into())) {
                    return Some(sig.returns.clone());
                }
                let builtin = method_return_type(&recv, &method.name);
                if builtin != "<unknown>" {
                    return Some(named(&builtin, Vec::new()));
                }
                Some(named(&expr_type_name_in_scope(expr, symbols), Vec::new()))
            }
            Expr::Match { arms, .. } => arms.first().map(|a| a.return_ty.clone()),
            other => Some(named(&expr_type_name_in_scope(other, symbols), Vec::new())),
        }
    }

    /// A type's variants, through its aliases; `None` when it isn't a
    /// union whose values are a tagged cell.
    fn variants_of(&self, ty: &TypeExpr) -> Option<Vec<Variant>> {
        self.variants_within(ty, self.bodies.len())
    }

    /// `variants_of`, walking at most `steps` aliases: an alias cycle
    /// (`Int = Int`) has no variants rather than no end.
    fn variants_within(&self, ty: &TypeExpr, steps: usize) -> Option<Vec<Variant>> {
        let steps = steps.checked_sub(1)?;
        let TypeExpr::Named { name, generics, .. } = ty else {
            return None;
        };
        match (name.as_str(), generics.as_slice()) {
            ("Result", [ok, err]) => {
                return Some(vec![
                    variant("Err", Some(err.clone())),
                    variant("Ok", Some(ok.clone())),
                ])
            }
            ("Option", [some]) => {
                return Some(vec![
                    variant("None", None),
                    variant("Some", Some(some.clone())),
                ])
            }
            _ => {}
        }
        if !generics.is_empty() {
            return self.variants_within(&named(&type_expr_canonical(ty), Vec::new()), steps);
        }
        match self.bodies.get(name)? {
            TypeExpr::Union { variants, .. } => Some(
                variants
                    .iter()
                    .filter_map(|v| {
                        let n = v.simple_name()?;
                        let payload = self.bodies.contains_key(n).then(|| v.clone());
                        Some(variant(n, payload))
                    })
                    .collect(),
            ),
            body @ TypeExpr::Named { .. } => self.variants_within(&body.clone(), steps),
            _ => None,
        }
    }
}

fn variant(name: &str, payload: Option<TypeExpr>) -> Variant {
    Variant {
        name: name.to_string(),
        payload,
    }
}

fn named(name: &str, generics: Vec<TypeExpr>) -> TypeExpr {
    TypeExpr::Named {
        name: name.to_string(),
        generics,
        span: Span::default(),
    }
}
