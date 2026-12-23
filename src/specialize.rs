//! Function-typed inputs, compiled away before codegen.
//!
//! A function type (`Keep<T> = (T) => Bool`) has lambdas for values,
//! and codegen has no value of that kind: this pass rewrites the checked
//! module so it never meets one. Each lambda handed to a declaration's
//! function-typed input becomes
//!
//!   - a type of its own, `Lambda#n`, holding what its body reads from
//!     around it (`Unit` when nothing, the one value, or a product);
//!   - a constructor of the lambda's result from that type and the
//!     lambda's inputs, whose body is the lambda's, the captured names
//!     read back from the `Lambda#n` value;
//!
//! and the declaration it was handed to is copied once per lambda, the
//! function-typed input retyped `Lambda#n`: applying it (`T -> Keep`)
//! calls that constructor (`Lambda#n -> Bool(T)`), and passing it on
//! passes the `Lambda#n` value, which specializes the callee in turn.
//! The declarations that take a function type, and the function types,
//! leave the module: every call to them now reaches a copy.
//!
//! Lambdas handed to the list and stream builtins stay where they are:
//! codegen compiles those inline.

use crate::ast::{
    type_expr_canonical, Block, Expr, FormatLitPart, FunctionDef, HtmlLitPart, Ident, Item,
    JsonLitPart, Module, Param, TypeDef, TypeExpr,
};
use crate::error::Span;
use std::collections::{HashMap, HashSet};

/// A lifted lambda: the constructor applying it, and what it captured.
struct Lifted {
    /// The type the lambda's constructor builds (`Bool` for `(T) => Bool`).
    builds: String,
    /// The canonical spelling of its signature, matched against the
    /// function type of the input it fills.
    signature: String,
}

struct Specializer {
    /// The WASI capabilities: a lambda reads one where it stands, as the
    /// entry does, without capturing it.
    capabilities: HashSet<String>,
    /// Function types by name → their canonical spelling.
    function_types: HashMap<String, String>,
    /// Newtypes of a named type → that type, erased from signatures.
    aliases: HashMap<String, TypeExpr>,
    /// The declarations that take a function type, as written.
    takers: Vec<FunctionDef>,
    lifted: Vec<Lifted>,
    /// `(taker index, the Lambda#n filling each function input)` → the
    /// `Built#n` a specialized constructor builds, if it builds one.
    specialized: HashMap<(usize, Vec<usize>), Option<String>>,
    out: Vec<Item>,
}

/// What a call reached.
enum Reached {
    /// A command whose message is the function type: the `Lambda#n`.
    Message(usize),
    /// A specialized constructor: the `Built#n` it builds.
    Built(String),
    Other,
}

fn marker(n: usize) -> String {
    format!("Lambda#{n}")
}

fn marker_index(name: &str) -> Option<usize> {
    name.strip_prefix("Lambda#")?.parse().ok()
}

fn named(name: &str, span: Span) -> TypeExpr {
    TypeExpr::Named {
        name: name.to_string(),
        generics: Vec::new(),
        span,
    }
}

fn ident(name: &str, span: Span) -> Expr {
    Expr::Ident(Ident {
        name: name.to_string(),
        span,
    })
}

/// A function type's spelling with its newtypes erased: a lambda reading
/// `Shift` (`Shift = Int`) fills a function input reading `Int`.
fn lambda_signature(
    params: &[Param],
    return_ty: &TypeExpr,
    span: Span,
    aliases: &HashMap<String, TypeExpr>,
) -> String {
    let erased = |ty: &TypeExpr| {
        let mut ty = ty.clone();
        for _ in 0..20 {
            match &ty {
                TypeExpr::Named { name, generics, .. } if generics.is_empty() => {
                    match aliases.get(name) {
                        Some(body) => ty = body.clone(),
                        None => break,
                    }
                }
                _ => break,
            }
        }
        ty
    };
    type_expr_canonical(&TypeExpr::Function {
        generic_params: Vec::new(),
        params: params.iter().map(|p| erased(&p.ty)).collect(),
        return_ty: Box::new(erased(return_ty)),
        span,
    })
}

