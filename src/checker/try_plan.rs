//! `?` as a typed dispatch.
//!
//! `x?` dispatches on the union `x` carries. Every variant the
//! enclosing declaration's return type can receive — a variant of its
//! own union with the same name, whose payload the exiting payload
//! reaches along its alias chain — leaves the declaration. Exactly one
//! variant must remain: it continues down the chain with its payload.
//! When the return type can receive every variant, the next step
//! decides instead: the one variant whose payload it takes continues.
//! A payload-less variant also leaves through a constructor the return
//! type declares from it (`None => Hashed`).
//!
//! The pass runs on the loaded module before the checker and records
//! the decision on each `Expr::Try` (`exits`), so the checker and
//! codegen read one answer. On the way it settles each field read on
//! the field its receiver declares. `Result` and `Option` are not named by the
//! rule: they are unions like any other, whose shape the compiler
//! supplies for the canonical ABI.

use super::{
    effective_call_arity, expr_type_name_in_scope, list_elem_type, method_known_via_aliases,
    method_return_type, SymbolTable,
};
use crate::ast::{type_expr_canonical, Block, Expr, Item, LitPart, Module, TypeExpr};
use crate::error::{CanonError, Span};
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

/// The variants a `?` lets leave, and those of them a constructor
/// carries into the return type (`Expr::Try`'s `exits`, `converted`).
type Plan = (Vec<String>, Vec<(String, String)>);

/// What the value of a `?` flows into next.
#[derive(Clone)]
enum Next {
    /// A pipe into `name` (`x? -> Name`) or a field read (`x?.Name`).
    Step(String),
    /// The value is the enclosing body's result, of this type.
    Value(TypeExpr),
    /// A statement: the value is dropped.
    Dropped,
    /// An argument or other operand position; nothing to decide by.
    Operand,
}

struct Planner<'a> {
    symbols: &'a SymbolTable,
    bodies: HashMap<String, TypeExpr>,
    /// Inside a lambda body, which a `?` cannot leave.
    in_lambda: bool,
    errors: Vec<CanonError>,
}

pub fn plan(module: &mut Module) -> Vec<CanonError> {
    let symbols = super::symbols_for_tooling(module);
    let mut planner = Planner::over(module, &symbols);
    for item in &mut module.items {
        if let Item::Function(func) = item {
            if !func.generic_params.is_empty() || func.extern_wasm.is_some() {
                continue;
            }
            let ret = func.return_ty.clone();
            planner.block(&mut func.body, &ret, &ret);
        }
    }
    planner.errors
}

