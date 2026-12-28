//! Generic-type instantiation by syntactic expansion.
//!
//! Runs on the merged module after loading, before checking and
//! codegen. Every concrete application of a generic declaration
//! (`Map<String, Int>` in type position, `Box<Int>(42)` in expression
//! position) is a root; each root mints a concrete `TypeDef` /
//! `FunctionDef` copy with the parameters substituted, named by the
//! application's canonical spelling (`Box<Int>` as a flat name), and
//! the copies are re-expanded until the worklist drains. Instantiated
//! copies are ordinary Canon: the checker checks each one fully and
//! codegen never sees a type parameter.
//!
//! Inside a generic body, a bare reference to another generic
//! declaration (the `Empty` variant, a sibling newtype) resolves its
//! arguments through the enclosing binding *by parameter name* — a
//! family shares its parameter names, and a reference whose parameter
//! the binding doesn't cover is an error.

use crate::ast::{
    type_expr_canonical, Block, Expr, FunctionDef, GenericParam, Ident, Item, MatchArm, Module,
    TypeDef, TypeExpr,
};
use crate::error::{CanonError, Span};
use std::collections::{HashMap, HashSet, VecDeque};

/// The canonical flat name of an instantiation: `Box<Int>`,
/// `Map<String, Int>` — exactly the canonical spelling of the applied
/// type, so the instantiation key can never drift from the spelling
/// the checker compares. Doubles as the worklist key.
fn mangle(head: &str, args: &[TypeExpr]) -> String {
    type_expr_canonical(&TypeExpr::Named {
        name: head.to_string(),
        generics: args.to_vec(),
        span: Span::default(),
    })
}

/// The schema head of a minted instantiation name (`Map<String, Int>` →
/// `Map`), `None` for a source-declared name — `<` cannot appear in
/// one. The single reader of `mangle`'s format; every "is this item
/// compiler-minted?" question goes through here.
pub fn instantiation_head(name: &str) -> Option<&str> {
    name.split_once('<').map(|(head, _)| head)
}

/// By constructed type, the members told apart by what their containers
/// hold: each one's inputs and the newtype it now constructs.
type SplitMembers = HashMap<String, Vec<(Vec<TypeExpr>, String)>>;

struct Expander {
    /// `(constraint, type)` pairs — see the index built in `expand`.
    constraint_impls: HashSet<(String, String)>,
    /// Evidence for the prelude's stronger Ord bound, indexed by operand.
    orders: HashMap<String, Order>,
    /// Generic typedef schemas by name.
    type_schemas: HashMap<String, TypeDef>,
    /// Generic function schemas grouped by declared name (constructor
    /// families can hold several members under one name).
    func_schemas: HashMap<String, Vec<FunctionDef>>,
    /// Zero-data variants of generic unions (`Empty` in
    /// `Map<K, V> = Empty + Node<K, V>`) → the owning union's
    /// parameter names. Such a variant has no typedef of its own; its
    /// instantiated name still carries the union's arguments so each
    /// instantiation keeps distinct variants.
    zero_data_variants: HashMap<String, Vec<String>>,
    /// Non-generic typedef bodies as written (`Scores = Map<String,
    /// Int>`), for walking a value's type through its aliases.
    aliases: HashMap<String, TypeExpr>,
    /// Minted flat names → the application each spells, so a rewritten
    /// name reads back as a structured type.
    applications: HashMap<String, (String, Vec<TypeExpr>)>,
    /// Inside the declaration or arm being rewritten, the written name
    /// of each generic-typed input → its instantiated flat name (`Map`
    /// → `Map<String, Int>` for a `(Map<String, Int>) => …` input).
    locals: HashMap<String, String>,
    /// Message types: the input a command takes beside the value it
    /// changes (`Insert` in `Insert<K, V> * Map<K, V> => Map<K, V>`). A
    /// pipe into one keeps the value's type, and its type arguments come
    /// from the arguments alone.
    messages: HashSet<String>,
    /// The result type of each call inference resolved to a family
    /// member, by the call name's span — what the member returns, which
    /// may wrap the name the call spells (`Option<Value<String>>`).
    call_results: HashMap<u32, TypeExpr>,
    /// Instantiations already minted (by mangled name, or by member key
    /// for a member reached only through inference).
    done: HashSet<String>,
    /// Non-generic constructors by the type they construct: each
    /// member's inputs and declared result, so a call to one types as
    /// what it returns (`Int("12")` is a `Result<Int, MalformedInt>`).
    plain_sigs: HashMap<String, Vec<(Vec<TypeExpr>, TypeExpr)>>,
    /// The application a value named by its head holds, where a
    /// parameter bound to it named it (`T` → `Option`, an `Option<Int>`).
    named_values: HashMap<String, TypeExpr>,
    /// Members told apart only by what their containers hold, by the
    /// type they constructed: their inputs and the newtype each now
    /// constructs (see `split_by_contents`).
    split_members: SplitMembers,
    /// Pending instantiations.
    queue: VecDeque<Pending>,
    /// Minted concrete items.
    minted: Vec<Item>,
    errors: Vec<CanonError>,
    /// The call in the program's own code that led to the instantiation
    /// being expanded: its name and span. A bound a type argument fails
    /// is reported there, once, rather than at each schema it reaches.
    site: Option<(String, Span)>,
    /// Set while expanding queued instantiations, whose calls are the
    /// schemas' own and never a site.
    expanding: bool,
    /// Bounds already reported (`(Ord, Person)`).
    unsatisfied: HashSet<(String, String)>,
}

// Comparing two records by the same field transports a total preorder
// to the records. Swapping the two operands transports its converse.
// Follow the actual field type, including newtypes, down to a checked
// primitive. A cycle supplies no evidence.
enum Order {
    Checked,
    By(String),
    Unknown,
    Contradiction,
}

fn order_evidence(f: &FunctionDef, operand: &str, generated: bool) -> Order {
    let [p] = f.params.as_slice() else {
        return Order::Unknown;
    };
    let TypeExpr::Repeat { ty, count: 2, .. } = &p.ty else {
        return Order::Unknown;
    };
    if ty.simple_name() != Some(operand) || !f.generic_params.is_empty() {
        return Order::Unknown;
    }
    if generated {
        return Order::Checked;
    }
    let [expr] = f.body.exprs.as_slice() else {
        return Order::Unknown;
    };
    let answer = match expr {
        Expr::MethodCall {
            receiver, method, ..
        } if method.name == "Order" => receiver,
        _ => expr,
    };
    if let Expr::Constructor { name, args, .. } = answer {
        if args.is_empty() {
            return match name.name.as_str() {
                "Equal" => Order::Checked,
                "Greater" | "Less" => Order::Contradiction,
                _ => Order::Unknown,
            };
        }
    }
    let Expr::MethodCall {
        receiver,
        method,
        args,
        type_args,
        ..
    } = expr
    else {
        return Order::Unknown;
    };
    let [other] = args.as_slice() else {
        return Order::Unknown;
    };
    if method.name != "Ord" || !type_args.is_empty() {
        return Order::Unknown;
    }
    fn projection(expr: &Expr) -> Option<(&str, &str, &str)> {
        let Expr::FieldAccess {
            receiver, field, ..
        } = expr
        else {
            return None;
        };
        let Expr::FieldAccess {
            receiver,
            field: index,
            ..
        } = &**receiver
        else {
            return None;
        };
        let Expr::Ident(root) = &**receiver else {
            return None;
        };
        Some((&root.name, &index.name, &field.name))
    }
    match (projection(receiver), projection(other)) {
        (Some((a, i, x)), Some((b, j, y)))
            if a == operand && b == a && x == y && matches!((i, j), ("1", "2") | ("2", "1")) =>
        {
            Order::By(x.to_string())
        }
        _ => Order::Unknown,
    }
}

/// A queued instantiation: a type application (`Map<String, Int>`,
/// which mints the typedef and every member constructing exactly that
/// type), or one family member reached only by inference at a call site
/// (`<K, V>(Map<K, V>) => Length`, keyed by its surface and index).
enum Pending {
    Type(String, Vec<TypeExpr>, Option<(String, Span)>),
    Member(String, usize, Vec<TypeExpr>, Option<(String, Span)>),
}