/// Where a constructor's return type names what it constructs (`r`):
/// the whole type, or the first argument of the `Result`, `Option` or
/// `Future` wrapping it.
fn constructed_slot<'a>(ty: &'a mut TypeExpr, r: &str) -> Option<&'a mut TypeExpr> {
    let is_it = |t: &TypeExpr| matches!(t, TypeExpr::Named { name, .. } if name == r || type_expr_canonical(t) == r);
    if is_it(ty) {
        return Some(ty);
    }
    match ty {
        TypeExpr::Named { name, generics, .. }
            if matches!(name.as_str(), "Result" | "Option" | "Future") =>
        {
            generics.first_mut().filter(|g| is_it(g))
        }
        _ => None,
    }
}

fn type_name(ty: &TypeExpr) -> Option<String> {
    match ty {
        TypeExpr::Named { .. } => Some(type_expr_canonical(ty)),
        _ => None,
    }
}

/// What a body calls an input: a `List<Int>` is also a `List`.
fn names(ty: &TypeExpr) -> Vec<String> {
    let head = match ty {
        TypeExpr::Named { name, .. } => Some(name.clone()),
        _ => None,
    };
    type_name(ty).into_iter().chain(head).collect()
}

/// A declaration's inputs, its extracted receiver first.
fn input_types(f: &FunctionDef) -> Vec<String> {
    f.receiver
        .iter()
        .filter(|_| f.name.name != "Self")
        .map(|r| r.name.clone())
        .chain(f.params.iter().filter_map(|p| type_name(&p.ty)))
        .collect()
}

/// A call's arguments, one per input: `Retried(MonotonicClock * (Unit)
/// => … { … })` hands its lambda inside the product.
fn spread(args: &mut [Expr]) -> Vec<&mut Expr> {
    match args {
        [Expr::ProductValue { fields, .. }] => fields.iter_mut().collect(),
        _ => args.iter_mut().collect(),
    }
}

/// Rewrites the module so no function type reaches codegen.
pub fn lambdas(module: &Module) -> Module {
    let aliases: HashMap<String, TypeExpr> = module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::TypeDef(td)
                if td.generic_params.is_empty()
                    && matches!(&td.body, TypeExpr::Named { generics, .. } if generics.is_empty()) =>
            {
                Some((td.name.name.clone(), td.body.clone()))
            }
            _ => None,
        })
        .collect();
    let function_types: HashMap<String, String> = module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::TypeDef(td) => match &td.body {
                TypeExpr::Function {
                    params,
                    return_ty,
                    span,
                    ..
                } => {
                    let params: Vec<Param> = params
                        .iter()
                        .map(|ty| Param {
                            ty: ty.clone(),
                            span: *span,
                        })
                        .collect();
                    Some((
                        td.name.name.clone(),
                        lambda_signature(&params, return_ty, *span, &aliases),
                    ))
                }
                _ => None,
            },
            _ => None,
        })
        .collect();
    if function_types.is_empty() {
        return module.clone();
    }
    let takes_function = |f: &FunctionDef| {
        input_types(f)
            .iter()
            .any(|n| function_types.contains_key(n))
    };
    let mut s = Specializer {
        capabilities: crate::checker::capabilities(&module.items),
        takers: module
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Function(f) if takes_function(f) => Some(f.clone()),
                _ => None,
            })
            .collect(),
        function_types: function_types.clone(),
        aliases,
        lifted: Vec::new(),
        specialized: HashMap::new(),
        out: Vec::new(),
    };
    for item in &module.items {
        match item {
            Item::TypeDef(td) if function_types.contains_key(&td.name.name) => {}
            Item::Function(f) if takes_function(f) => {}
            Item::Function(f) => {
                let mut f = f.clone();
                s.block(&mut f.body, &HashMap::new());
                s.out.push(Item::Function(f));
            }
            other => s.out.push(other.clone()),
        }
    }
    Module {
        imports: module.imports.clone(),
        items: s.out,
        span: module.span,
        wit: module.wit.clone(),
    }
}

impl Specializer {
    /// Rewrites a body in which each name of `renamed` (a function-typed
    /// input) now holds the `Lambda#n` value filling it.
    fn block(&mut self, block: &mut Block, renamed: &HashMap<String, usize>) {
        for e in &mut block.exprs {
            self.expr(e, renamed);
        }
    }