/// The text of what each of `values` gives, where its type has one: of the
/// value the passes read, and of the same as its file writes it. The value
/// asked whether it is a case (`Colour(2) = Red`) is what is shown.
pub fn shown(module: &Module, values: Vec<(Expr, Expr)>) -> Vec<Option<[Expr; 2]>> {
    let symbols = super::symbols_for_tooling(module);
    let planner = Planner::over(module, &symbols);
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

impl<'a> Planner<'a> {
    fn over(module: &Module, symbols: &'a SymbolTable) -> Self {
        let bodies = module.items.iter().filter_map(|item| match item {
            Item::TypeDef(td) if td.generic_params.is_empty() => {
                Some((td.name.name.clone(), td.body.clone()))
            }
            _ => None,
        });
        Planner {
            symbols,
            bodies: bodies.collect(),
            in_lambda: false,
            errors: Vec::new(),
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

    /// A field read names the field its receiver declares. The loader
    /// spells a contested name as the file imports it, but a field is
    /// reached through its record, not imported: `Row.Value` reads the
    /// `Value` that `Row` declares, whichever module that is from.
    fn settle_field(&self, receiver: &Expr, field: &mut String) {
        let bare = |n: &str| n.rsplit('.').next().unwrap_or(n).to_string();
        let recv = expr_type_name_in_scope(receiver, self.symbols);
        let Some(fields) = self.symbols.product_fields.get(&recv) else {
            return;
        };
        if fields.contains(field) {
            return;
        }
        if let Some(declared) = fields.iter().find(|f| bare(f) == bare(field)) {
            *field = declared.clone();
        }
    }

    /// A body whose last expression is a value of `value_ty`, inside a
    /// declaration returning `ret`.
    fn block(&mut self, block: &mut Block, value_ty: &TypeExpr, ret: &TypeExpr) {
        let n = block.exprs.len();
        for (i, expr) in block.exprs.iter_mut().enumerate() {
            let next = if i + 1 == n {
                Next::Value(value_ty.clone())
            } else {
                Next::Dropped
            };
            self.expr(expr, next, ret);
        }
        if let Some(last) = block.exprs.last() {
            self.returned(last, value_ty);
        }
    }

    /// A call that ends a body hands its container back as it is: a
    /// `Result<Read, IoError>` is no `Result<String, IoError>`, since
    /// `Read` is a stream. What `Ok`, `Err` or `Some` builds in place is
    /// the checker's (`check_held`), and so is the outermost name.
    fn returned(&mut self, last: &Expr, declared: &TypeExpr) {
        let (Expr::MethodCall { .. } | Expr::Constructor { .. }) = last else {
            return;
        };
        let Some(found) = self.type_of(last) else {
            return;
        };
        let [built, wanted] = [&found, declared].map(type_expr_canonical);
        if head(&built) == head(&wanted) && !self.stands_for(&found, declared) {
            self.error(
                format!(
                    "the passage gives a `{}`, and this is a `{}`",
                    self.shown(declared),
                    self.shown(&found)
                ),
                last.span(),
            );
        }
    }

    /// `ty` as its reader knows it: what a function gives, for the type
    /// that stands for it.
    fn shown(&self, ty: &TypeExpr) -> String {
        match ty {
            TypeExpr::Named { name, generics, .. } if !generics.is_empty() => {
                let held: Vec<_> = generics.iter().map(|g| self.shown(g)).collect();
                format!("{name}<{}>", held.join(", "))
            }
            _ => {
                let name = type_expr_canonical(ty);
                match self.symbols.aliases.get(&name) {
                    Some(built) if self.symbols.given.contains(&name) => built.clone(),
                    _ => name,
                }
            }
        }
    }

    /// Whether a value of `p` is one of `q` as it stands: a newtype is
    /// laid out as what it names, so two of one root stand for each other.
    fn stands_for(&self, p: &TypeExpr, q: &TypeExpr) -> bool {
        if let (
            TypeExpr::Named {
                name: a,
                generics: x,
                ..
            },
            TypeExpr::Named {
                name: b,
                generics: y,
                ..
            },
        ) = (p, q)
        {
            if a == b && x.len() == y.len() {
                return x.iter().zip(y).all(|(p, q)| self.stands_for(p, q));
            }
        }
        let (p, q) = (type_expr_canonical(p), type_expr_canonical(q));
        let [p, q] = [&p, &q].map(|name| self.symbols.resolve_alias(name));
        let [p, q] = [p, q].map(head);
        p == q || ![p, q].iter().all(|name| self.symbols.knows_type(name))
    }

    fn expr(&mut self, expr: &mut Expr, next: Next, ret: &TypeExpr) {
        match expr {
            Expr::Try {
                inner,
                exits,
                converted,
                span,
            } => {
                if self.in_lambda {
                    self.error(
                        "this may be refused, and a passage written here has nowhere to say it: say what it gives then".to_string(),
                        *span,
                    );
                } else if let Some((planned, through)) = self.decide(inner, &next, ret, *span) {
                    *exits = planned;
                    *converted = through;
                }
                self.expr(inner, Next::Operand, ret);
            }
            Expr::MethodCall {
                receiver,
                method,
                args,
                ..
            } => {
                self.expr(receiver, Next::Step(method.name.clone()), ret);
                for a in args {
                    self.expr(a, Next::Operand, ret);
                }
            }
            Expr::FieldAccess {
                receiver, field, ..
            } => {
                self.expr(receiver, Next::Step(field.name.clone()), ret);
                self.settle_field(receiver, &mut field.name);
            }
            Expr::Constructor { args, .. } => {
                for a in args {
                    self.expr(a, Next::Operand, ret);
                }
            }
            Expr::ProductValue { fields, .. } => {
                for f in fields {
                    self.expr(f, Next::Operand, ret);
                }
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                self.expr(scrutinee, Next::Operand, ret);
                for arm in arms {
                    let arm_ty = arm.return_ty.clone();
                    self.block(&mut arm.body, &arm_ty, ret);
                }
            }
            Expr::Lambda {
                body, return_ty, ..
            } => {
                let outer = std::mem::replace(&mut self.in_lambda, true);
                let value_ty = return_ty.clone();
                self.block(body, &value_ty, ret);
                self.in_lambda = outer;
            }
            Expr::Await { inner, .. } => self.expr(inner, next, ret),
            Expr::FormatLit { parts, .. } => {
                for p in parts {
                    if let LitPart::Interp(e) = p {
                        self.expr(e, Next::Step("String".to_string()), ret);
                    }
                }
            }
            Expr::HtmlLit { parts, .. } => {
                for p in parts {
                    if let LitPart::Interp(e) = p {
                        self.expr(e, Next::Step("Escaped".to_string()), ret);
                    }
                }
            }
            Expr::JsonLit { parts, .. } => {
                for p in parts {
                    if let LitPart::Interp(e) = p {
                        self.expr(e, Next::Step("Encoded".to_string()), ret);
                    }
                }
            }
            Expr::Ident(_)
            | Expr::StringLit { .. }
            | Expr::IntLit { .. }
            | Expr::FloatLit { .. } => {}
        }
    }

    /// The variants of `inner`'s union that leave the declaration.
    fn decide(&mut self, inner: &Expr, next: &Next, ret: &TypeExpr, span: Span) -> Option<Plan> {
        let ty = self.type_of(inner);
        let Some(variants) = ty.as_ref().and_then(|t| self.variants_of(t)) else {
            let shown = ty
                .as_ref()
                .map(type_expr_canonical)
                .unwrap_or_else(|| expr_type_name_in_scope(inner, self.symbols));
            self.error(format!("`{shown}` cannot be refused"), span);
            return None;
        };
        let receiving = self.variants_of(ret).unwrap_or_default();
        let through: Vec<Option<String>> = variants
            .iter()
            .map(|v| self.constructed_as(&receiving, v))
            .collect();
        let leaves = |convert: bool| -> Vec<bool> {
            variants
                .iter()
                .zip(&through)
                .map(|(v, t)| {
                    self.receives(&receiving, v)
                        || self.converts(v, ret)
                        || (convert
                            && (t.is_some()
                                || self.relabels(&receiving, v)
                                || self.falls_back(v, ret)))
                })
                .collect()
        };
        // A constructor carries a payload out only where the variants
        // the return type receives as they are leave more than one
        // behind: `Ok<Execute>` keeps continuing in a declaration
        // returning `Result<Notes, Error>`, `Execute => Notes` or not.
        let plain = leaves(false);
        let convert = plain.iter().filter(|e| !**e).count() > 1;
        let exits = if convert { leaves(true) } else { plain };
        let staying: Vec<&Variant> = variants
            .iter()
            .zip(&exits)
            .filter(|(_, exits)| !**exits)
            .map(|(v, _)| v)
            .collect();
        let ret_shown = type_expr_canonical(ret);
        let continuing = match staying.as_slice() {
            [one] => one.name.clone(),
            [] => {
                let mut taken: Vec<&Variant> = variants
                    .iter()
                    .filter(|v| self.next_takes(next, v))
                    .collect();
                if taken.len() != 1 {
                    let is_asked = |v: &&Variant| matches!(&v.name[..], "Ok" | "Some");
                    taken = variants.iter().filter(is_asked).collect();
                }
                match taken.as_slice() {
                    [one] => one.name.clone(),
                    _ => {
                        self.error(
                            format!(
                                "which answer goes on is not said: the passage gives `{ret_shown}`, and this `{}`",
                                type_expr_canonical(ty.as_ref()?)
                            ),
                            span,
                        );
                        return None;
                    }
                }
            }
            many => {
                let refusals: Vec<String> = many
                    .iter()
                    .filter(|v| !matches!(&v.name[..], "Ok" | "Some"))
                    .map(|v| match (&v.name[..], &v.payload) {
                        ("None", _) => "`Unit`".to_string(),
                        ("Err", Some(payload)) => format!("`{}`", type_expr_canonical(payload)),
                        (name, _) => format!("`{name}`"),
                    })
                    .collect();
                self.error(
                    format!(
                        "this may be {}, and the header does not answer it: say what it gives then",
                        refusals.join(" or ")
                    ),
                    span,
                );
                return None;
            }
        };
        let converted = variants
            .iter()
            .zip(through)
            .filter(|(v, _)| convert && v.name != continuing && !self.receives(&receiving, v))
            .filter_map(|(v, t)| Some((v.name.clone(), t?)))
            .collect();
        Some((
            variants
                .into_iter()
                .filter(|v| v.name != continuing)
                .map(|v| v.name)
                .collect(),
            converted,
        ))
    }

    fn error(&mut self, message: String, span: Span) {
        self.errors.push(CanonError::CheckError { message, span });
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
            Expr::Await { inner, .. } => self.type_of(inner),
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

    /// Whether the return type's variants hold one the same-named
    /// variant `v` can leave as.
    fn receives(&self, receiving: &[Variant], v: &Variant) -> bool {
        receiving.iter().any(|r| {
            r.name == v.name
                && match (&v.payload, &r.payload) {
                    (None, None) => true,
                    (Some(p), Some(q)) => self.fits(p, q),
                    _ => false,
                }
        })
    }

    /// Whether the return type declares a constructor from the
    /// payload-less variant `v` (`None => Hashed`): the variant leaves
    /// through it.
    fn converts(&self, v: &Variant, ret: &TypeExpr) -> bool {
        v.payload.is_none()
            && ret.simple_name().is_some_and(|r| {
                self.symbols
                    .methods
                    .get(&(v.name.clone(), r.to_string()))
                    .is_some_and(|sig| sig.arity == 0)
            })
    }

    /// Whether the return type declares a constructor from `v`'s
    /// payload (`MalformedJson => Todos`): the variant leaves as what
    /// it builds, the payload-carrying twin of `None => Hashed`. A plain
    /// `Text` names no refusal: `Text => Num` says nothing of one.
    fn falls_back(&self, v: &Variant, ret: &TypeExpr) -> bool {
        let (Some(p), Some(r)) = (v.payload.as_ref(), ret.simple_name()) else {
            return false;
        };
        if p.simple_name() == Some("String") {
            return false;
        }
        // Built as the return type itself, not a `Result` of it: the
        // derived `Json => Todos` reader is a step, not a fallback.
        self.symbols
            .methods
            .get(&(type_expr_canonical(p), r.to_string()))
            .is_some_and(|sig| {
                sig.arity == 0 && type_expr_canonical(&sig.returns) == type_expr_canonical(ret)
            })
    }

    /// The type a constructor carries `v`'s payload into, when the
    /// return type's same-named variant holds a payload `v`'s doesn't
    /// reach but a declared constructor builds from it (`Err<Error>`
    /// into `Err<String>` through `Error => String`).
    fn constructed_as(&self, receiving: &[Variant], v: &Variant) -> Option<String> {
        let p = type_expr_canonical(v.payload.as_ref()?);
        receiving.iter().find_map(|r| {
            let q = type_expr_canonical(r.payload.as_ref()?);
            (r.name == v.name
                && self
                    .symbols
                    .methods
                    .get(&(p.clone(), q.clone()))
                    .is_some_and(|sig| sig.arity == 0))
            .then_some(q)
        })
    }

    /// The return type's same-named variant holds a newtype reaching
    /// `v`'s payload along its alias chain: the payload leaves relabelled
    /// (`Err<String>` as `Err<MalformedJson>`, with `MalformedJson =
    /// String`).
    fn relabels(&self, receiving: &[Variant], v: &Variant) -> bool {
        let Some(p) = v.payload.as_ref() else {
            return false;
        };
        receiving.iter().any(|r| {
            r.name == v.name
                && r.payload.as_ref().is_some_and(|q| {
                    !matches!(q, TypeExpr::Union { .. })
                        && type_expr_canonical(q) != UNKNOWN
                        && type_expr_canonical(p) != UNKNOWN
                        && self.fits(q, p)
                })
        })
    }

    /// `p` is `q`, or reaches it along its alias chain (`IoError` →
    /// `String`).
    fn fits(&self, p: &TypeExpr, q: &TypeExpr) -> bool {
        if let TypeExpr::Union { variants, .. } = q {
            return variants.iter().any(|v| self.fits(p, v));
        }
        let (p, q) = (type_expr_canonical(p), type_expr_canonical(q));
        if p == UNKNOWN || q == UNKNOWN {
            return true;
        }
        let mut current = p.as_str();
        for _ in 0..20 {
            if current == q {
                return true;
            }
            match self.symbols.aliases.get(current) {
                Some(next) => current = next,
                None => return false,
            }
        }
        false
    }

    /// Whether what follows the `?` takes `v`'s payload.
    fn next_takes(&self, next: &Next, v: &Variant) -> bool {
        let payload = v
            .payload
            .as_ref()
            .map(type_expr_canonical)
            .unwrap_or_else(|| "Unit".to_string());
        match next {
            Next::Operand => false,
            Next::Dropped => self.symbols.resolve_alias(&payload) == "Unit",
            Next::Value(ty) => self.fits(&named(&payload, Vec::new()), ty),
            Next::Step(step) => {
                let mut current = payload.as_str();
                for _ in 0..20 {
                    if current == step
                        || self
                            .symbols
                            .methods
                            .contains_key(&(current.to_string(), step.clone()))
                        || self.symbols.message_sig(current, step).is_some()
                        || method_return_type(current, step) != "<unknown>"
                    {
                        return true;
                    }
                    match self.symbols.aliases.get(current) {
                        Some(next) => current = next,
                        None => return false,
                    }
                }
                false
            }
        }
    }
}

/// `List` for `List<Int>`.
fn head(name: &str) -> &str {
    name.split('<').next().unwrap_or(name)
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