/// Expand every generic application in `module`. Minted items are
/// prepended — compiler output, outside the entry file's ordering — and
/// their count is returned with the errors so the caller can shift its
/// entry-items boundary.
pub fn expand(module: &mut Module) -> (Vec<CanonError>, usize) {
    let mut type_schemas = HashMap::new();
    let mut func_schemas: HashMap<String, Vec<FunctionDef>> = HashMap::new();
    let mut zero_data_variants = HashMap::new();
    for item in &module.items {
        match item {
            Item::TypeDef(td) if !td.generic_params.is_empty() => {
                let params: Vec<String> = td
                    .generic_params
                    .iter()
                    .map(|g| g.name.name.clone())
                    .collect();
                if let TypeExpr::Union { variants, .. } = &td.body {
                    for v in variants {
                        if let TypeExpr::Named { name, generics, .. } = v {
                            if generics.is_empty() {
                                zero_data_variants.insert(name.clone(), params.clone());
                            }
                        }
                    }
                }
                type_schemas.insert(td.name.name.clone(), td.clone());
            }
            Item::Function(f) if !f.generic_params.is_empty() && !f.is_law() => {
                // The call-site spelling a family is reached by — the
                // receiver's type name for a `Self`-normalized
                // constructor — shared with ordering and dead-code.
                let surface = crate::checker::decl_key(f);
                func_schemas.entry(surface).or_default().push(f.clone());
            }
            _ => {}
        }
    }
    // Ordinary bounds require a family member accepting the type.
    // Only the bundled Ord family checks for refutable comparisons.
    let mut orders = HashMap::new();
    let mut prelude_order = false;
    let prelude_files = crate::loader::bundled_package(crate::loader::PRELUDE)
        .into_iter()
        .flat_map(|pkg| pkg.files)
        .map(crate::loader::bundled_file_id)
        .collect::<Vec<_>>();
    let mut constraint_impls: HashSet<(String, String)> = HashSet::new();
    for item in &module.items {
        let Item::Function(f) = item else { continue };
        let key = crate::checker::decl_key(f);
        let mut note = |ty: &TypeExpr| {
            if let TypeExpr::Named { name, .. } = ty {
                if key == "Ord" {
                    let generated = prelude_files.contains(&f.span.file);
                    prelude_order |= generated;
                    orders
                        .entry(name.clone())
                        .and_modify(|e| *e = Order::Unknown)
                        .or_insert_with(|| order_evidence(f, name, generated));
                }
                constraint_impls.insert((key.clone(), name.clone()));
            }
        };
        for p in &f.params {
            match &p.ty {
                TypeExpr::Product { fields, .. } => {
                    for field in fields {
                        note(field);
                    }
                }
                TypeExpr::Repeat { ty, .. } => note(ty),
                other => note(other),
            }
        }
    }

    if !prelude_order {
        orders.clear();
    }

    // A member's parameters are bound at a call site by its inputs (the
    // value piped in and the arguments), or — when it constructs exactly
    // its type's application (`<K, V>(Unit) => Store<K, V>`) — by that
    // application. A parameter neither reaches can never be bound, and
    // would survive into codegen as an unresolved name.
    let mut seed_errors: Vec<CanonError> = Vec::new();
    // A type defined through nothing but aliases of itself (`Bag = Bag`,
    // `Bag<T> = Bag<T>`) never reaches a representation; expanding one
    // would never end. Recursion through a union or product is fine.
    let alias_of: HashMap<&str, &str> = module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::TypeDef(td) => match &td.body {
                TypeExpr::Named { name, .. } => Some((td.name.name.as_str(), name.as_str())),
                _ => None,
            },
            _ => None,
        })
        .collect();
    for item in &module.items {
        let Item::TypeDef(td) = item else { continue };
        let start = td.name.name.as_str();
        let mut cur = start;
        for _ in 0..=alias_of.len() {
            match alias_of.get(cur) {
                Some(&next) if next == start => {
                    seed_errors.push(CanonError::CheckError {
                        message: format!("`{start}` is defined through itself"),
                        span: td.name.span,
                    });
                    type_schemas.remove(start);
                    break;
                }
                Some(&next) => cur = next,
                None => break,
            }
        }
    }
    for members in func_schemas.values() {
        for schema in members {
            let mut mentioned = HashSet::new();
            for p in &schema.params {
                mentioned_names(&p.ty, &mut mentioned);
            }
            if is_identity(schema, &type_schemas) {
                continue;
            }
            let unbound: Vec<String> = schema
                .generic_params
                .iter()
                .map(|g| g.name.name.clone())
                .filter(|p| !mentioned.contains(p))
                .collect();
            if unbound.is_empty() {
                continue;
            }
            let surface = crate::checker::decl_key(schema);
            seed_errors.push(CanonError::CheckError {
                message: format!(
                    "`{}` declares type parameter(s) `{}` that no input carries: a call \
                     site binds a parameter from the values it passes, so nothing can bind \
                     these — take them in an input, or construct `{}<{}>`",
                    surface,
                    unbound.join("`, `"),
                    surface,
                    unbound.join(", ")
                ),
                span: schema.name.span,
            });
        }
    }
    if type_schemas.is_empty() && func_schemas.is_empty() {
        return (seed_errors, 0);
    }

    let aliases: HashMap<String, TypeExpr> = module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::TypeDef(td) if td.generic_params.is_empty() => {
                Some((td.name.name.clone(), td.body.clone()))
            }
            _ => None,
        })
        .collect();

    let (split_members, split_types) = split_by_contents(&mut module.items);
    let mut plain_sigs: HashMap<String, Vec<(Vec<TypeExpr>, TypeExpr)>> = HashMap::new();
    for item in &module.items {
        let Item::Function(f) = item else { continue };
        if !f.generic_params.is_empty() || f.extern_wasm.is_some() {
            continue;
        }
        let mut inputs: Vec<TypeExpr> = Vec::new();
        if f.name.name != "Self" {
            inputs.extend(f.receiver.as_ref().map(|r| named(&r.name, Vec::new())));
        }
        for p in &f.params {
            match &p.ty {
                TypeExpr::Product { fields, .. } => inputs.extend(fields.iter().cloned()),
                ty => inputs.push(ty.clone()),
            }
        }
        plain_sigs
            .entry(crate::checker::decl_key(f))
            .or_default()
            .push((inputs, f.return_ty.clone()));
    }

    let mut ex = Expander {
        constraint_impls,
        orders,
        plain_sigs,
        named_values: HashMap::new(),
        split_members,
        type_schemas,
        func_schemas,
        zero_data_variants,
        aliases,
        applications: HashMap::new(),
        locals: HashMap::new(),
        // The one a web app reads its typed messages from (`Model * Json =>
        // Model`) is the host's to send: in the program, `Json` constructs.
        messages: module
            .items
            .iter()
            .filter_map(message_of)
            .filter(|message| message != "Json")
            .collect(),
        call_results: HashMap::new(),
        done: HashSet::new(),
        queue: VecDeque::new(),
        minted: split_types,
        errors: seed_errors,
        site: None,
        expanding: false,
        unsatisfied: HashSet::new(),
    };

    // Roots: every concrete generic application in a non-generic item.
    // Rewriting is in place — the application's spelling collapses to
    // its mangled flat name and enqueues the instantiation.
    let empty_binding = HashMap::new();
    for item in &mut module.items {
        ex.site = None;
        match item {
            Item::TypeDef(td) if td.generic_params.is_empty() => {
                ex.rewrite_type(&mut td.body, &empty_binding);
            }
            Item::Function(f) if f.generic_params.is_empty() => {
                ex.rewrite_function(f, &empty_binding);
            }
            // A law stands for every type: it is read at some.
            Item::Function(f) if f.is_law() => {
                let bounds = std::mem::take(&mut f.generic_params);
                let types = bounds.iter().map(|p| {
                    let at = p.bound.clone().expect("a law names its types");
                    (p.name.name.clone(), at)
                });
                ex.rewrite_function(f, &types.collect());
            }
            _ => {}
        }
    }

    ex.expanding = true;
    while let Some(pending) = ex.queue.pop_front() {
        match pending {
            Pending::Type(head, args, site) => {
                ex.site = site;
                ex.instantiate(&head, &args)
            }
            Pending::Member(surface, index, args, site) => {
                ex.site = site;
                ex.instantiate_member(&surface, index, &args)
            }
        }
    }

    // A schema's diagnostic repeats in every instantiation; report it once.
    let mut seen = HashSet::new();
    ex.errors.retain(|e| {
        let s = e.span();
        seen.insert((e.message().to_string(), s.file, s.start, s.end))
    });
    let minted = ex.minted.len();
    module.items.splice(0..0, ex.minted);
    (ex.errors, minted)
}

/// The message a command takes: of a declaration's two inputs, the one
/// that is not the type it constructs (heads compared, so a generic
/// command counts).
fn message_of(item: &Item) -> Option<String> {
    let Item::Function(f) = item else {
        return None;
    };
    let constructed = head_of(constructed(&f.return_ty)?)?;
    let heads: Vec<&str> = f
        .receiver
        .iter()
        .filter(|_| f.name.name != "Self")
        .map(|r| r.name.as_str())
        .chain(f.params.iter().filter_map(|p| head_of(&p.ty)))
        .collect();
    match heads.as_slice() {
        [a, b] if *a == constructed && *b != constructed => Some(b.to_string()),
        [a, b] if *b == constructed && *a != constructed => Some(a.to_string()),
        _ => None,
    }
}

/// Whether a family member constructs exactly its type's application
/// with its own parameters in order (`<K, V>(…) => Store<K, V>`), so a
/// type application binds it.
fn is_identity(schema: &FunctionDef, type_schemas: &HashMap<String, TypeDef>) -> bool {
    let surface = crate::checker::decl_key(schema);
    if !type_schemas.contains_key(&surface) {
        return false;
    }
    let Some(TypeExpr::Named { name, generics, .. }) = constructed(&schema.return_ty) else {
        return false;
    };
    *name == surface
        && generics.len() == schema.generic_params.len()
        && generics.iter().zip(&schema.generic_params).all(|(g, p)| {
            matches!(g, TypeExpr::Named { name, generics, .. } if generics.is_empty() && *name == p.name.name)
        })
}

/// The type an arrow constructs, containers peeled (the structured
/// counterpart of `ast::constructed_type_name`).
fn constructed(ty: &TypeExpr) -> Option<&TypeExpr> {
    match ty {
        TypeExpr::Named { name, generics, .. }
            if matches!(name.as_str(), "Result" | "Option" | "Future") && !generics.is_empty() =>
        {
            constructed(&generics[0])
        }
        TypeExpr::Named { .. } => Some(ty),
        _ => None,
    }
}

/// Every name a type expression mentions, at any depth.
fn mentioned_names(ty: &TypeExpr, out: &mut HashSet<String>) {
    match ty {
        TypeExpr::Named { name, generics, .. } => {
            out.insert(name.clone());
            for g in generics {
                mentioned_names(g, out);
            }
        }
        TypeExpr::Union { variants, .. } => variants.iter().for_each(|v| mentioned_names(v, out)),
        TypeExpr::Product { fields, .. } => fields.iter().for_each(|f| mentioned_names(f, out)),
        TypeExpr::Repeat { ty, .. } => mentioned_names(ty, out),
        TypeExpr::Function {
            params, return_ty, ..
        } => {
            params.iter().for_each(|p| mentioned_names(p, out));
            mentioned_names(return_ty, out);
        }
    }
}

/// How deep type arguments may nest before an instantiation counts as
/// unbounded.
const MAX_NESTING: usize = 8;

/// Spelled in every unsatisfied-bound diagnostic: the checker's errors
/// inside the instantiation that fails one are its consequences.
pub const UNSATISFIED: &str = "satisfy";