    fn expr(&mut self, e: &mut Expr, renamed: &HashMap<String, usize>) {
        match e {
            Expr::Ident(id) => {
                if let Some(&n) = renamed.get(&id.name) {
                    id.name = marker(n);
                }
            }
            Expr::MethodCall {
                receiver,
                method,
                args,
                span,
                ..
            } => {
                self.expr(receiver, renamed);
                for a in args.iter_mut() {
                    self.expr(a, renamed);
                }
                // Applying a function-typed input: `T -> Keep`, the
                // arguments its further inputs.
                if let Some(&n) = renamed.get(&method.name) {
                    let handed_on = args
                        .iter()
                        .any(|a| matches!(a, Expr::Ident(id) if id.name == marker(n)));
                    if !handed_on {
                        let applied = std::mem::replace(receiver.as_mut(), ident("Unit", *span));
                        **receiver = ident(&marker(n), method.span);
                        method.name = self.lifted[n].builds.clone();
                        let mut inputs = vec![applied];
                        match args.as_mut_slice() {
                            [Expr::ProductValue { fields, .. }] => inputs.append(fields),
                            _ => inputs.append(args),
                        }
                        *args = if inputs.len() == 1 {
                            inputs
                        } else {
                            vec![Expr::ProductValue {
                                fields: inputs,
                                span: *span,
                            }]
                        };
                        return;
                    }
                }
                let target = method.name.clone();
                let mut inputs: Vec<&mut Expr> = vec![receiver.as_mut()];
                inputs.extend(spread(args));
                match self.call(&target, inputs) {
                    // A command whose message is the lambda: the call
                    // pipes into the lambda's own type.
                    Some(Reached::Message(n)) => {
                        method.name = marker(n);
                        let built = args.pop().expect("the lambda argument");
                        *args = match built {
                            Expr::Constructor { args, .. } => args,
                            other => vec![other],
                        };
                    }
                    Some(Reached::Built(built)) => method.name = built,
                    Some(Reached::Other) | None => {}
                }
            }
            Expr::Constructor { name, args, .. } => {
                for a in args.iter_mut() {
                    self.expr(a, renamed);
                }
                let target = name.name.clone();
                if let Some(Reached::Built(built)) = self.call(&target, spread(args)) {
                    name.name = built;
                }
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                self.expr(scrutinee, renamed);
                for arm in arms {
                    self.block(&mut arm.body, renamed);
                }
            }
            Expr::Try { inner, .. } | Expr::Await { inner, .. } => self.expr(inner, renamed),
            Expr::Lambda { body, .. } => self.block(body, renamed),
            Expr::ProductValue { fields, .. } => {
                for f in fields {
                    self.expr(f, renamed);
                }
            }
            Expr::FieldAccess { receiver, .. } => self.expr(receiver, renamed),
            Expr::JsonLit { parts, .. } => {
                for p in parts {
                    if let JsonLitPart::Interp(x) = p {
                        self.expr(x, renamed);
                    }
                }
            }
            Expr::HtmlLit { parts, .. } => {
                for p in parts {
                    if let HtmlLitPart::Interp(x) = p {
                        self.expr(x, renamed);
                    }
                }
            }
            Expr::FormatLit { parts, .. } => {
                for p in parts {
                    if let FormatLitPart::Interp(x) = p {
                        self.expr(x, renamed);
                    }
                }
            }
            Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {}
        }
    }