/// How deeply an instantiation's spelling nests its arguments
/// (`Box<Int>` 1, `Box<List<Int>>` 2) — read off the spelling, since an
/// argument may already be a minted flat name.
fn nesting(spelling: &str) -> usize {
    let mut depth: usize = 0;
    let mut max = 0;
    for c in spelling.chars() {
        match c {
            '<' => {
                depth += 1;
                max = max.max(depth);
            }
            '>' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    max
}

fn named(name: &str, generics: Vec<TypeExpr>) -> TypeExpr {
    TypeExpr::Named {
        name: name.to_string(),
        generics,
        span: Span::default(),
    }
}

impl Expander {
    /// A name that resolves through a binding: a generic type or one
    /// of its zero-data variants. A family whose surface is not a
    /// generic type (`<K, V>(Map<K, V>) => Length`) is reached only by
    /// inference.
    fn is_generic_decl(&self, name: &str) -> bool {
        self.type_schemas.contains_key(name) || self.zero_data_variants.contains_key(name)
    }

    /// Parameter names a bare reference to `name` needs bound: the
    /// declaration's own binders.
    fn decl_params(&self, name: &str) -> Option<Vec<String>> {
        if let Some(td) = self.type_schemas.get(name) {
            return Some(
                td.generic_params
                    .iter()
                    .map(|g| g.name.name.clone())
                    .collect(),
            );
        }
        self.zero_data_variants.get(name).cloned()
    }

    fn enqueue(&mut self, head: &str, args: &[TypeExpr]) -> String {
        let key = mangle(head, args);
        // A declaration that instantiates itself with a larger argument
        // (`Store<K, V> = Absent + Entry<Entry, V>`) would expand forever.
        if nesting(&key) > MAX_NESTING {
            if self.done.insert(format!("{head}#too-deep")) {
                self.errors.push(CanonError::CheckError {
                    message: format!(
                        "`{head}` instantiates itself with ever-larger type arguments: a \
                         generic must reach a fixed set of instantiations"
                    ),
                    span: args
                        .iter()
                        .map(TypeExpr::span)
                        .find(|s| s.end > 0)
                        .unwrap_or_default(),
                });
            }
            return key;
        }
        self.applications
            .insert(key.clone(), (head.to_string(), args.to_vec()));
        if self.done.insert(key.clone()) {
            self.queue.push_back(Pending::Type(
                head.to_string(),
                args.to_vec(),
                self.site.clone(),
            ));
        }
        key
    }

    /// Queue one inference-only family member under `args`, returning
    /// the name its call site spells: the member's constructed type
    /// rewritten under the binding (`Keys<String>`, or `Length` for a
    /// non-generic result).
    /// A command applied to a value whose type has no schema of its own
    /// to bring its family along (`list -> Keep(…)` on a `List<Int>`):
    /// the member taking this message and this value.
    fn instantiate_command(&mut self, message: &TypeExpr, value: &TypeExpr) {
        let Some(head) = head_of(message).map(str::to_string) else {
            return;
        };
        let answers = |schema: &FunctionDef| {
            message_of(&Item::Function(schema.clone())).as_deref() == Some(head.as_str())
        };
        // A declared generic type's instantiation brings its family,
        // also behind a newtype (`Positions = Map<Int, Int>`): the
        // command is there already when that family holds it (`Keys<K> =
        // List<Key<K>>` leaves `Filter` to `List`).
        let mut ty = self.structured(value);
        for _ in 0..=self.aliases.len() {
            if head_of(&ty)
                .filter(|v| self.type_schemas.contains_key(*v))
                .and_then(|v| self.func_schemas.get(v))
                .is_some_and(|family| family.iter().any(answers))
            {
                return;
            }
            match self.unalias(&ty) {
                Some(next) => ty = next,
                None => break,
            }
        }
        let mut found = None;
        for (surface, members) in &self.func_schemas {
            for (index, schema) in members.iter().enumerate() {
                if !answers(schema) {
                    continue;
                }
                let params: Vec<String> = schema
                    .generic_params
                    .iter()
                    .map(|g| g.name.name.clone())
                    .collect();
                // The message may be the extracted receiver; the value's
                // input binds the parameters either way.
                let patterns: Vec<TypeExpr> = schema.params.iter().map(|p| p.ty.clone()).collect();
                let mut values = vec![value.clone()];
                if schema.name.name == "Self" {
                    values.push(message.clone());
                } else {
                    // Each input binds from what fills it: the message's
                    // slot from the message, the other from the value.
                    values = patterns
                        .iter()
                        .map(|p| match head_of(p) == Some(head.as_str()) {
                            true => message.clone(),
                            false => value.clone(),
                        })
                        .collect();
                }
                let every = schema.name.name == "Self";
                if let Some(args) = self.bind_from(&params, &patterns, &values, every) {
                    found = Some((surface.clone(), index, args));
                }
            }
        }
        if let Some((surface, index, args)) = found {
            self.enqueue_member(&surface, index, &args);
        }
    }

    /// What the message `name` to `value` is of when `value` says it
    /// (`Insert<K, V>` to a `Map<K, V>`) and what it holds, `handed`, may
    /// go by other names of the same.
    fn message_to(
        &self,
        value: &TypeExpr,
        name: &str,
        handed: &[TypeExpr],
    ) -> Option<Vec<TypeExpr>> {
        let schema = self.type_schemas.get(name)?;
        let TypeExpr::Product { fields, .. } = &schema.body else {
            return None;
        };
        let value = self.structured(value);
        let of = std::iter::once(value.clone()).chain(self.bases(&value));
        let (value, member) = of.into_iter().find_map(|ty| {
            let mut family = self.func_schemas.get(head_of(&ty)?)?.iter();
            let member = family
                .find(|f| message_of(&Item::Function((*f).clone())).as_deref() == Some(name))?;
            Some((ty, member))
        })?;
        let letters = member.generic_params.iter().map(|g| g.name.name.clone());
        let input = |head| { member.params.iter() }.find(|p| head_of(&p.ty) == head);
        let mut binding = HashMap::new();
        let taken = &input(head_of(&value))?.ty;
        if !self.unify(
            taken,
            &value,
            &letters.collect::<Vec<_>>(),
            &mut binding,
            false,
        ) {
            return None;
        }
        let TypeExpr::Named { generics, .. } = substitute(&input(Some(name))?.ty, &binding) else {
            return None;
        };
        let bound = make_binding(&schema.generic_params, &generics);
        let fields: Vec<TypeExpr> = fields.iter().map(|f| substitute(f, &bound)).collect();
        let fits = |h| { fields.iter() }.any(|f| self.unify(f, h, &[], &mut HashMap::new(), false));
        handed.iter().all(fits).then_some(generics)
    }

    fn enqueue_member(&mut self, surface: &str, index: usize, args: &[TypeExpr]) -> String {
        let schema = self.func_schemas[surface][index].clone();
        let binding = make_binding(&schema.generic_params, args);
        let mut target = constructed(&schema.return_ty)
            .cloned()
            .unwrap_or_else(|| named(surface, Vec::new()));
        self.rewrite_type(&mut target, &binding);
        if let Some(alias) = self.member_alias(&schema, args) {
            target = named(&alias, Vec::new());
        }
        let key = format!("{surface}#{index}{}", mangle("", args));
        if self.done.insert(key) {
            self.queue.push_back(Pending::Member(
                surface.to_string(),
                index,
                args.to_vec(),
                self.site.clone(),
            ));
        }
        match target {
            TypeExpr::Named { name, .. } => name,
            _ => surface.to_string(),
        }
    }

    /// Resolve a bare reference to a generic declaration through the
    /// enclosing binding by parameter name. Returns the mangled
    /// instantiation name, or `None` (with an error pushed) when the
    /// binding doesn't cover the declaration's parameters.
    fn resolve_bare(
        &mut self,
        name: &str,
        binding: &HashMap<String, TypeExpr>,
        span: Span,
    ) -> Option<String> {
        let params = self.decl_params(name)?;
        let mut args = Vec::with_capacity(params.len());
        for p in &params {
            match binding.get(p) {
                Some(t) => args.push(t.clone()),
                None => {
                    self.errors.push(CanonError::CheckError {
                        message: format!(
                            "generic `{}` referenced without arguments and parameter `{}` is not bound here — apply it explicitly",
                            name, p
                        ),
                        span,
                    });
                    return None;
                }
            }
        }
        Some(self.enqueue(name, &args))
    }

    /// Rewrite a type expression under `binding` in place: a bound
    /// parameter is replaced by its (already-concrete) argument, and
    /// every concrete generic application collapses into its mangled
    /// flat name, enqueueing the instantiation. Bare references to
    /// generic declarations resolve through the binding.
    fn rewrite_type(&mut self, ty: &mut TypeExpr, binding: &HashMap<String, TypeExpr>) {
        match ty {
            TypeExpr::Named {
                name,
                generics,
                span,
            } => {
                if generics.is_empty() {
                    if let Some(t) = binding.get(name.as_str()) {
                        // An argument still spelled as an application
                        // (`Key<String>`) flattens like any other.
                        *ty = t.clone();
                        self.rewrite_type(ty, &HashMap::new());
                        return;
                    }
                }
                for g in generics.iter_mut() {
                    self.rewrite_type(g, binding);
                }
                if self.is_generic_decl(name) {
                    // An argument that is itself a bare generic
                    // (`Map<Key, String>`) names no type; instantiating
                    // it would expand without end.
                    if self.bare_generic_arg(generics, *span) {
                        return;
                    }
                    if !generics.is_empty() {
                        let head = std::mem::take(name);
                        *name = self.enqueue(&head, generics);
                        generics.clear();
                    } else if !binding.is_empty() {
                        let head = std::mem::take(name);
                        match self.resolve_bare(&head, binding, *span) {
                            Some(mangled) => *name = mangled,
                            None => *name = head,
                        }
                    }
                }
            }
            TypeExpr::Union { variants, .. } => {
                for v in variants {
                    self.rewrite_type(v, binding);
                }
            }
            TypeExpr::Product { fields, .. } => {
                for f in fields {
                    self.rewrite_type(f, binding);
                }
            }
            TypeExpr::Repeat { ty, .. } => {
                self.rewrite_type(ty, binding);
            }
            TypeExpr::Function {
                generic_params,
                params,
                return_ty,
                ..
            } => {
                // A nested function type's own binders shadow the
                // enclosing binding.
                let narrowed;
                let inner = if generic_params.is_empty() {
                    binding
                } else {
                    let mut m = binding.clone();
                    for g in generic_params.iter() {
                        m.remove(&g.name.name);
                    }
                    narrowed = m;
                    &narrowed
                };
                for p in params {
                    self.rewrite_type(p, inner);
                }
                self.rewrite_type(return_ty, inner);
            }
        }
    }

    /// Rewrite a name that appears in expression position (a
    /// constructor call, method name, value reference, or field
    /// access). Under a binding, a substituted parameter renames to
    /// its concrete spelling and a generic declaration renames to its
    /// instantiation.
    fn rewrite_expr_name(
        &mut self,
        name: &mut String,
        binding: &HashMap<String, TypeExpr>,
        span: Span,
    ) {
        if let Some(t) = binding.get(name.as_str()) {
            *name = type_expr_canonical(t);
            return;
        }
        if !binding.is_empty() && self.is_generic_decl(name) {
            let head = std::mem::take(name);
            match self.resolve_bare(&head, binding, span) {
                Some(mangled) => *name = mangled,
                None => *name = head,
            }
        }
    }

    /// An argument that is itself a bare generic (`Map<Key, String>`)
    /// names no type; instantiating it would expand without end.
    fn bare_generic_arg(&mut self, args: &[TypeExpr], span: Span) -> bool {
        let Some(bare) = args.iter().find_map(|g| match g {
            TypeExpr::Named { name, generics, .. }
                if generics.is_empty() && self.is_generic_decl(name) =>
            {
                Some(name.clone())
            }
            _ => None,
        }) else {
            return false;
        };
        self.errors.push(CanonError::CheckError {
            message: format!("what this `{bare}` is of is not said: write it (`{bare}<Int>`)"),
            span: args
                .iter()
                .map(TypeExpr::span)
                .find(|s| s.end > 0)
                .unwrap_or(span),
        });
        true
    }

    fn arity_error(&mut self, head: &str, expected: usize, found: usize, span: Span) {
        self.errors.push(CanonError::CheckError {
            message: format!("`{head}` takes {expected} between its parentheses, not {found}"),
            span,
        });
    }

    /// Fold explicit call-site type arguments into the call's name.
    /// Outside a binding this is the instantiation root; inside one,
    /// the arguments are substituted first.
    fn apply_expr_type_args(
        &mut self,
        name: &mut String,
        type_args: &mut Vec<TypeExpr>,
        binding: &HashMap<String, TypeExpr>,
    ) {
        if type_args.is_empty() {
            return;
        }
        if !self.is_generic_decl(name) {
            return; // left for the checker to reject
        }
        for t in type_args.iter_mut() {
            self.rewrite_type(t, binding);
        }
        if self.bare_generic_arg(type_args, Span::default()) {
            return;
        }
        let head = std::mem::take(name);
        *name = self.enqueue(&head, type_args);
        type_args.clear();
    }

    fn rewrite_function(&mut self, f: &mut FunctionDef, binding: &HashMap<String, TypeExpr>) {
        if let Some(recv) = &mut f.receiver {
            self.rewrite_expr_name(&mut recv.name, binding, recv.span);
        }
        let saved = (self.locals.clone(), self.named_values.clone());
        for p in &mut f.params {
            self.rewrite_type(&mut p.ty, binding);
            self.bind_local(&p.ty);
        }
        self.rewrite_type(&mut f.return_ty, binding);
        self.rewrite_block(&mut f.body, binding);
        (self.locals, self.named_values) = saved;
    }

    /// An input of instantiated type is still written by its head
    /// (`Map` for a `Map<String, Int>` input); record the spelling.
    /// A lambda's inputs are one product (`(Set<String> * String)`):
    /// each field is an input.
    fn bind_local(&mut self, ty: &TypeExpr) {
        match ty {
            TypeExpr::Named { name, generics, .. } => {
                if let Some((head, _)) = self.applications.get(name) {
                    self.locals.insert(head.clone(), name.clone());
                }
                if !generics.is_empty() {
                    self.named_values.insert(name.clone(), self.structured(ty));
                }
            }
            TypeExpr::Product { fields, .. } => fields.iter().for_each(|f| self.bind_local(f)),
            TypeExpr::Repeat { ty, .. } => self.bind_local(ty),
            _ => {}
        }
    }

    /// An entry that is a list, beside the list a lambda builds
    /// (`(List<U> * T)` with `T = List<Int>`): both would be named
    /// `List`, so the entry is given a newtype of its own.
    fn tell_apart(&mut self, ty: &mut TypeExpr, binding: &HashMap<String, TypeExpr>) {
        let TypeExpr::Product { fields, .. } = ty else {
            return;
        };
        let heads: Vec<Option<String>> = fields
            .iter()
            .map(|f| head_of(&self.structured(&substitute(f, binding))).map(str::to_string))
            .collect();
        for (at, field) in fields.iter_mut().enumerate() {
            let TypeExpr::Named { name, span, .. } = field else {
                continue;
            };
            let twice = heads.iter().filter(|h| **h == heads[at]).count() > 1;
            let Some(of) = binding.get(name).filter(|_| twice) else {
                continue;
            };
            let mut body = of.clone();
            let whole = self.structured(of);
            let alias = mangle(name, std::slice::from_ref(&whole));
            let span = *span;
            self.rewrite_type(&mut body, binding);
            self.locals.insert(name.clone(), alias.clone());
            self.named_values.insert(alias.clone(), whole);
            if self.done.insert(format!("={alias}")) {
                self.minted.push(Item::TypeDef(TypeDef {
                    name: Ident {
                        name: alias.clone(),
                        span,
                    },
                    generic_params: Vec::new(),
                    body,
                    function: false,
                    span,
                }));
            }
            *field = named(&alias, Vec::new());
        }
    }

    fn rewrite_block(&mut self, block: &mut Block, binding: &HashMap<String, TypeExpr>) {
        for e in &mut block.exprs {
            self.rewrite_expr(e, binding);
        }
    }

    fn rewrite_expr(&mut self, e: &mut Expr, binding: &HashMap<String, TypeExpr>) {
        match e {
            Expr::Ident(id)
                if binding.contains_key(&id.name) && self.locals.contains_key(&id.name) =>
            {
                id.name = self.locals[&id.name].clone();
            }
            Expr::Ident(id) => {
                // A value named by a parameter bound to an application is
                // named by that application's head (`T` → `Option`).
                if let Some(TypeExpr::Named { name, generics, .. }) =
                    binding.get(&id.name).map(|t| self.structured(t))
                {
                    if !generics.is_empty() {
                        id.name = name;
                    }
                }
                match self.locals.get(&id.name) {
                    Some(local) => id.name = local.clone(),
                    None => self.rewrite_expr_name(&mut id.name, binding, id.span),
                }
            }
            Expr::Constructor {
                name,
                type_args,
                args,
                ..
            } => {
                // An empty list holds what is written between its
                // parentheses: `List(Int)()`.
                if name.name == "List" && !type_args.is_empty() {
                    let mut of = std::mem::take(type_args);
                    of.iter_mut().for_each(|t| self.rewrite_type(t, binding));
                    let list = self.structured(&named("List", of));
                    self.call_results.insert(name.span.piece, list);
                    return;
                }
                let errors = self.errors.len();
                for a in args.iter_mut() {
                    self.rewrite_expr(a, binding);
                }
                let handed = self.handed_types(None, args);
                self.note_site(&name.name, name.span);
                if !holds_one(&name.name, None, args) {
                    self.resolve_call(&mut name.name, type_args, handed, binding, name.span);
                }
                self.type_by_destination(&name.name, args.iter_mut().collect(), errors);
            }
            Expr::MethodCall {
                receiver,
                method,
                type_args,
                args,
                ..
            } => {
                let errors = self.errors.len();
                self.rewrite_expr(receiver, binding);
                for a in args.iter_mut() {
                    self.rewrite_expr(a, binding);
                }
                self.check_entry(receiver, method, args);
                let message = self.messages.contains(&method.name);
                let value = if message {
                    self.static_type(receiver)
                } else {
                    None
                };
                let handed = self.handed_types((!message).then_some(&**receiver), args);
                self.note_site(&method.name, method.span);
                let asked = value.as_ref().filter(|_| type_args.is_empty());
                let asked = asked.and_then(|value| self.message_to(value, &method.name, &handed));
                match asked {
                    Some(of) => {
                        method.name = self.enqueue(&method.name, &of);
                        self.type_by_destination(&method.name, args.iter_mut().collect(), errors);
                    }
                    None if holds_one(&method.name, Some(receiver), args) => {}
                    None => {
                        self.resolve_call(&mut method.name, type_args, handed, binding, method.span)
                    }
                }
                if !message {
                    let parts = std::iter::once(&mut **receiver).chain(args.iter_mut());
                    self.type_by_destination(&method.name, parts.collect(), errors);
                }
                if let Some(value) = value {
                    let message_ty = self.structured(&named(&method.name, Vec::new()));
                    self.instantiate_command(&message_ty, &value);
                }
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                self.rewrite_expr(scrutinee, binding);
                let variants = self
                    .static_type(scrutinee)
                    .map(|t| self.variants_of(&t))
                    .unwrap_or_default();
                for arm in arms {
                    if let Some(v) = variants
                        .iter()
                        .find(|v| head_of(v) == head_of(&arm.param_ty))
                    {
                        complete_arm(&mut arm.param_ty, v, &|n| self.is_generic_decl(n));
                    }
                    self.rewrite_arm(arm, binding);
                }
            }
            Expr::Try { inner, .. } => self.rewrite_expr(inner, binding),
            Expr::Lambda {
                params,
                return_ty,
                body,
                ..
            } => {
                let saved = (self.locals.clone(), self.named_values.clone());
                for p in params {
                    self.tell_apart(&mut p.ty, binding);
                    self.rewrite_type(&mut p.ty, binding);
                    self.bind_local(&p.ty);
                }
                self.rewrite_type(return_ty, binding);
                self.rewrite_block(body, binding);
                (self.locals, self.named_values) = saved;
            }
            Expr::ProductValue { fields, .. } => {
                for f in fields {
                    self.rewrite_expr(f, binding);
                }
            }
            Expr::FieldAccess {
                receiver, field, ..
            } => {
                self.rewrite_expr(receiver, binding);
                let written = field.name.clone();
                self.rewrite_expr_name(&mut field.name, binding, field.span);
                // A field of instantiated type is still written by its
                // head (`Node.Key` for a `Key<String>` field), and the
                // receiver's own fields say which instantiation it is
                // (`Compared.Expected` of a `Compared<Option<Int>>` is an
                // `Expected<Option<Int>>`, whatever `T` binds to).
                let fields = self.static_type(receiver).and_then(|t| self.body_of(&t));
                if let Some(TypeExpr::Product { fields, .. }) = fields {
                    if let Some(f) = fields.iter().find(|f| {
                        matches!(f, TypeExpr::Named { generics, .. } if !generics.is_empty())
                            && head_of(f) == Some(written.as_str())
                    }) {
                        field.name = type_expr_canonical(f);
                    }
                }
            }
            Expr::JsonLit { parts, .. } => {
                for p in parts {
                    let crate::ast::LitPart::Interp(inner) = p else {
                        continue;
                    };
                    self.rewrite_expr(inner, binding);
                    // A hole is written by `Encoded`, by a member of the
                    // family when it holds a `List(T)`.
                    let Some(of) = self.static_type(inner) else {
                        continue;
                    };
                    if self.is_written(&of) {
                        if let Some((name, _)) = self.infer_member("Encoded", &[of]) {
                            **inner = (**inner).clone().to(&name);
                        }
                    } else if head_of(&self.bare(&of)) == Some("List") {
                        let ty = type_expr_canonical(&of);
                        self.errors.push(CanonError::CheckError {
                            message: format!(
                                "nothing says how a `{ty}` is written in JSON: write `{ty} => Encoded`"
                            ),
                            span: inner.span(),
                        });
                    }
                }
            }
            Expr::HtmlLit { parts, .. } | Expr::FormatLit { parts, .. } => {
                for p in parts {
                    if let crate::ast::LitPart::Interp(inner) = p {
                        self.rewrite_expr(inner, binding);
                    }
                }
            }
            Expr::Await { inner, .. } => self.rewrite_expr(inner, binding),
            Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {}
        }
    }

    /// Whether a passage says how `ty`, or each `ty` of a list, is
    /// written in JSON.
    fn is_written(&self, ty: &TypeExpr) -> bool {
        let writers = self.plain_sigs.get("Encoded");
        std::iter::once(ty.clone())
            .chain(self.bases(ty))
            .any(|ty| match &ty {
                TypeExpr::Named { name, generics, .. } if name == "List" => {
                    generics.iter().all(|of| self.is_written(of))
                }
                ty => {
                    let is_it = |of: &TypeExpr| type_expr_canonical(of) == type_expr_canonical(ty);
                    writers.is_some_and(|all| all.iter().any(|(of, _)| of.iter().any(is_it)))
                }
            })
    }

    /// What an entry that is itself a container holds is known here only:
    /// a `List<List<Int>>` hands no `List<String>` to a lambda.
    fn check_entry(&mut self, receiver: &Expr, method: &Ident, args: &[Expr]) {
        let ("Filter" | "List", [Expr::Lambda { params, .. }]) = (&method.name[..], args) else {
            return;
        };
        let ([param], Some(list)) = (&params[..], self.static_type(receiver)) else {
            return;
        };
        let held = |ty: &TypeExpr| match self.bare(ty) {
            TypeExpr::Named { generics, .. } => generics,
            _ => Vec::new(),
        };
        let [entry] = &held(&list)[..] else {
            return;
        };
        let (entry, taken) = (self.bare(entry), self.bare(&param.ty));
        if head_of(&entry) != head_of(&taken) || held(&entry).is_empty() {
            return;
        }
        let (entry, taken) = (type_expr_canonical(&entry), type_expr_canonical(&taken));
        if entry != taken && !entry.contains(OPEN) {
            self.errors.push(CanonError::CheckError {
                message: format!(
                    "`{0}` gives each `{entry}` of the list, not a `{taken}`",
                    method.name
                ),
                span: method.span,
            });
        }
    }

    /// A type down to what its newtypes wrap, its arguments too. One that
    /// holds itself (`Tree = List<Tree>`) keeps its name.
    fn bare(&self, ty: &TypeExpr) -> TypeExpr {
        let mut ty = self.structured(ty);
        while let Some(next) = self.unalias(&ty) {
            if self.holds(&next, &ty, &mut Vec::new()) {
                return ty;
            }
            ty = next;
        }
        if let TypeExpr::Named { generics, .. } = &mut ty {
            for g in generics {
                *g = self.bare(g);
            }
        }
        ty
    }

    /// Whether `ty`, its newtypes opened, reaches `held`.
    fn holds(&self, ty: &TypeExpr, held: &TypeExpr, seen: &mut Vec<String>) -> bool {
        let name = crate::ast::type_expr_canonical(ty);
        if name == crate::ast::type_expr_canonical(held) {
            return true;
        }
        if seen.contains(&name) {
            return false;
        }
        seen.push(name);
        let TypeExpr::Named { generics, .. } = ty else {
            return false;
        };
        generics.iter().any(|g| self.holds(g, held, seen))
            || (self.unalias(ty)).is_some_and(|next| self.holds(&next, held, seen))
    }

    fn rewrite_arm(&mut self, arm: &mut MatchArm, binding: &HashMap<String, TypeExpr>) {
        self.rewrite_type(&mut arm.param_ty, binding);
        self.rewrite_type(&mut arm.return_ty, binding);
        let saved = (self.locals.clone(), self.named_values.clone());
        match &arm.param_ty {
            TypeExpr::Named { name, generics, .. }
                if matches!(name.as_str(), "Some" | "Ok" | "Err") && generics.len() == 1 =>
            {
                self.bind_local(&generics[0].clone());
            }
            ty => self.bind_local(&ty.clone()),
        }
        self.rewrite_block(&mut arm.body, binding);
        (self.locals, self.named_values) = saved;
    }

    /// Mint the concrete copies for one instantiation: the typedef
    /// (when `head` names one) and every function-family member.
    /// Verify each bound at the point the parameter is bound to a
    /// concrete type. Instantiation is where a constraint can finally be
    /// decided — the schema itself says nothing about which types will
    /// arrive — so the error lands on the application that chose them.
    /// Outside the expansion of queued instantiations, a call is the
    /// program's own: what it instantiates is reported there.
    fn note_site(&mut self, name: &str, span: Span) {
        if !self.expanding {
            self.site = Some((name.to_string(), span));
        }
    }

    fn order_failure<'a>(&'a self, mut name: &'a str) -> Option<&'static str> {
        for _ in 0..=self.aliases.len() + self.orders.len() {
            match self.orders.get(name) {
                Some(Order::Checked) => return None,
                Some(Order::By(field)) => name = field,
                Some(Order::Contradiction) => {
                    return Some("comparing a value with itself must yield Equal")
                }
                None => match self.aliases.get(name).and_then(TypeExpr::simple_name) {
                    Some(base) => name = base,
                    None => break,
                },
                _ => break,
            }
        }
        // A user-defined comparator is a premise of the generic proof.
        // Reject a contradiction above, but do not reject valid orders
        // just because their bodies are outside the projection fragment.
        None
    }

    /// The bounds of the type `head` and of the family building it: a
    /// name can be both (`Shown<T> = String` plus `<T: Ord>(…) =>
    /// Shown<T>`), and the bound may be written on either.
    fn check_type_bounds(&mut self, head: &str, args: &[TypeExpr]) {
        let mut param_lists: Vec<Vec<crate::ast::GenericParam>> = Vec::new();
        if let Some(td) = self.type_schemas.get(head) {
            param_lists.push(td.generic_params.clone());
        }
        if let Some(members) = self.func_schemas.get(head) {
            // A member speaks of the arguments its result writes: the
            // `K: Ord` of `(Key<K> * Map<K, V>) => Option<Value<V>>` is
            // no bound on `Value`.
            param_lists.extend(members.iter().filter_map(|f| {
                let TypeExpr::Named { generics, .. } = constructed(&f.return_ty)? else {
                    return None;
                };
                let written = |g: &TypeExpr| {
                    let params = f.generic_params.iter();
                    let mut params = params.filter(|p| Some(&p.name.name[..]) == g.simple_name());
                    params.next().cloned()
                };
                generics.iter().map(written).collect::<Option<Vec<_>>>()
            }));
        }
        self.check_bounds(&param_lists, args);
    }

    fn check_bounds(&mut self, param_lists: &[Vec<crate::ast::GenericParam>], args: &[TypeExpr]) {
        for (param, arg) in param_lists.iter().flatten().zip(
            param_lists
                .iter()
                .flat_map(|list| args.iter().take(list.len())),
        ) {
            let Some(TypeExpr::Named { name: bound, .. }) = &param.bound else {
                continue;
            };
            let TypeExpr::Named { name: arg_name, .. } = arg else {
                continue;
            };
            // A newtype inherits its base's operations, bounds included:
            // `Entity = Int` is `Ord` because `Int` is.
            let mut base = arg.clone();
            let mut satisfied = false;
            for _ in 0..=self.aliases.len() {
                let named = match &base {
                    TypeExpr::Named { name, .. } => name.clone(),
                    _ => break,
                };
                if self.constraint_impls.contains(&(bound.clone(), named)) {
                    satisfied = true;
                    break;
                }
                match self.unalias(&base) {
                    Some(next) => base = next,
                    None => break,
                }
            }
            let reason = if !satisfied {
                format!("nothing gives a `{bound}` from two `{arg_name}`")
            } else if bound == "Ord" && !self.orders.is_empty() {
                let Some(reason) = head_of(&base).and_then(|b| self.order_failure(b)) else {
                    continue;
                };
                reason.to_string()
            } else {
                continue;
            };
            if !self.unsatisfied.insert((bound.clone(), arg_name.clone())) {
                continue;
            }
            let (message, span) = match &self.site {
                Some((call, span)) => (
                    format!("`{call}` needs `{arg_name}` to {UNSATISFIED} `{bound}`: {reason}"),
                    *span,
                ),
                None => (
                    format!("`{arg_name}` does not {UNSATISFIED} `{bound}`: {reason}"),
                    param.span,
                ),
            };
            self.errors.push(CanonError::CheckError { message, span });
        }
    }

    fn instantiate(&mut self, head: &str, args: &[TypeExpr]) {
        let mangled = mangle(head, args);
        self.check_type_bounds(head, args);
        if let Some(schema) = self.type_schemas.get(head).cloned() {
            if schema.generic_params.len() != args.len() {
                self.arity_error(
                    head,
                    schema.generic_params.len(),
                    args.len(),
                    schema.name.span,
                );
                return;
            }
            let binding = make_binding(&schema.generic_params, args);
            let mut body = schema.body.clone();
            self.rewrite_type(&mut body, &binding);
            // Substitution can reorder same-head components
            // (`Box<A> * Box<B>` under A=String, B=Int), so the minted
            // body re-sorts into canonical order — the copy is compiler
            // output and must pass the same checks as source.
            sort_canonical(&mut body);
            self.minted.push(Item::TypeDef(TypeDef {
                name: Ident {
                    name: mangled.clone(),
                    span: schema.name.span,
                },
                generic_params: Vec::new(),
                body,
                function: schema.function,
                span: schema.span,
            }));
        }
        if let Some(members) = self.func_schemas.get(head).cloned() {
            for schema in members {
                if !is_identity(&schema, &self.type_schemas) {
                    continue;
                }
                if schema.generic_params.len() != args.len() {
                    self.arity_error(
                        head,
                        schema.generic_params.len(),
                        args.len(),
                        schema.name.span,
                    );
                    continue;
                }
                self.mint_member(&schema, args, Some(&mangled));
            }
        }
        // A zero-data variant instantiation mints nothing: it exists
        // only as a name inside its union's instantiated body.
    }

    fn instantiate_member(&mut self, surface: &str, index: usize, args: &[TypeExpr]) {
        let schema = self.func_schemas[surface][index].clone();
        self.check_bounds(std::slice::from_ref(&schema.generic_params), args);
        if let Some(alias) = self.member_alias(&schema, args) {
            let binding = make_binding(&schema.generic_params, args);
            let mut copy = schema.clone();
            copy.generic_params = Vec::new();
            self.rewrite_function(&mut copy, &binding);
            let built = crate::ast::constructed_type_name(&copy.return_ty);
            if let Some(built) = built {
                rename_constructed(&mut copy.return_ty, &built, &alias);
                if let Some(r) = copy.receiver.as_mut().filter(|r| r.name == built) {
                    r.name = alias.clone();
                }
                self.minted.push(Item::TypeDef(TypeDef {
                    name: Ident {
                        name: alias,
                        span: schema.name.span,
                    },
                    generic_params: Vec::new(),
                    body: named(&built, Vec::new()),
                    function: false,
                    span: schema.span,
                }));
                self.minted.push(Item::Function(copy));
                return;
            }
        }
        let name = match constructed(&schema.return_ty) {
            Some(TypeExpr::Named { name, .. }) if self.is_generic_decl(name) => {
                let mut target = constructed(&schema.return_ty).cloned();
                if let Some(t) = &mut target {
                    self.rewrite_type(t, &make_binding(&schema.generic_params, args));
                }
                match target {
                    Some(TypeExpr::Named { name, .. }) => Some(name),
                    _ => None,
                }
            }
            _ => None,
        };
        self.mint_member(&schema, args, name.as_deref());
    }

    /// The type an instance of a generic member constructs, when the
    /// member builds a plain type from a container application
    /// (`<T>(Option<T>^2) => Eq` at `Int`): the instances differ only by
    /// what their containers hold, which nothing after this pass sees,
    /// so each constructs a newtype of its own (`Eq<Option<Int>>`).
    fn member_alias(&self, schema: &FunctionDef, args: &[TypeExpr]) -> Option<String> {
        let built = constructed(&schema.return_ty)?;
        let TypeExpr::Named { name, generics, .. } = built else {
            return None;
        };
        if schema.name.name != "Self" {
            return None;
        }
        let container = |ty: &TypeExpr| {
            let ty = match ty {
                TypeExpr::Repeat { ty, .. } => ty,
                ty => ty,
            };
            matches!(ty, TypeExpr::Named { name, generics, .. }
                if !generics.is_empty()
                    && matches!(name.as_str(), "Future" | "List" | "Option" | "Result" | "Stream"))
        };
        let inputs = schema.params.iter().flat_map(|p| match &p.ty {
            TypeExpr::Product { fields, .. } => fields.iter().collect(),
            ty => vec![ty],
        });
        let inputs: Vec<&TypeExpr> = inputs.collect();
        // `<T, E>(Bool * Try<T, E>) => Result<Again<T>, E>`: instances that
        // differ by `E` alone build one type, whichever input is piped.
        let mut told = HashSet::new();
        mentioned_names(built, &mut told);
        let open = |p: &GenericParam| !told.contains(&p.name.name);
        let alike = inputs.len() > 1
            && self.type_schemas.contains_key(name)
            && schema.generic_params.iter().any(open);
        let plain = generics.is_empty() && !self.is_generic_decl(name);
        if !alike && !(plain && inputs.iter().any(|ty| container(ty))) {
            return None;
        }
        // Named by its inputs: two members of one family instantiated at
        // the same arguments stay apart.
        let binding = make_binding(&schema.generic_params, args);
        let inputs: Vec<TypeExpr> = inputs
            .into_iter()
            .map(|ty| self.structured(&substitute(ty, &binding)))
            .collect();
        Some(mangle(name, &inputs))
    }

    /// One concrete copy of a family member. A `Self`-normalized
    /// constructor keeps its name — its identity is the receiver, which
    /// `rewrite_function` renames to the instantiation; a named one takes
    /// `name` when its constructed type is generic.
    fn mint_member(&mut self, schema: &FunctionDef, args: &[TypeExpr], name: Option<&str>) {
        let binding = make_binding(&schema.generic_params, args);
        let mut copy = schema.clone();
        copy.generic_params = Vec::new();
        if copy.name.name != "Self" {
            if let Some(name) = name {
                copy.name = Ident {
                    name: name.to_string(),
                    span: schema.name.span,
                };
            }
        }
        self.rewrite_function(&mut copy, &binding);
        self.minted.push(Item::Function(copy));
    }

    // ── Inference ────────────────────────────────────────────────────
    //
    // A call that spells no type arguments takes them from the values it
    // is handed: the value piped in and the arguments. The written
    // arguments are for what nothing else gives — a root like
    // `Map<String, Int>()`.

    /// A rewritten type read back structured: minted flat names expand
    /// to the application they spell, recursively.
    fn structured(&self, ty: &TypeExpr) -> TypeExpr {
        match ty {
            TypeExpr::Named { name, generics, .. } => {
                if let Some((head, args)) = self.applications.get(name) {
                    return named(head, args.iter().map(|a| self.structured(a)).collect());
                }
                named(name, generics.iter().map(|g| self.structured(g)).collect())
            }
            other => other.clone(),
        }
    }

    /// One alias step: the type a newtype or alias names, its
    /// parameters substituted (`Rest<String, Int>` → `Map<String, Int>`).
    fn unalias(&self, ty: &TypeExpr) -> Option<TypeExpr> {
        let TypeExpr::Named { name, generics, .. } = ty else {
            return None;
        };
        let body = if let Some(td) = self.type_schemas.get(name) {
            if td.generic_params.len() != generics.len() {
                return None;
            }
            substitute(&td.body, &make_binding(&td.generic_params, generics))
        } else {
            self.aliases.get(name)?.clone()
        };
        matches!(body, TypeExpr::Named { .. }).then(|| self.structured(&body))
    }

    /// The types that `ty` is a name for, from the nearest.
    fn bases(&self, ty: &TypeExpr) -> impl Iterator<Item = TypeExpr> + '_ {
        std::iter::successors(self.unalias(ty), |ty| self.unalias(ty)).take(20)
    }

    /// A type's body with its parameters substituted, when it is a
    /// product or union (`Node<String, Int>` → its three fields).
    fn body_of(&self, ty: &TypeExpr) -> Option<TypeExpr> {
        let mut cur = self.structured(ty);
        for _ in 0..20 {
            let TypeExpr::Named { name, generics, .. } = &cur else {
                return None;
            };
            let body = match self.type_schemas.get(name) {
                Some(td) if td.generic_params.len() == generics.len() => {
                    substitute(&td.body, &make_binding(&td.generic_params, generics))
                }
                _ => self.aliases.get(name)?.clone(),
            };
            match body {
                TypeExpr::Named { .. } => cur = self.structured(&body),
                other => return Some(other),
            }
        }
        None
    }

    /// The static type of a rewritten expression, as far as inference
    /// needs one: a name is its own type (the only names are type names),
    /// a literal its primitive, a field its declared type.
    /// The plain union a payload-less variant `name` belongs to (`Bool`,
    /// built in, for `True`), unless the name is also a type of its own.
    fn union_of(&self, name: &str) -> Option<String> {
        if self.aliases.contains_key(name) {
            return None;
        }
        if matches!(name, "False" | "True") {
            return Some("Bool".to_string());
        }
        self.aliases.iter().find_map(|(union, body)| match body {
            TypeExpr::Union { variants, .. }
                if variants.iter().any(|v| {
                    matches!(v, TypeExpr::Named { name: n, generics, .. }
                        if n == name && generics.is_empty())
                }) =>
            {
                Some(union.clone())
            }
            _ => None,
        })
    }

    fn static_type(&self, e: &Expr) -> Option<TypeExpr> {
        match e {
            Expr::Ident(id) => Some(
                self.named_values
                    .get(&id.name)
                    .cloned()
                    .unwrap_or_else(|| self.structured(&named(&id.name, Vec::new()))),
            ),
            Expr::StringLit { .. } | Expr::FormatLit { .. } => Some(named("String", Vec::new())),
            Expr::IntLit { .. } => Some(named("Int", Vec::new())),
            Expr::FloatLit { .. } => Some(named("Float", Vec::new())),
            // A dispatch that spells its arms' type is that type.
            Expr::Match { arms, .. } => match &arms.first()?.return_ty {
                TypeExpr::Named { name, .. } if crate::ast::is_type_name(name) => {
                    Some(self.structured(&arms[0].return_ty))
                }
                _ => None,
            },
            Expr::Constructor { name, .. } | Expr::MethodCall { method: name, .. }
                if self.call_results.contains_key(&name.span.piece) =>
            {
                Some(self.call_results[&name.span.piece].clone())
            }
            Expr::Constructor { name, args, .. } if name.name == "Some" && args.len() == 1 => {
                Some(named("Option", vec![self.static_type(&args[0])?]))
            }
            Expr::MethodCall {
                receiver,
                method,
                args,
                ..
            } if method.name == "Some" && args.is_empty() => {
                Some(named("Option", vec![self.static_type(receiver)?]))
            }
            // Half a `Result`: what it holds says nothing of the other side.
            Expr::Constructor { name, .. } if matches!(name.name.as_str(), "Err" | "Ok") => None,
            Expr::Constructor { name, args, .. }
            | Expr::MethodCall {
                method: name, args, ..
            } if self.plain_result(e, &name.name, args).is_some() => {
                self.plain_result(e, &name.name, args)
            }
            Expr::Constructor { name, args, .. } if name.name == "List" && !args.is_empty() => {
                let first = match &args[0] {
                    Expr::ProductValue { fields, .. } => fields.first()?,
                    one => one,
                };
                Some(named("List", vec![self.static_type(first)?]))
            }
            // A bare tag is a value of its union: `List(True() * False())`
            // holds `Bool`s.
            Expr::Constructor { name, args, .. }
                if args.is_empty() && self.union_of(&name.name).is_some() =>
            {
                self.union_of(&name.name).map(|u| named(&u, Vec::new()))
            }
            Expr::Constructor { name, .. } if crate::ast::is_type_name(&name.name) => {
                Some(self.structured(&named(&name.name, Vec::new())))
            }
            Expr::MethodCall {
                receiver,
                method,
                args,
                ..
            } => match method.name.as_str() {
                // A fold is what its lambda returns.
                "Folded" => args
                    .iter()
                    .flat_map(|a| match a {
                        Expr::ProductValue { fields, .. } => fields.iter().collect(),
                        one => vec![one],
                    })
                    .find_map(|a| match a {
                        Expr::Lambda { return_ty, .. } => Some(self.structured(return_ty)),
                        _ => None,
                    }),
                // An inherited operation is the base's, result included:
                // `Speed -> Sum(1)` is an `Int`.
                "Sum" | "Difference" | "Product" | "Quotient" | "Remainder" | "BitAnd"
                | "BitOr" | "BitXor" | "ShiftedLeft" | "ShiftedRight" => {
                    let mut ty = self.static_type(receiver)?;
                    for _ in 0..=self.aliases.len() {
                        match self.unalias(&ty) {
                            Some(base) => ty = base,
                            None => break,
                        }
                    }
                    Some(ty)
                }
                "Joined" | "Append" | "Skip" | "Take" => self.static_type(receiver),
                // `List = Mine` says what is a list already.
                "List" if args.is_empty() => self.static_type(receiver),
                name if head_of(&named(name, Vec::new()))
                    .is_some_and(|h| self.messages.contains(h)) =>
                {
                    self.static_type(receiver)
                }
                name if matches!(
                    crate::ast::builtin_method_alias(name),
                    Some("get" | "first")
                ) =>
                {
                    let mut list = self.static_type(receiver)?;
                    for _ in 0..20 {
                        match &list {
                            TypeExpr::Named { name, generics, .. }
                                if name == "List" && generics.len() == 1 =>
                            {
                                return Some(named("Option", generics.clone()));
                            }
                            _ => list = self.unalias(&list)?,
                        }
                    }
                    None
                }
                name if crate::ast::builtin_method_alias(name) == Some("byteAt") => {
                    Some(named("Option", vec![named("Byte", Vec::new())]))
                }
                name if crate::ast::is_type_name(name) => {
                    let ty = self.structured(&named(name, Vec::new()));
                    // Applying a function-typed input yields its result.
                    match self.body_of(&ty) {
                        Some(TypeExpr::Function { return_ty, .. }) => {
                            Some(self.structured(&return_ty))
                        }
                        _ => Some(ty),
                    }
                }
                _ => None,
            },
            Expr::FieldAccess {
                receiver, field, ..
            } => {
                let recv = self.static_type(receiver)?;
                // A repetition's component is its element (`Option.2`).
                if field.name.bytes().all(|b| b.is_ascii_digit()) {
                    return Some(recv);
                }
                // A newtype's one component is named by its base
                // (`Entity.Int` on `Entity = Int`), however far it is.
                let mut bases = self.bases(&recv);
                if let Some(base) = bases.find(|b| head_of(b) == Some(field.name.as_str())) {
                    return Some(base);
                }
                let TypeExpr::Product { fields, .. } = self.body_of(&recv)? else {
                    return None;
                };
                let wanted = self.structured(&named(&field.name, Vec::new()));
                fields.into_iter().find(|f| {
                    type_expr_canonical(f) == type_expr_canonical(&wanted)
                        || head_of(f) == head_of(&wanted)
                })
            }
            Expr::Lambda {
                params,
                return_ty,
                span,
                ..
            } => Some(TypeExpr::Function {
                generic_params: Vec::new(),
                params: params.iter().map(|p| self.structured(&p.ty)).collect(),
                return_ty: Box::new(self.structured(return_ty)),
                span: *span,
            }),
            Expr::Try { inner, .. } => match self.static_type(inner)? {
                TypeExpr::Named { name, generics, .. }
                    if matches!(name.as_str(), "Result" | "Option") && !generics.is_empty() =>
                {
                    Some(generics[0].clone())
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// What a call to a non-generic constructor returns: the member whose
    /// inputs the handed values' heads match, or the only member of that
    /// arity. `None` for a name with no such member, or a member that
    /// relabels to its own name (the plain construction the caller types
    /// anyway).
    fn plain_result(&self, call: &Expr, name: &str, args: &[Expr]) -> Option<TypeExpr> {
        let members = self.plain_sigs.get(name)?;
        let receiver = match call {
            Expr::MethodCall { receiver, .. } => Some(&**receiver),
            _ => None,
        };
        let handed = self.handed_types(receiver, args);
        let heads: Vec<Option<&str>> = handed.iter().map(head_of).collect();
        let fits: Vec<&(Vec<TypeExpr>, TypeExpr)> = members
            .iter()
            .filter(|(inputs, _)| inputs.len() == handed.len())
            .collect();
        let (_, ret) = fits
            .iter()
            .find(|(inputs, _)| {
                inputs
                    .iter()
                    .zip(&heads)
                    .all(|(i, h)| h.is_some() && head_of(i) == *h)
            })
            // A value already of that name keeps it.
            .or_else(|| (fits.len() == 1 && heads != [Some(name)]).then(|| &fits[0]))
            .copied()?;
        (head_of(ret) != Some(name)).then(|| self.structured(ret))
    }

    /// Bind `params` in `pattern` so it describes `concrete`, walking the
    /// concrete side through its aliases. `false` leaves `binding` as it
    /// was.
    fn unify(
        &self,
        pattern: &TypeExpr,
        concrete: &TypeExpr,
        params: &[String],
        binding: &mut HashMap<String, TypeExpr>,
        loose: bool,
    ) -> bool {
        // A lambda fills a function type input by its signature.
        if let (
            TypeExpr::Function {
                params: p_params,
                return_ty: p_ret,
                ..
            },
            TypeExpr::Function {
                params: c_params,
                return_ty: c_ret,
                ..
            },
        ) = (pattern, concrete)
        {
            let mut trial = binding.clone();
            let fits = p_params.len() == c_params.len()
                && p_params.iter().zip(c_params).all(|(p, c)| {
                    self.unify(p, c, params, &mut trial, loose) || self.reads_as_bound(p, c, &trial)
                })
                && self.unify(p_ret, c_ret, params, &mut trial, loose);
            if fits {
                *binding = trial;
            }
            return fits;
        }
        let TypeExpr::Named {
            name: p_name,
            generics: p_args,
            ..
        } = pattern
        else {
            return false;
        };
        if matches!(concrete, TypeExpr::Function { .. }) {
            return self
                .unalias_pattern(pattern)
                .is_some_and(|p| self.unify(&p, concrete, params, binding, loose));
        }
        if p_args.is_empty() && params.contains(p_name) {
            return match binding.get(p_name) {
                Some(bound) => {
                    agrees(bound, concrete)
                        || loose && self.bases(concrete).any(|b| agrees(bound, &b))
                }
                None if is_open(concrete) => true,
                None => {
                    binding.insert(p_name.clone(), concrete.clone());
                    true
                }
            };
        }
        let mut cur = concrete.clone();
        for _ in 0..20 {
            if let TypeExpr::Named { name, generics, .. } = &cur {
                if name == p_name && generics.len() == p_args.len() {
                    let mut trial = binding.clone();
                    if p_args
                        .iter()
                        .zip(generics)
                        .all(|(p, c)| self.unify(p, c, params, &mut trial, loose))
                    {
                        *binding = trial;
                        return true;
                    }
                }
            }
            match self.unalias(&cur) {
                Some(next) => cur = next,
                None => break,
            }
        }
        // Loosely, the pattern walks its own aliases too: a `Key<K>`
        // input (`Key<K> = K`) takes a plain `String`.
        loose
            && self
                .unalias_pattern(pattern)
                .is_some_and(|p| self.unify(&p, concrete, params, binding, loose))
    }

    /// A lambda's input naming a newtype of what the parameter is already
    /// bound to: `(Shift) => Int` over a `List<Int>` (`Shift = Int`)
    /// reads each `Int` as a `Shift`.
    fn reads_as_bound(
        &self,
        pattern: &TypeExpr,
        concrete: &TypeExpr,
        binding: &HashMap<String, TypeExpr>,
    ) -> bool {
        let TypeExpr::Named { name, generics, .. } = pattern else {
            return false;
        };
        let Some(bound) = binding.get(name).filter(|_| generics.is_empty()) else {
            return false;
        };
        let bound = type_expr_canonical(bound);
        let mut cur = concrete.clone();
        for _ in 0..20 {
            match self.unalias(&cur) {
                Some(next) if type_expr_canonical(&next) == bound => return true,
                Some(next) => cur = next,
                None => return false,
            }
        }
        false
    }

    /// One alias step of a pattern, its own parameters left in place.
    fn unalias_pattern(&self, pattern: &TypeExpr) -> Option<TypeExpr> {
        let TypeExpr::Named { name, generics, .. } = pattern else {
            return None;
        };
        let body = match self.type_schemas.get(name) {
            Some(td) if td.generic_params.len() == generics.len() => {
                substitute(&td.body, &make_binding(&td.generic_params, generics))
            }
            _ => self.aliases.get(name)?.clone(),
        };
        // `List = List<Int>` names a builtin after itself: the checker
        // reports the duplicate, unaliasing it would never end.
        if matches!(&body, TypeExpr::Named { name: own, .. } if own == name) {
            return None;
        }
        matches!(body, TypeExpr::Named { .. } | TypeExpr::Function { .. }).then_some(body)
    }

    /// Bind `params` from the handed values through `patterns`, `Some`
    /// once every parameter is bound. Values land by their own type first — a pattern naming the
    /// value's type, not a bare parameter — and only then loosely, where
    /// a bare parameter or an alias of the value's type takes it. With
    /// `every`, a value that lands nowhere rejects the member: a call
    /// hands a member exactly its inputs.
    fn bind_from(
        &self,
        params: &[String],
        patterns: &[TypeExpr],
        values: &[TypeExpr],
        every: bool,
    ) -> Option<Vec<TypeExpr>> {
        self.bind_values(params, patterns, values, every, false)
    }

    /// `bind_from`, `exact` taking each value only as the type it is: a
    /// bare parameter still takes anything.
    fn bind_values(
        &self,
        params: &[String],
        patterns: &[TypeExpr],
        values: &[TypeExpr],
        every: bool,
        exact: bool,
    ) -> Option<Vec<TypeExpr>> {
        let mut binding = HashMap::new();
        let mut used = vec![false; patterns.len()];
        let mut landed = vec![false; values.len()];
        for loose in [false, true] {
            for (v, value) in values.iter().enumerate() {
                if landed[v] {
                    continue;
                }
                for (i, pattern) in patterns.iter().enumerate() {
                    let bare = matches!(pattern, TypeExpr::Named { name, generics, .. }
                        if generics.is_empty() && params.contains(name));
                    if used[i] || (bare && !loose) {
                        continue;
                    }
                    if self.unify(
                        pattern,
                        value,
                        params,
                        &mut binding,
                        loose && (bare || !exact),
                    ) {
                        used[i] = true;
                        landed[v] = true;
                        break;
                    }
                }
            }
        }
        if every && landed.contains(&false) {
            return None;
        }
        params.iter().map(|p| binding.get(p).cloned()).collect()
    }

    /// The instantiated name a call to `name` without type arguments
    /// resolves to, when the handed values bind a family member's
    /// parameters (`map -> Length` → the `Map<K, V>` member).
    fn infer_member(&mut self, name: &str, values: &[TypeExpr]) -> Option<(String, TypeExpr)> {
        self.infer_member_within(name, values, self.aliases.len())
    }

    fn infer_member_within(
        &mut self,
        name: &str,
        values: &[TypeExpr],
        unwraps: usize,
    ) -> Option<(String, TypeExpr)> {
        let members = self.func_schemas.get(name)?.clone();
        // A member every value fits exactly wins over one they reach
        // loosely (`List<E> * Result<T, E>` over `List<T>^2`).
        let candidates = [true, false]
            .into_iter()
            .flat_map(|exact| members.iter().enumerate().map(move |m| (exact, m)));
        for (exact, (index, schema)) in candidates {
            let params: Vec<String> = schema
                .generic_params
                .iter()
                .map(|g| g.name.name.clone())
                .collect();
            // A repetition takes as many values as it counts.
            let patterns: Vec<TypeExpr> = schema
                .params
                .iter()
                .flat_map(|p| match &p.ty {
                    TypeExpr::Repeat { ty, count, .. } => vec![(**ty).clone(); *count as usize],
                    ty => vec![ty.clone()],
                })
                .collect();
            // `Bool -> Contains` names a `Contains = Bool`: it asks nothing.
            if values.len() < patterns.len() && self.aliases.contains_key(name) {
                continue;
            }
            let Some(args) = self.bind_values(&params, &patterns, values, true, exact) else {
                continue;
            };
            let result = substitute(
                &schema.return_ty,
                &make_binding(&schema.generic_params, &args),
            );
            let resolved = if is_identity(schema, &self.type_schemas) {
                self.enqueue(name, &args)
            } else {
                self.enqueue_member(name, index, &args)
            };
            return Some((resolved, result));
        }
        // A newtype is what it wraps: `Required<Option<Int>>` reaches the
        // member taking an `Option<T>`.
        let mut changed = false;
        let wrapped: Vec<TypeExpr> = values
            .iter()
            .map(|v| match self.unalias(&self.structured(v)) {
                Some(base @ TypeExpr::Named { .. }) => {
                    changed = true;
                    base
                }
                _ => v.clone(),
            })
            .collect();
        if changed && unwraps > 0 {
            return self.infer_member_within(name, &wrapped, unwraps - 1);
        }
        None
    }

    /// The instantiation a construction of generic type `name` without
    /// type arguments builds, when the handed values bind its parameters
    /// through its body (`Key("a")` → `Key<String>`).
    fn infer_construction(&mut self, name: &str, values: &[TypeExpr]) -> Option<String> {
        let schema = self.type_schemas.get(name)?;
        let params: Vec<String> = schema
            .generic_params
            .iter()
            .map(|g| g.name.name.clone())
            .collect();
        // A value already of this type relabels as itself; otherwise the
        // values fill the body.
        let itself = named(name, params.iter().map(|p| named(p, Vec::new())).collect());
        let mut patterns = vec![itself];
        match &schema.body {
            TypeExpr::Product { fields, .. } => patterns.extend(fields.iter().cloned()),
            body @ (TypeExpr::Named { .. } | TypeExpr::Function { .. }) => {
                patterns.push(body.clone())
            }
            _ => return None,
        }
        let args = self.bind_from(&params, &patterns, values, false)?;
        Some(self.enqueue(name, &args))
    }

    /// The values a call hands over, typed: the receiver, then each
    /// argument (a product argument flattened).
    fn handed_types(&self, receiver: Option<&Expr>, args: &[Expr]) -> Vec<TypeExpr> {
        let flat: Vec<&Expr> = match args {
            [Expr::ProductValue { fields, .. }] => fields.iter().collect(),
            _ => args.iter().collect(),
        };
        receiver
            .into_iter()
            .chain(flat)
            .filter_map(|e| self.half_type(e).or_else(|| self.static_type(e)))
            .collect()
    }

    /// What `None()`, `Ok(x)`, `Err(x)` or `List()` says of its type: what
    /// it does not hold is [`OPEN`], for the value beside it to give.
    fn half_type(&self, e: &Expr) -> Option<TypeExpr> {
        let (name, held) = match e {
            Expr::Constructor { name, args, .. } => (name, args.first()),
            Expr::MethodCall {
                receiver, method, ..
            } => (method, Some(&**receiver)),
            _ => return None,
        };
        let open = || named(OPEN, Vec::new());
        let is_said = held.is_some() || self.call_results.contains_key(&name.span.piece);
        let held = || held.and_then(|h| self.static_type(h)).unwrap_or_else(open);
        match name.name.as_str() {
            "List" if !is_said => Some(named("List", vec![open()])),
            "None" => Some(named("Option", vec![open()])),
            "Ok" => Some(named("Result", vec![held(), open()])),
            "Err" => Some(named("Result", vec![open(), held()])),
            _ => None,
        }
    }

    /// Resolve a call's name. Explicit type arguments are the root
    /// spelling; without them a family member the handed values bind
    /// wins, then the enclosing binding, then a construction the values
    /// bind.
    fn resolve_call(
        &mut self,
        name: &mut String,
        type_args: &mut Vec<TypeExpr>,
        given: Vec<TypeExpr>,
        binding: &HashMap<String, TypeExpr>,
        span: Span,
    ) {
        let handed: Vec<TypeExpr> = given.iter().filter(|h| !is_open(h)).cloned().collect();
        if !type_args.is_empty() {
            let written: Vec<String> = type_args.iter().map(type_expr_canonical).collect();
            let head = name.clone();
            self.apply_expr_type_args(name, type_args, binding);
            if !handed.is_empty() && !binding.contains_key(&head) {
                let mut probe = self.clone_for_probe();
                let inferred = probe
                    .infer_member(&head, &handed)
                    .map(|(n, _)| n)
                    .or_else(|| probe.infer_construction(&head, &handed));
                if inferred.as_deref() == Some(name.as_str()) {
                    self.errors.push(CanonError::CheckError {
                        message: format!(
                            "`{head}<{}>`: the values handed to `{head}` give its type \
                             arguments — write `{head}`",
                            written.join(", ")
                        ),
                        span,
                    });
                }
            }
            return;
        }
        if binding.contains_key(name.as_str()) {
            self.rewrite_expr_name(name, binding, span);
            return;
        }
        if let Some(members) = self.split_members.get(name.as_str()) {
            let handed: Vec<String> = handed
                .iter()
                .map(|h| type_expr_canonical(&self.structured(h)))
                .collect();
            let member = members.iter().find(|(inputs, _)| {
                inputs.len() == handed.len()
                    && inputs
                        .iter()
                        .all(|i| handed.contains(&type_expr_canonical(i)))
            });
            if let Some((_, alias)) = member {
                *name = alias.clone();
                return;
            }
        }
        // Values that are exactly what the enclosing binding constructs
        // (`T -> Required` under `T = Option<Int>`) construct it, whatever
        // family member they would also partly fill.
        if self.type_schemas.contains_key(name.as_str()) && !handed.is_empty() {
            let params = self.decl_params(name).unwrap_or_default();
            if !params.is_empty() && params.iter().all(|p| binding.contains_key(p)) {
                let bound = named(name, params.iter().map(|p| binding[p].clone()).collect());
                if self.holds_exactly(&bound, &handed) {
                    self.rewrite_expr_name(name, binding, span);
                    return;
                }
            }
        }
        // An `Option<Name>` holds what an `Option<String>` does.
        let member = self.infer_member(name, &given).or_else(|| {
            let held: Vec<TypeExpr> = given
                .iter()
                .map(|g| self.contents(g, &mut Vec::new()))
                .collect();
            self.infer_member(name, &held)
        });
        if let Some((resolved, result)) = member {
            *name = resolved;
            self.call_results.insert(span.piece, result);
            return;
        }
        if handed.len() == given.len() && self.clashes(name, &handed) {
            let handed: Vec<String> = handed.iter().map(type_expr_canonical).collect();
            self.errors.push(CanonError::CheckError {
                message: format!(
                    "nothing gives a `{name}` from `{}`: they are of one type",
                    handed.join("` and `")
                ),
                span,
            });
            return;
        }
        // A declaration merged across files keeps one file's parameter
        // names, so the binding covers it only when those names match.
        // It names the construction unless the values handed say
        // otherwise: `Option<Int> -> Actual` under `T = Int` is an
        // `Actual<Option<Int>>`.
        let params = self.decl_params(name).unwrap_or_default();
        if !params.is_empty() && params.iter().all(|p| binding.contains_key(p)) {
            let bound = named(name, params.iter().map(|p| binding[p].clone()).collect());
            if !handed.is_empty() && !self.holds_exactly(&bound, &handed) {
                let mut probe = self.clone_for_probe();
                let inferred = probe
                    .infer_construction(name, &handed)
                    .map(|n| probe.structured(&named(&n, Vec::new())));
                if inferred.is_some_and(|t| probe.holds_exactly(&t, &handed)) {
                    if let Some(resolved) = self.infer_construction(name, &handed) {
                        *name = resolved;
                        return;
                    }
                }
            }
            self.rewrite_expr_name(name, binding, span);
            return;
        }
        if let Some(resolved) = self.infer_construction(name, &handed) {
            *name = resolved;
            return;
        }
        // A bare `List()` says nothing of what the family's member is of.
        if binding.is_empty()
            && self.func_schemas.contains_key(name.as_str())
            && given
                .iter()
                .any(|g| is_open(g) && head_of(g) == Some("List"))
        {
            self.errors.push(CanonError::CheckError {
                message: "what this `List` is of is not said: write it (`List<Int>()`)".into(),
                span,
            });
            return;
        }
        // A family with only generic members is reached by inference
        // alone: left unresolved, its schema would compile with its
        // parameters unbound.
        if binding.is_empty()
            && !crate::ast::is_builtin_pipe_vocabulary(name)
            && !matches!(
                name.as_str(),
                "List" | "Option" | "Result" | "Stream" | "Future"
            )
            && self.func_schemas.contains_key(name.as_str())
            && !self.plain_sigs.contains_key(name.as_str())
            && !self.type_schemas.contains_key(name.as_str())
        {
            self.errors.push(CanonError::CheckError {
                message: format!("nothing gives a `{name}` from these"),
                span,
            });
            return;
        }
        if binding.is_empty() && self.is_generic_decl(name) {
            self.errors.push(CanonError::CheckError {
                message: format!("what this `{name}` is of is not said: write it (`{name}<Int>`)"),
                span,
            });
            return;
        }
        self.rewrite_expr_name(name, binding, span);
    }

    /// A container's type with what it holds spelt without newtypes. A
    /// type that holds itself (`Tree = List<Tree>`) is spelt out once.
    fn contents(&self, ty: &TypeExpr, seen: &mut Vec<String>) -> TypeExpr {
        let mut ty = self.structured(ty);
        if let TypeExpr::Named { generics, .. } = &mut ty {
            for held in generics {
                let outer = seen.len();
                while let Some(base) = self.unalias(&self.structured(held)) {
                    let name = type_expr_canonical(held);
                    if seen.contains(&name) {
                        break;
                    }
                    seen.push(name);
                    *held = base;
                }
                *held = self.contents(held, seen);
                seen.truncate(outer);
            }
        }
        ty
    }

    /// Whether a generic member of `name` takes containers like the ones
    /// handed, and none takes these: an `Option<Int>` beside an
    /// `Option<String>` for the `<T>(Option<T>^2)` of `eq`.
    fn clashes(&self, name: &str, handed: &[TypeExpr]) -> bool {
        // The `List` of a law is of any type.
        let is_any = |ty: &TypeExpr| matches!(ty, TypeExpr::Named { name, generics, .. } if name == "List" && generics.is_empty());
        if handed.len() < 2 || handed.iter().any(is_any) {
            return false;
        }
        let takes = |inputs: &mut dyn Iterator<Item = &TypeExpr>| {
            let inputs: Vec<&TypeExpr> = inputs
                .flat_map(|ty| match ty {
                    TypeExpr::Repeat { ty, count, .. } => vec![&**ty; *count as usize],
                    ty => vec![ty],
                })
                .collect();
            inputs.len() == handed.len()
                && inputs.iter().zip(handed).all(|(input, value)| {
                    let mut value = Some(self.structured(value));
                    std::iter::from_fn(|| {
                        let held = value.take()?;
                        value = self.unalias(&held);
                        Some(held)
                    })
                    .take(20)
                    .any(|held| head_of(input) == head_of(&held))
                })
        };
        let generic = self.func_schemas.get(name).is_some_and(|members| {
            members
                .iter()
                .any(|m| takes(&mut m.params.iter().map(|p| &p.ty)))
        });
        let plain = self
            .plain_sigs
            .get(name)
            .is_some_and(|members| members.iter().any(|(inputs, _)| takes(&mut inputs.iter())));
        generic && !plain
    }

    /// Whether each value handed is, exactly, the type `ty` (an
    /// application) or one of its fields — the construction it would make.
    fn holds_exactly(&self, ty: &TypeExpr, handed: &[TypeExpr]) -> bool {
        let TypeExpr::Named { name, generics, .. } = self.structured(ty) else {
            return false;
        };
        let Some(schema) = self.type_schemas.get(&name) else {
            return false;
        };
        if schema.generic_params.len() != generics.len() {
            return false;
        }
        let binding = make_binding(&schema.generic_params, &generics);
        let mut shapes = vec![named(&name, generics.clone())];
        match substitute(&schema.body, &binding) {
            TypeExpr::Product { fields, .. } => shapes.extend(fields),
            body => shapes.push(body),
        }
        let shapes: HashSet<String> = shapes
            .iter()
            .map(|t| type_expr_canonical(&self.structured(t)))
            .collect();
        // A newtype is what it wraps: a `Pushed<Int>` is an `Int`.
        handed.iter().all(|h| {
            let mut h = self.structured(h);
            for _ in 0..=self.aliases.len() {
                if shapes.contains(&type_expr_canonical(&h)) {
                    return true;
                }
                match self.unalias(&h) {
                    Some(base) => h = self.structured(&base),
                    None => return false,
                }
            }
            false
        })
    }

    /// A generic construction handed to a product takes the type of the
    /// field it fills (`Ok(12) -> Expected` handed to an
    /// `Equation<Result<Int, MalformedInt>>` is an
    /// `Expected<Result<Int, MalformedInt>>`), whatever its own value
    /// left open; errors it raised since `since` are dropped.
    fn type_by_destination(&mut self, product: &str, parts: Vec<&mut Expr>, since: usize) {
        let TypeExpr::Named { name, generics, .. } = self.structured(&named(product, Vec::new()))
        else {
            return;
        };
        let Some(schema) = self.type_schemas.get(&name) else {
            return;
        };
        let TypeExpr::Product { fields, .. } = &schema.body else {
            return;
        };
        if schema.generic_params.len() != generics.len() {
            return;
        }
        let binding = make_binding(&schema.generic_params, &generics);
        let fields: Vec<TypeExpr> = fields.iter().map(|f| substitute(f, &binding)).collect();
        let flat = parts.into_iter().flat_map(|p| match p {
            Expr::ProductValue { fields, .. } => fields.iter_mut().collect(),
            one => vec![one],
        });
        for part in flat {
            let (Expr::Constructor { name: call, .. } | Expr::MethodCall { method: call, .. }) =
                part
            else {
                continue;
            };
            let head = call
                .name
                .split('<')
                .next()
                .unwrap_or(&call.name)
                .to_string();
            if !self.is_generic_decl(&head) {
                continue;
            }
            let Some(field) = fields.iter().find(|f| head_of(f) == Some(head.as_str())) else {
                continue;
            };
            let mut field = field.clone();
            self.rewrite_type(&mut field, &HashMap::new());
            let TypeExpr::Named { name: typed, .. } = field else {
                continue;
            };
            if typed != call.name {
                call.name = typed;
                let span = call.span;
                let mut i = 0;
                self.errors.retain(|e| {
                    i += 1;
                    i <= since || *e.span() != span
                });
            }
        }
    }

    /// A throwaway copy for asking what inference *would* resolve,
    /// without queueing anything.
    fn clone_for_probe(&self) -> Expander {
        Expander {
            constraint_impls: HashSet::new(),
            orders: HashMap::new(),
            type_schemas: self.type_schemas.clone(),
            func_schemas: self.func_schemas.clone(),
            zero_data_variants: self.zero_data_variants.clone(),
            aliases: self.aliases.clone(),
            applications: self.applications.clone(),
            locals: HashMap::new(),
            messages: self.messages.clone(),
            call_results: HashMap::new(),
            plain_sigs: self.plain_sigs.clone(),
            named_values: self.named_values.clone(),
            split_members: self.split_members.clone(),
            done: HashSet::new(),
            queue: VecDeque::new(),
            minted: Vec::new(),
            errors: Vec::new(),
            site: None,
            expanding: false,
            unsatisfied: HashSet::new(),
        }
    }

    /// The variants a dispatch on `ty` tests, instantiated
    /// (`Option<Value<String>>` → `None`, `Some<Value<String>>`).
    fn variants_of(&self, ty: &TypeExpr) -> Vec<TypeExpr> {
        let ty = self.structured(ty);
        if let TypeExpr::Named { name, generics, .. } = &ty {
            match (name.as_str(), generics.as_slice()) {
                ("Option", [t]) => {
                    return vec![named("None", Vec::new()), named("Some", vec![t.clone()])]
                }
                ("Result", [t, e]) => {
                    return vec![named("Err", vec![e.clone()]), named("Ok", vec![t.clone()])]
                }
                _ => {}
            }
        }
        match self.body_of(&ty) {
            Some(TypeExpr::Union { variants, .. }) => {
                variants.iter().map(|v| self.structured(v)).collect()
            }
            _ => Vec::new(),
        }
    }
}

/// Fill the bare generic names of a written arm type from the variant it
/// tests (`Some<Value>` against `Some<Value<String>>`).
fn complete_arm(written: &mut TypeExpr, variant: &TypeExpr, generic: &dyn Fn(&str) -> bool) {
    let (
        TypeExpr::Named {
            name: w_name,
            generics: w_args,
            ..
        },
        TypeExpr::Named {
            name: v_name,
            generics: v_args,
            ..
        },
    ) = (&mut *written, variant)
    else {
        return;
    };
    if w_name != v_name {
        return;
    }
    if w_args.is_empty() && !v_args.is_empty() && generic(w_name) {
        *w_args = v_args.clone();
        return;
    }
    if w_args.len() == v_args.len() {
        for (w, v) in w_args.iter_mut().zip(v_args) {
            complete_arm(w, v, generic);
        }
    }
}

/// The part of a type a value leaves unsaid, as `None()` does of its
/// `Option`. No source can spell it.
const OPEN: &str = "_";

/// Whether a call to `name` is a `List(x)`, which holds its one value and
/// asks nothing.
fn holds_one(name: &str, receiver: Option<&Expr>, args: &[Expr]) -> bool {
    let count = match args {
        [Expr::ProductValue { fields, .. }] => fields.len(),
        _ => args.len(),
    };
    name == "List" && count + usize::from(receiver.is_some()) == 1
}

fn is_open(ty: &TypeExpr) -> bool {
    matches!(ty, TypeExpr::Named { name, generics, .. }
        if name == OPEN || generics.iter().any(is_open))
}

/// Whether two types are one, up to what either leaves open.
fn agrees(a: &TypeExpr, b: &TypeExpr) -> bool {
    match (a, b) {
        (TypeExpr::Named { name, .. }, _) | (_, TypeExpr::Named { name, .. }) if name == OPEN => {
            true
        }
        (
            TypeExpr::Named {
                name: a,
                generics: xs,
                ..
            },
            TypeExpr::Named {
                name: b,
                generics: ys,
                ..
            },
        ) => a == b && xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| agrees(x, y)),
        _ => type_expr_canonical(a) == type_expr_canonical(b),
    }
}

fn head_of(ty: &TypeExpr) -> Option<&str> {
    match ty {
        TypeExpr::Named { name, .. } => Some(name.split('<').next().unwrap_or(name)),
        _ => None,
    }
}

fn substitute(ty: &TypeExpr, binding: &HashMap<String, TypeExpr>) -> TypeExpr {
    match ty {
        TypeExpr::Named { name, generics, .. } => {
            if generics.is_empty() {
                if let Some(t) = binding.get(name) {
                    return t.clone();
                }
            }
            named(
                name,
                generics.iter().map(|g| substitute(g, binding)).collect(),
            )
        }
        TypeExpr::Union { variants, span } => TypeExpr::Union {
            variants: variants.iter().map(|v| substitute(v, binding)).collect(),
            span: *span,
        },
        TypeExpr::Product { fields, span } => TypeExpr::Product {
            fields: fields.iter().map(|f| substitute(f, binding)).collect(),
            span: *span,
        },
        TypeExpr::Repeat { ty, count, span } => TypeExpr::Repeat {
            ty: Box::new(substitute(ty, binding)),
            count: *count,
            span: *span,
        },
        TypeExpr::Function {
            generic_params,
            params,
            return_ty,
            span,
        } => TypeExpr::Function {
            generic_params: generic_params.clone(),
            params: params.iter().map(|p| substitute(p, binding)).collect(),
            return_ty: Box::new(substitute(return_ty, binding)),
            span: *span,
        },
    }
}

fn sort_canonical(ty: &mut TypeExpr) {
    // A qualified name sorts as its plain name would.
    let key = |t: &TypeExpr| crate::ast::plain_name(&type_expr_canonical(t)).to_string();
    match ty {
        TypeExpr::Union { variants, .. } => variants.sort_by_cached_key(key),
        TypeExpr::Product { fields, .. } => fields.sort_by_cached_key(key),
        _ => {}
    }
}

fn make_binding(
    params: &[crate::ast::GenericParam],
    args: &[TypeExpr],
) -> HashMap<String, TypeExpr> {
    params
        .iter()
        .zip(args.iter())
        .map(|(p, a)| (p.name.name.clone(), a.clone()))
        .collect()
}

/// Rename the type an arrow constructs, containers kept
/// (`Result<Eq, E>` → `Result<Eq<Option<Int>>, E>`).
fn rename_constructed(ty: &mut TypeExpr, from: &str, to: &str) {
    if let TypeExpr::Named { name, generics, .. } = ty {
        if name == from {
            *name = to.to_string();
        } else if matches!(name.as_str(), "Result" | "Option" | "Future") {
            if let Some(first) = generics.first_mut() {
                rename_constructed(first, from, to);
            }
        }
    }
}

/// A family's members that take containers with the same heads
/// (`(List<Int>) => Same`, `(List<String>) => Same`) are told apart by
/// what the containers hold, which nothing after this pass sees: each
/// constructs a newtype of its own (`Same<List<Int>>`), returned with
/// the members' inputs for call sites to choose by.
fn split_by_contents(items: &mut [Item]) -> (SplitMembers, Vec<Item>) {
    let flat = |f: &FunctionDef| -> Vec<TypeExpr> {
        f.params
            .iter()
            .flat_map(|p| match &p.ty {
                TypeExpr::Product { fields, .. } => fields.clone(),
                TypeExpr::Repeat { ty, count, .. } => vec![(**ty).clone(); *count as usize],
                ty => vec![ty.clone()],
            })
            .collect()
    };
    let holds_container = |ty: &TypeExpr| {
        matches!(ty, TypeExpr::Named { name, generics, .. }
            if !generics.is_empty()
                && matches!(name.as_str(), "Future" | "List" | "Option" | "Result" | "Stream"))
    };
    let mut groups: HashMap<(String, Vec<String>), Vec<usize>> = HashMap::new();
    for (i, item) in items.iter().enumerate() {
        let Item::Function(f) = item else { continue };
        if !f.generic_params.is_empty()
            || f.extern_wasm.is_some()
            || f.name.name != "Self"
            || message_of(item).is_some()
        {
            continue;
        }
        let Some(TypeExpr::Named { generics, .. }) = constructed(&f.return_ty) else {
            continue;
        };
        let inputs = flat(f);
        if !generics.is_empty() || !inputs.iter().any(holds_container) {
            continue;
        }
        let heads = inputs
            .iter()
            .map(|t| head_of(t).unwrap_or_default().to_string())
            .collect();
        groups
            .entry((crate::checker::decl_key(f), heads))
            .or_default()
            .push(i);
    }
    let mut split = SplitMembers::new();
    let mut minted = Vec::new();
    for ((built, _), members) in groups {
        if members.len() < 2 {
            continue;
        }
        for i in members {
            let Item::Function(f) = &mut items[i] else {
                continue;
            };
            let inputs = flat(f);
            let alias = mangle(&built, &inputs);
            rename_constructed(&mut f.return_ty, &built, &alias);
            if let Some(r) = f.receiver.as_mut().filter(|r| r.name == built) {
                r.name = alias.clone();
            }
            minted.push(Item::TypeDef(TypeDef {
                name: Ident {
                    name: alias.clone(),
                    span: f.name.span,
                },
                generic_params: Vec::new(),
                body: named(&built, Vec::new()),
                function: false,
                span: f.span,
            }));
            split
                .entry(built.clone())
                .or_default()
                .push((inputs, alias));
        }
    }
    (split, minted)
}