    /// A call to `target` with these inputs (already rewritten). When a
    /// declaration taking a function type is what it reaches, lifts the
    /// lambdas among the inputs, swaps each for its `Lambda#n` value and
    /// specializes the declaration. Answers whether it reached one, and
    /// the `Lambda#n` when the call names the function type itself: a
    /// command's message.
    fn call(&mut self, target: &str, mut inputs: Vec<&mut Expr>) -> Option<Reached> {
        // Which `Lambda#n` each input is, lifting a lambda literal.
        let mut filled: Vec<Option<usize>> = Vec::new();
        for input in inputs.iter_mut() {
            filled.push(match &**input {
                Expr::Lambda { .. } => None,
                Expr::Ident(id) => marker_index(&id.name),
                Expr::Constructor { name, .. } => marker_index(&name.name),
                _ => None,
            });
        }
        let lambdas: Vec<String> = inputs
            .iter()
            .zip(&filled)
            .filter_map(|(input, n)| match (&**input, n) {
                (
                    Expr::Lambda {
                        params,
                        return_ty,
                        span,
                        ..
                    },
                    _,
                ) => Some(lambda_signature(params, return_ty, *span, &self.aliases)),
                (_, Some(n)) => Some(self.lifted[*n].signature.clone()),
                _ => None,
            })
            .collect();
        if lambdas.is_empty() {
            return None;
        }
        // How a declaration is reached: 3 by its function-typed message's
        // name (a command), 2 by its own or its type's name, 1 so but
        // command-shaped, 0 not at all.
        // `Filter<T>` and `List`'s `Each<T, Bool>` spell one lambda type
        // alike, and both build on `List`: a constructor of `List` outranks
        // a command on it, which instantiation can make `List`'s own
        // `T = U` copy look like.
        let rank = |f: &FunctionDef| {
            let inputs = input_types(f);
            let wants: Vec<&String> = inputs
                .iter()
                .filter_map(|n| self.function_types.get(n))
                .collect();
            if wants.len() != lambdas.len() || !wants.iter().all(|w| lambdas.contains(w)) {
                return 0;
            }
            let message = crate::ast::message_shape(f)
                .map(|(_, m)| m)
                .filter(|m| self.function_types.contains_key(m));
            if message.as_deref() == Some(target) {
                return 3;
            }
            let named = f.receiver.as_ref().is_some_and(|r| r.name == target)
                || f.name.name == target
                || inputs
                    .iter()
                    .any(|n| n == target && self.function_types.contains_key(n));
            match (named, message) {
                (false, _) => 0,
                (true, None) => 2,
                (true, Some(_)) => 1,
            }
        };
        let taker = (1..=3)
            .rev()
            .find_map(|want| self.takers.iter().position(|f| rank(f) == want))?;
        for (input, n) in inputs.iter_mut().zip(filled.iter_mut()) {
            if let Expr::Lambda { .. } = &**input {
                let lambda = std::mem::replace(*input, ident("Unit", Span::default()));
                let (k, value) = self.lift(lambda);
                **input = value;
                *n = Some(k);
            }
        }
        let fills: Vec<usize> = filled.iter().flatten().copied().collect();
        let built = self.specialize(taker, &fills);
        let taker = &self.takers[taker];
        // Named by the call, or made one by instantiation: `List<T>` into
        // `List<U>` with `T = U` reads `List<Int>` back out, a command.
        let message = input_types(taker)
            .iter()
            .any(|n| n == target && self.function_types.contains_key(n))
            || crate::ast::message_shape(taker)
                .is_some_and(|(_, m)| self.function_types.contains_key(&m));
        Some(match (message, built) {
            (true, _) => Reached::Message(fills[0]),
            (false, Some(built)) => Reached::Built(built),
            (false, None) => Reached::Other,
        })
    }

    /// Lifts a lambda literal: its type, its constructor, and the value
    /// that stands for it at the call site.
    fn lift(&mut self, lambda: Expr) -> (usize, Expr) {
        let Expr::Lambda {
            params,
            return_ty,
            mut body,
            span,
        } = lambda
        else {
            unreachable!("lift takes a lambda literal")
        };
        let n = self.lifted.len();
        let name = marker(n);
        let mut bound: HashSet<String> = params.iter().flat_map(|p| names(&p.ty)).collect();
        bound.insert("Unit".to_string());
        bound.extend(self.capabilities.iter().cloned());
        let mut captured: Vec<String> = Vec::new();
        free_names(&body, &mut bound, &mut captured);
        // The lambda's result, as a newtype of its own: the constructor
        // applying it joins no family the program already has.
        let builds = format!("Applied#{n}");
        self.out.push(Item::TypeDef(TypeDef {
            name: Ident {
                name: builds.clone(),
                span,
            },
            generic_params: Vec::new(),
            body: return_ty.clone(),
            function: false,
            span,
        }));
        self.lifted.push(Lifted {
            builds: builds.clone(),
            signature: lambda_signature(&params, &return_ty, span, &self.aliases),
        });
        let held = match captured.as_slice() {
            [] => named("Unit", span),
            [one] => named(one, span),
            many => TypeExpr::Product {
                fields: many.iter().map(|c| named(c, span)).collect(),
                span,
            },
        };
        self.out.push(Item::TypeDef(TypeDef {
            name: Ident {
                name: name.clone(),
                span,
            },
            generic_params: Vec::new(),
            body: held,
            function: false,
            span,
        }));
        // The captured names read back from the value.
        let reads: HashMap<String, Expr> = captured
            .iter()
            .map(|c| {
                let read = if captured.len() == 1 {
                    ident(&name, span)
                } else {
                    Expr::FieldAccess {
                        receiver: Box::new(ident(&name, span)),
                        field: Ident {
                            name: c.clone(),
                            span,
                        },
                        span,
                    }
                };
                (c.clone(), read)
            })
            .collect();
        replace_names(&mut body, &reads);
        let mut inputs = vec![Param {
            ty: named(&name, span),
            span,
        }];
        inputs.extend(params);
        let mut ctor = FunctionDef {
            receiver: Some(Ident { name: builds, span }),
            name: Ident {
                name: "Self".to_string(),
                span,
            },
            generic_params: Vec::new(),
            params: inputs,
            return_ty: named(&self.lifted[n].builds, span),
            body,
            extern_wasm: None,
            anonymous: true,
            span,
        };
        self.block(&mut ctor.body, &HashMap::new());
        self.out.push(Item::Function(ctor));
        let value = match captured.len() {
            0 => Expr::Constructor {
                name: Ident { name, span },
                type_args: Vec::new(),
                args: Vec::new(),
                span,
            },
            // Built around its capture, never piped: `steps -> Lambda#0`
            // would read as the command `Lambda#0` applied to `steps`.
            1 => Expr::Constructor {
                name: Ident { name, span },
                type_args: Vec::new(),
                args: vec![ident(&captured[0], span)],
                span,
            },
            _ => Expr::Constructor {
                name: Ident { name, span },
                type_args: Vec::new(),
                args: vec![Expr::ProductValue {
                    fields: captured.iter().map(|c| ident(c, span)).collect(),
                    span,
                }],
                span,
            },
        };
        (n, value)
    }

    /// The copy of a declaration taking function types whose function
    /// inputs are these lambdas, in order.
    fn specialize(&mut self, taker: usize, fills: &[usize]) -> Option<String> {
        let key = (taker, fills.to_vec());
        if let Some(built) = self.specialized.get(&key) {
            return built.clone();
        }
        let mut f = self.takers[taker].clone();
        // A constructor family selects its member by the first input's
        // type, which a `Lambda#n` holding one capture erases to: each
        // specialized constructor builds a type of its own, `Built#n`, a
        // newtype of what it constructs, so the call names it outright.
        let built = match (&f.receiver, f.name.name == "Self") {
            (Some(r), true) if crate::ast::message_shape(&f).is_none() => {
                let r = r.name.clone();
                constructed_slot(&mut f.return_ty, &r).map(|constructed| {
                    let built = format!("Built#{}", self.specialized.len());
                    self.out.push(Item::TypeDef(TypeDef {
                        name: Ident {
                            name: built.clone(),
                            span: f.span,
                        },
                        generic_params: Vec::new(),
                        body: std::mem::replace(constructed, named(&built, f.span)),
                        function: false,
                        span: f.span,
                    }));
                    built
                })
            }
            _ => None,
        };
        if let Some(built) = &built {
            f.receiver = Some(Ident {
                name: built.clone(),
                span: f.span,
            });
        }
        self.specialized.insert(key, built.clone());
        let mut renamed: HashMap<String, usize> = HashMap::new();
        let mut next = fills.iter();
        if f.name.name != "Self" {
            if let Some(r) = f.receiver.as_mut() {
                if self.function_types.contains_key(&r.name) {
                    let k = *next.next().expect("one lambda per function input");
                    renamed.insert(r.name.clone(), k);
                    r.name = marker(k);
                }
            }
        }
        for p in &mut f.params {
            if let Some(n) = type_name(&p.ty).filter(|n| self.function_types.contains_key(n)) {
                let k = *next.next().expect("one lambda per function input");
                renamed.insert(n, k);
                p.ty = named(&marker(k), p.span);
            }
        }
        self.block(&mut f.body, &renamed);
        self.out.push(Item::Function(f));
        built
    }
}

/// The names `block` reads that it doesn't bind, in first-read order.
fn free_names(block: &Block, bound: &mut HashSet<String>, out: &mut Vec<String>) {
    for e in &block.exprs {
        free_in(e, bound, out);
    }
}

fn free_in(e: &Expr, bound: &mut HashSet<String>, out: &mut Vec<String>) {
    match e {
        Expr::Ident(id) => {
            if !bound.contains(&id.name) && !out.contains(&id.name) {
                out.push(id.name.clone());
            }
        }
        Expr::MethodCall { receiver, args, .. } => {
            free_in(receiver, bound, out);
            for a in args {
                free_in(a, bound, out);
            }
        }
        Expr::Constructor { args, .. } => {
            for a in args {
                free_in(a, bound, out);
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            free_in(scrutinee, bound, out);
            for arm in arms {
                let mut inner = bound.clone();
                arm_bindings(&arm.param_ty, &mut inner);
                free_names(&arm.body, &mut inner, out);
            }
        }
        Expr::Try { inner, .. } | Expr::Await { inner, .. } => free_in(inner, bound, out),
        Expr::Lambda { params, body, .. } => {
            let mut inner = bound.clone();
            inner.extend(params.iter().flat_map(|p| names(&p.ty)));
            free_names(body, &mut inner, out);
        }
        Expr::ProductValue { fields, .. } => {
            for f in fields {
                free_in(f, bound, out);
            }
        }
        Expr::FieldAccess { receiver, .. } => free_in(receiver, bound, out),
        Expr::JsonLit { parts, .. } => {
            for p in parts {
                if let JsonLitPart::Interp(x) = p {
                    free_in(x, bound, out);
                }
            }
        }
        Expr::HtmlLit { parts, .. } => {
            for p in parts {
                if let HtmlLitPart::Interp(x) = p {
                    free_in(x, bound, out);
                }
            }
        }
        Expr::FormatLit { parts, .. } => {
            for p in parts {
                if let FormatLitPart::Interp(x) = p {
                    free_in(x, bound, out);
                }
            }
        }
        Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {}
    }
}

/// The names a dispatch arm binds: its variant and the variant's payload
/// (`Some<Player>` binds `Player`).
fn arm_bindings(ty: &TypeExpr, bound: &mut HashSet<String>) {
    if let TypeExpr::Named { generics, .. } = ty {
        bound.insert(type_expr_canonical(ty));
        if let TypeExpr::Named { name, .. } = ty {
            bound.insert(name.clone());
        }
        for g in generics {
            if let Some(n) = type_name(g) {
                bound.insert(n);
            }
        }
    }
}

/// Replaces each free read of a name in `reads` with its expression.
fn replace_names(block: &mut Block, reads: &HashMap<String, Expr>) {
    if reads.is_empty() {
        return;
    }
    for e in &mut block.exprs {
        replace_in(e, reads, &HashSet::new());
    }
}

fn replace_in(e: &mut Expr, reads: &HashMap<String, Expr>, shadowed: &HashSet<String>) {
    match e {
        Expr::Ident(id) => {
            if !shadowed.contains(&id.name) {
                if let Some(read) = reads.get(&id.name) {
                    *e = read.clone();
                }
            }
        }
        Expr::MethodCall { receiver, args, .. } => {
            replace_in(receiver, reads, shadowed);
            for a in args {
                replace_in(a, reads, shadowed);
            }
        }
        Expr::Constructor { args, .. } => {
            for a in args {
                replace_in(a, reads, shadowed);
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            replace_in(scrutinee, reads, shadowed);
            for arm in arms {
                let mut inner = shadowed.clone();
                arm_bindings(&arm.param_ty, &mut inner);
                for x in &mut arm.body.exprs {
                    replace_in(x, reads, &inner);
                }
            }
        }
        Expr::Try { inner, .. } | Expr::Await { inner, .. } => replace_in(inner, reads, shadowed),
        Expr::Lambda { params, body, .. } => {
            let mut inner = shadowed.clone();
            inner.extend(params.iter().flat_map(|p| names(&p.ty)));
            for x in &mut body.exprs {
                replace_in(x, reads, &inner);
            }
        }
        Expr::ProductValue { fields, .. } => {
            for f in fields {
                replace_in(f, reads, shadowed);
            }
        }
        Expr::FieldAccess { receiver, .. } => replace_in(receiver, reads, shadowed),
        Expr::JsonLit { parts, .. } => {
            for p in parts {
                if let JsonLitPart::Interp(x) = p {
                    replace_in(x, reads, shadowed);
                }
            }
        }
        Expr::HtmlLit { parts, .. } => {
            for p in parts {
                if let HtmlLitPart::Interp(x) = p {
                    replace_in(x, reads, shadowed);
                }
            }
        }
        Expr::FormatLit { parts, .. } => {
            for p in parts {
                if let FormatLitPart::Interp(x) = p {
                    replace_in(x, reads, shadowed);
                }
            }
        }
        Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {}
    }
}
