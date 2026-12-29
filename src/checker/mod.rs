use crate::ast::*;
use crate::error::{CanonError, Span};
use crate::written::format_error;
use std::collections::{BTreeSet, HashMap, HashSet};

pub(crate) mod ruled;
pub mod told;

pub(crate) const BUILTIN_TYPES: &[&str] = &[
    "Bool", "False", "Float",
    // Opaque, non-copyable, non-printable primitive that backs every WIT
    // `resource` type. Generated `canon/wasi/...` bindings declare each
    // resource as `Foo = Handle`. Users never write `Handle` directly —
    // they receive `Foo` values from binding constructors and thread them
    // through binding methods. The own/borrow distinction WIT exposes is
    // intentionally invisible at the source level (see the language spec §Resources):
    // the canonical-ABI lowering reads it from the WIT signature, the
    // source-level type is just `Foo`.
    "Handle", "Int", "Never", "String", "True", "Unit",
];

// `Map` and `Set` are NOT built in — they are ordinary pure-Canon stdlib
// types (`canon/Map`, `canon/Set`), so their names arrive through
// the imported typedefs like any other user type. Each entry carries its
// type-argument count.
const BUILTIN_GENERIC_TYPES: &[(&str, usize)] = &[
    ("Future", 1),
    ("List", 1),
    ("Option", 1),
    ("Result", 2),
    ("Stream", 1),
];

pub(crate) struct SymbolTable {
    pub types: HashSet<String>,
    /// Generic type names → declared parameter names (`Map<K, V>` →
    /// `["K", "V"]`; arity is the length). Builtins are pre-seeded with
    /// placeholder names; user entries come from parameterized
    /// `TypeDef`s.
    pub generic_types: HashMap<String, Vec<String>>,
    /// A variant's first union — the one a bare `Variant(x)` builds.
    pub variant_of: HashMap<String, String>,
    /// Each union's variants. A type may be a variant of several unions
    /// (`Missing` in `Report` and `Shape`); membership asks this.
    pub union_members: HashMap<String, Vec<String>>,
    pub methods: HashMap<(String, String), MethodSig>,
    /// Every arity a member of `(input, name)` takes, where `methods`
    /// keeps one member per key.
    pub member_arities: HashMap<(String, String), HashSet<usize>>,
    /// For each product TypeDef `T = A * B * ...`, the names of its
    /// component types (in declaration order). Used to validate
    /// `value.Field` access.
    pub product_fields: HashMap<String, Vec<String>>,
    /// Type names that have an explicit `TypeDef` in this module.
    /// Used to distinguish user-defined types (which resolve to themselves
    /// in method lookup) from bare variant tags (which widen to the parent).
    pub standalone_types: HashSet<String>,
    /// Free functions — functions declared *without* a receiver, like
    /// `Now = () -> Now` or `randomInt = () -> Int`. The user invokes them
    /// with constructor syntax (`Now()`, `randomInt()`), which the parser
    /// uniformly produces as `Expr::Constructor`. The checker consults this
    /// map to accept those calls even when the name isn't a type.
    pub free_funcs: HashMap<String, MethodSig>,
    /// One-level type aliases: each entry `A -> B` records that the user
    /// wrote `A = B`. The checker walks this chain (via `resolve_alias`)
    /// when looking up methods on a value so that methods declared on the
    /// underlying type are accessible on the alias — e.g. `"hello".print`
    /// on `Path` (which is `Path = String`) resolves through to `String`'s
    /// `print` method without anyone having to redeclare it for `Path`.
    pub aliases: HashMap<String, String>,
    /// `Todos = List<Todo>` records `Todos -> Todo`: the element type a
    /// named list carries, so the list builtins can check what they are
    /// handed against it.
    pub elem_of: HashMap<String, String>,
    /// `MaybeValue = Option<Int>` records `MaybeValue -> Int`, and
    /// `Parsed = Result<Node, Fail>` records `Parsed -> Node`: the
    /// payload `?` extracts from a value of the named type.
    pub payload_of: HashMap<String, String>,
    /// `Rgb = Channel^3` records `Rgb -> (Channel, 3)`: a fixed-size
    /// positional product, built from N values and read as `.1` … `.N`.
    pub repetitions: HashMap<String, (String, u64)>,
    /// Commands, keyed `(receiver, message)`: `Map * Insert => Map`
    /// registers `("Map", "Insert")`. A value pipes into its message
    /// (`map -> Insert(…)`) to apply it.
    pub messages: HashMap<(String, String), MethodSig>,
    /// Function types, `Each<T, U> = (T) => U` (monomorphized), by name:
    /// their only values are lambdas, and a value piped into one
    /// (`T -> Each`) applies it, typed as the function's return.
    pub functions: HashMap<String, MethodSig>,
}

pub(crate) struct MethodSig {
    pub arity: usize,
    pub return_ty: String,
    /// When the method's return type is `Result<X, Y>` (or `Option<X>`),
    /// the type name `X`. Used by `?` to compute the type of the extracted
    /// payload — e.g. `path.File()?` is typed as `File` rather than
    /// `<unknown>` so subsequent method dispatch on the payload works.
    pub result_ok_ty: Option<String>,
    /// The declared return type in full, one `Future<…>` peeled — what
    /// `told` reads a `?`'s union (and its payloads) from.
    pub returns: TypeExpr,
}

impl SymbolTable {
    /// `name` and every type on its newtype chain, nearest first.
    pub fn alias_chain(&self, name: &str) -> Vec<String> {
        let mut out = vec![name.to_string()];
        let mut current = name;
        for _ in 0..20 {
            match self.aliases.get(current) {
                Some(next) => {
                    current = next;
                    out.push(next.clone());
                }
                None => break,
            }
        }
        out
    }

    /// The command `message` applies to a value of type `receiver`, found
    /// on the receiver itself or along its alias chain.
    pub fn message_sig(&self, receiver: &str, message: &str) -> Option<&MethodSig> {
        self.alias_chain(receiver)
            .into_iter()
            .find_map(|t| self.messages.get(&(t, message.to_string())))
    }

    /// The union a case built by `name` is a value of, unless it is a union
    /// itself: that one is what is built.
    fn widens_into(&self, name: &str) -> Option<&String> {
        let is_union = self.union_members.contains_key(self.resolve_alias(name));
        self.variant_of.get(name).filter(|_| !is_union)
    }

    /// Walks the alias chain starting at `name` and returns the underlying
    /// type name. Falls back to `name` itself when there's no alias entry,
    /// and is bounded against cycles by a depth cap.
    pub fn resolve_alias<'a>(&'a self, name: &'a str) -> &'a str {
        let mut current = name;
        let mut depth = 0;
        while depth < 20 {
            match self.aliases.get(current) {
                Some(next) => {
                    current = next.as_str();
                    depth += 1;
                }
                None => break,
            }
        }
        current
    }

    pub fn knows_type(&self, name: &str) -> bool {
        self.types.contains(name) || self.generic_types.contains_key(name)
    }
}

/// The compiler's front-door check: the format phase fused with the
/// semantic checker, over a loaded target. Formatting is part of the
/// language, so each user-authored source that has drifted from
/// canonical form contributes a `FormatError` (spanning its first
/// divergence) to the same error list as type errors: one run reports
/// both. `check` stays the AST-only layer for callers without
/// source text (synthetic-module tests).
pub fn check_loaded(loaded: &crate::loader::LoadResult) -> Vec<CanonError> {
    let own = loaded.own_sources();
    let sources: Vec<_> = { own.iter() }
        .map(|src| (&src.shorter[..], &src.imports[..]))
        .collect();
    let laid = crate::written::laid(&sources);
    let mut errors: Vec<CanonError> = { own.iter().zip(laid) }
        .filter_map(|(src, laid)| {
            let file = crate::loader::file_id_of(&src.path);
            import_error(src, file).or_else(|| format_error(&src.source, &laid.ok()?, file))
        })
        .collect();
    errors.extend(check_semantics(loaded));
    errors
}

/// What a loaded program's meaning gets wrong: the generic-instantiation
/// errors, then the checker's.
pub fn check_semantics(loaded: &crate::loader::LoadResult) -> Vec<CanonError> {
    let mut errors = loaded.expand_errors.clone();
    let mut stated = std::borrow::Cow::Borrowed(&loaded.module);
    if !loaded.laws.is_empty() {
        let laws = loaded.laws.iter().cloned().map(Item::Function);
        stated.to_mut().items.extend(laws);
    }
    let entry = ruled::ruled(&stated, loaded.entry_items_start, loaded.library);
    // A type argument failing a bound (`Sort` of a `Person` without
    // `Ord`) is reported at the program's call; what it then breaks
    // inside the bundled schemas says nothing more.
    let unsatisfied = loaded
        .expand_errors
        .iter()
        .any(|e| e.message().contains(crate::stamped::UNSATISFIED));
    let local: HashSet<u32> = loaded
        .local_sources
        .iter()
        .map(|src| crate::loader::file_id_of(&src.path))
        .collect();
    errors.extend(
        entry
            .into_iter()
            .filter(|e| !unsatisfied || local.contains(&e.span().file)),
    );
    errors.extend(streams_read_twice(&stated, &local));
    let laws: HashSet<u32> = (loaded.laws.iter())
        .flat_map(|law| crate::spans::pieces(Item::Function(law.clone())))
        .collect();
    let (of_laws, mut errors): (Vec<_>, Vec<_>) =
        { errors.into_iter() }.partition(|e| laws.contains(&e.span().piece));
    // What a law gets wrong, the body found from it does too.
    errors.retain(|e| !of_laws.iter().any(|law| law.message() == e.message()));
    errors.splice(0..0, of_laws);
    if let Some(refusal) = &loaded.refusal {
        errors.retain(|e| {
            laws.contains(&e.span().piece) && !e.message().contains(crate::stamped::UNSATISFIED)
        });
        if errors.is_empty() {
            errors.push(refusal.clone());
        }
    }
    // What is said second of one place follows from the first.
    let mut errors: Vec<_> = errors.into_iter().map(crate::loader::placed).collect();
    errors.sort_by_key(|e| (e.span().file, e.span().start));
    errors.dedup_by_key(|e| (e.span().file, e.span().start));
    errors
}

/// A stream gives its pieces once: a second read of the same `Read` finds
/// nothing left, so a program that reads one twice, or once for each item
/// of a list, is refused rather than handed an empty text.
fn streams_read_twice(module: &Module, local: &HashSet<u32>) -> Vec<CanonError> {
    let aliases: HashMap<&str, &TypeExpr> = { module.items.iter() }
        .filter_map(|item| match item {
            Item::TypeDef(t) => Some((&t.name.name[..], &t.body)),
            _ => None,
        })
        .collect();
    let is_stream = |name: &str| {
        let mut name = name;
        for _ in 0..20 {
            match aliases.get(name) {
                Some(TypeExpr::Named { name: next, .. }) if next == "Stream" => return true,
                Some(TypeExpr::Named { name: next, .. }) => name = next,
                _ => return false,
            }
        }
        false
    };
    /// The reads of `name` one run of `e` makes, with whether each runs
    /// more than once (inside a passage handed to a list). Of the cases of
    /// a dispatch only one runs: the one that reads most stands for them.
    fn reads(e: &Expr, name: &str, many: bool, out: &mut Vec<(Span, bool)>) {
        match e {
            Expr::Ident(id) if id.name == name => out.push((id.span, many)),
            Expr::Lambda { body, .. } => body.exprs.iter().for_each(|e| reads(e, name, true, out)),
            Expr::Match {
                scrutinee, arms, ..
            } => {
                reads(scrutinee, name, many, out);
                let cases = arms
                    .iter()
                    .filter(|arm| bound(arm) != Some(name))
                    .map(|arm| {
                        let mut case = Vec::new();
                        arm.body
                            .exprs
                            .iter()
                            .for_each(|e| reads(e, name, many, &mut case));
                        case
                    });
                out.extend(cases.max_by_key(Vec::len).unwrap_or_default());
            }
            e => within(&mut e.clone())
                .into_iter()
                .for_each(|e| reads(e, name, many, out)),
        }
    }
    fn bound(arm: &MatchArm) -> Option<&str> {
        match &arm.param_ty {
            TypeExpr::Named { generics, .. } if generics.len() == 1 => generics[0].simple_name(),
            TypeExpr::Named { name, .. } => Some(name),
            _ => None,
        }
    }
    fn arms<'e>(e: &'e Expr, out: &mut Vec<&'e MatchArm>) {
        if let Expr::Match { arms: all, .. } = e {
            out.extend(all.iter());
        }
        let children: Vec<&Expr> = match e {
            Expr::Match {
                scrutinee, arms, ..
            } => std::iter::once(&**scrutinee)
                .chain(arms.iter().flat_map(|arm| &arm.body.exprs))
                .collect(),
            Expr::Lambda { body, .. } => body.exprs.iter().collect(),
            Expr::Constructor { args, .. } | Expr::ProductValue { fields: args, .. } => {
                args.iter().collect()
            }
            Expr::MethodCall { receiver, args, .. } => {
                std::iter::once(&**receiver).chain(args).collect()
            }
            Expr::Try { inner, .. }
            | Expr::FieldAccess {
                receiver: inner, ..
            } => vec![inner],
            Expr::JsonLit { parts, .. }
            | Expr::HtmlLit { parts, .. }
            | Expr::FormatLit { parts, .. } => parts
                .iter()
                .filter_map(|part| match part {
                    LitPart::Interp(e) => Some(&**e),
                    LitPart::Static(_) => None,
                })
                .collect(),
            _ => vec![],
        };
        children.into_iter().for_each(|e| arms(e, out));
    }
    let mut errors = Vec::new();
    for item in &module.items {
        let Item::Function(f) = item else { continue };
        if !local.contains(&f.span.file) {
            continue;
        }
        let mut scopes: Vec<(String, Vec<&Expr>)> = { f.params.iter() }
            .filter_map(|p| p.ty.simple_name())
            .map(|name| (name.to_string(), f.body.exprs.iter().collect()))
            .collect();
        let mut all = Vec::new();
        f.body.exprs.iter().for_each(|e| arms(e, &mut all));
        for arm in all {
            if let Some(name) = bound(arm) {
                scopes.push((name.to_string(), arm.body.exprs.iter().collect()));
            }
        }
        for (name, body) in scopes {
            if !is_stream(&name) {
                continue;
            }
            let mut out = Vec::new();
            body.iter().for_each(|e| reads(e, &name, false, &mut out));
            let again = match &out[..] {
                [(_, true), ..] => out.first(),
                [_, second, ..] => Some(second),
                _ => None,
            };
            if let Some((span, _)) = again {
                errors.push(CanonError::CheckError {
                    message: format!(
                        "`{name}` is a stream: it is read once, and what reads it again finds \
                         nothing left: read it once, as `String({name})`, and use that"
                    ),
                    span: *span,
                });
            }
        }
    }
    errors
}

/// A file whose import lines differ from the ones it needs: one per
/// name it takes from outside its own folder and the prelude.
fn import_error(src: &crate::loader::LoadedSource, file: u32) -> Option<CanonError> {
    let written: BTreeSet<&String> = src.written_imports.iter().collect();
    let needed: BTreeSet<&String> = src.imports.iter().collect();
    if written == needed {
        return None;
    }
    let mut fixes: Vec<String> = needed
        .difference(&written)
        .map(|line| format!("add `{line}`"))
        .collect();
    fixes.extend(
        written
            .difference(&needed)
            .map(|line| format!("remove `{line}`")),
    );
    Some(CanonError::FormatError {
        message: format!(
            "imports: {} — a file imports each name it takes from outside its folder and the \
             prelude, or that both declare, and nothing else; run `canon check --fix`",
            fixes.join(", ")
        ),
        span: Span {
            line: 1,
            column: 1,
            file,
            ..Span::default()
        },
    })
}

/// What the checker says of a program whose own items start at
/// `entry_items_start`, after those it imports.
pub fn check(module: &Module, entry_items_start: usize) -> Vec<CanonError> {
    ruled::ruled(module, entry_items_start, false)
}

/// The WIT a module's bindings resolve against: its project's, else the
/// vendored WASI.
pub(crate) fn wit(module: &Module) -> &wit_parser::Resolve {
    module
        .wit
        .as_deref()
        .unwrap_or_else(|| crate::codegen::vendored_resolve())
}

fn collect_type_names(ty: &TypeExpr, out: &mut HashSet<String>) {
    match ty {
        TypeExpr::Named { name, generics, .. } => {
            out.insert(name.clone());
            for g in generics {
                collect_type_names(g, out);
            }
        }
        TypeExpr::Union { variants, .. } => {
            for v in variants {
                collect_type_names(v, out);
            }
        }
        TypeExpr::Product { fields, .. } => {
            for f in fields {
                collect_type_names(f, out);
            }
        }
        TypeExpr::Repeat { ty, .. } => collect_type_names(ty, out),
        TypeExpr::Function {
            params, return_ty, ..
        } => {
            for p in params {
                collect_type_names(p, out);
            }
            collect_type_names(return_ty, out);
        }
    }
}

fn collect_expr_names(expr: &Expr, out: &mut HashSet<String>) {
    match expr {
        Expr::Ident(id) => {
            out.insert(id.name.clone());
        }
        Expr::Constructor { name, args, .. } => {
            out.insert(name.name.clone());
            for a in args {
                collect_expr_names(a, out);
            }
        }
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } => {
            out.insert(method.name.clone());
            // `Print` and `Eprint` render their receiver through the
            // `String` family (`emit_render_to_str`) without naming it.
            if matches!(
                method.name.as_str(),
                "Print" | "print" | "Eprint" | "eprint"
            ) {
                out.insert("String".to_string());
            }
            collect_expr_names(receiver, out);
            for a in args {
                collect_expr_names(a, out);
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            collect_expr_names(scrutinee, out);
            for arm in arms {
                collect_type_names(&arm.param_ty, out);
                collect_type_names(&arm.return_ty, out);
                for e in &arm.body.exprs {
                    collect_expr_names(e, out);
                }
            }
        }
        Expr::Try { inner, .. } => collect_expr_names(inner, out),
        Expr::Lambda {
            params,
            return_ty,
            body,
            ..
        } => {
            for p in params {
                collect_type_names(&p.ty, out);
            }
            collect_type_names(return_ty, out);
            for e in &body.exprs {
                collect_expr_names(e, out);
            }
        }
        Expr::ProductValue { fields, .. } => {
            for f in fields {
                collect_expr_names(f, out);
            }
        }
        Expr::FieldAccess {
            receiver, field, ..
        } => {
            collect_expr_names(receiver, out);
            out.insert(field.name.clone());
        }
        Expr::JsonLit { parts, .. } => {
            for p in parts {
                if let LitPart::Interp(e) = p {
                    // The hole lowers to `-> Encoded`; nothing in the
                    // source names that family, so record it here or
                    // reachability loses the JSON encoders.
                    out.insert("Encoded".to_string());
                    collect_expr_names(e, out);
                }
            }
        }
        Expr::HtmlLit { parts, .. } => {
            for p in parts {
                if let LitPart::Interp(e) = p {
                    out.insert("Escaped".to_string());
                    collect_expr_names(e, out);
                }
            }
        }
        Expr::FormatLit { parts, .. } => {
            for p in parts {
                if let LitPart::Interp(e) = p {
                    out.insert("String".to_string());
                    collect_expr_names(e, out);
                }
            }
        }
        Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {}
    }
}

/// The name a function declaration is reached *by*: its own name, except a
/// self-constructor (rewritten to `Self`) is reached through its receiver
/// type name.
pub(crate) fn decl_key(func: &FunctionDef) -> String {
    if func.name.name == "Self" {
        func.receiver
            .as_ref()
            .map(|r| r.name.clone())
            .unwrap_or_else(|| func.name.name.clone())
    } else {
        func.name.name.clone()
    }
}

/// The referenced-name closure over the *whole* module (imports included),
/// seeded from the entry file. Every entry-file declaration is reachable
/// (unreachable ones are a dead-code error, so a clean program has none);
/// walking their references descends into exactly the imported bindings the
/// program actually uses.
fn reachable_decl_names(module: &Module, entry_items_start: usize) -> HashSet<String> {
    let mut queue: Vec<String> = Vec::new();
    for item in &module.items[entry_items_start..] {
        let (name, out) = item_refs(item);
        queue.push(name);
        queue.extend(out);
    }
    reached(module, queue)
}

/// Every name `item` reaches, through the whole module's references.
pub(crate) fn reached_from(module: &Module, item: &Item) -> HashSet<String> {
    let (name, out) = item_refs(item);
    reached(module, std::iter::once(name).chain(out).collect())
}

fn reached(module: &Module, mut queue: Vec<String>) -> HashSet<String> {
    let mut refs: HashMap<String, HashSet<String>> = HashMap::new();
    for item in &module.items {
        let (name, out) = item_refs(item);
        refs.entry(name).or_default().extend(out);
        // A union is alive through its variants: record the reverse edge
        // variant → union so dispatching on `Dark()` keeps `Mode` and its
        // siblings reachable (mirrors `lint_dead_code`).
        if let Item::TypeDef(td) = item {
            if let TypeExpr::Union { variants, .. } = &td.body {
                for v in variants {
                    if let TypeExpr::Named { name: vname, .. } = v {
                        refs.entry(vname.clone())
                            .or_default()
                            .insert(td.name.name.clone());
                    }
                }
            }
        }
    }

    let mut reached: HashSet<String> = HashSet::new();
    while let Some(n) = queue.pop() {
        if !reached.insert(n.clone()) {
            continue;
        }
        if let Some(out) = refs.get(&n) {
            for o in out {
                if !reached.contains(o) {
                    queue.push(o.clone());
                }
            }
        }
    }
    reached
}

/// The module reduced to what the entry file can actually reach.
///
/// The loader is file-granular: referencing one declaration pulls in its
/// whole file, and a binding file's siblings come along with it. Codegen
/// links *every* `extern Wasm` it is handed, so an unreached sibling
/// binding would put a host import in the component that no call site can
/// reach. Pruning here is what makes a program's import block its actual
/// dependencies.
///
/// Entry-file items are kept unconditionally: they are reachable by
/// definition, and `lint_dead_code` has already rejected any that aren't.
fn prune_to_reachable(module: &Module, entry_items_start: usize) -> Module {
    let reachable = reachable_decl_names(module, entry_items_start);
    let items = module
        .items
        .iter()
        .enumerate()
        .filter(|(i, item)| *i >= entry_items_start || reachable.contains(&item_refs(item).0))
        .map(|(_, item)| item.clone())
        .collect();
    Module {
        imports: Vec::new(),
        items,
        span: module.span,
        wit: module.wit.clone(),
    }
}

/// What `canonc` compiles for a loaded program: every declaration the
/// entry reaches, in load order, each copy of a generic one by its own name.
pub fn reachable(loaded: &crate::loader::LoadResult) -> Module {
    // A prelude declaration taking a function type (`Filter`, `List`
    // over a lambda) is one `canonc` lowers itself, as a loop; the
    // program's own it specializes per lambda.
    let local: HashSet<u32> = loaded
        .local_sources
        .iter()
        .map(|s| crate::loader::file_id_of(&s.path))
        .collect();
    let functions: HashSet<&str> = loaded
        .module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::TypeDef(t)
                if matches!(t.body, TypeExpr::Function { .. }) && !local.contains(&t.span.file) =>
            {
                Some(t.name.name.as_str())
            }
            _ => None,
        })
        .collect();
    let mut module = loaded.module.clone();
    let mut start = loaded.entry_items_start;
    let mut index = 0;
    module.items.retain(|item| {
        let keep = match item {
            Item::TypeDef(t) => !functions.contains(t.name.name.as_str()),
            Item::Function(f) => !f.params.iter().any(|p| {
                matches!(&p.ty, TypeExpr::Named { name, .. } if functions.contains(name.as_str()))
            }) && !f.receiver.as_ref().is_some_and(|r| functions.contains(r.name.as_str())),
        };
        if !keep && index < loaded.entry_items_start {
            start -= 1;
        }
        index += 1;
        keep
    });
    let pruned = prune_to_reachable(&module, start);
    let mut items = Vec::new();
    let is_schema = crate::stamped::is_schema;
    for item in pruned.items.into_iter().filter(|item| !is_schema(item)) {
        match item {
            Item::Function(f) if f.sides().is_some() => items.extend(called(f)),
            Item::Function(f) if f.extern_wasm.is_some() => items.push(bound(f)),
            Item::Function(mut f) => {
                ruled::unified(&mut f);
                items.push(Item::Function(ruled::written(f)));
            }
            item => items.push(item),
        }
    }
    for item in &mut items {
        crate::ast::each_name(item, &mut |name, _| {
            *name = name.replace(crate::ast::EQUATION, "Equation");
            if functions.contains(name.as_str()) {
                name.truncate(name.find('<').unwrap_or(name.len()));
            }
            if name.contains('.') {
                *name = respelled(name);
            }
        });
    }
    Module {
        imports: Vec::new(),
        items,
        span: module.span,
        wit: None,
    }
}

/// The binding `f`: what it holds is the name of what it binds. What HTTP asks
/// of its own resources is known by its name alone.
fn bound(mut f: FunctionDef) -> Item {
    let name = match &f.receiver {
        Some(made) if f.name.name == "Self" => made.clone(),
        _ => f.name.clone(),
    };
    ruled::unified(&mut f);
    let path = f.extern_wasm.as_ref().map_or("", |external| &external.path);
    if path.starts_with("wasi:http/types@") && crate::loader::is_library(f.span.file) {
        return Item::TypeDef(TypeDef {
            name,
            generic_params: Vec::new(),
            body: TypeExpr::Function {
                generic_params: Vec::new(),
                params: f.params.iter().map(|p| p.ty.clone()).collect(),
                return_ty: Box::new(f.return_ty.clone()),
                span: f.span,
            },
            function: false,
            span: f.span,
        });
    }
    f.body.exprs = vec![Expr::StringLit {
        value: path.rsplit('#').next().unwrap_or(path).to_string(),
        span: f.span,
    }];
    Item::Function(ruled::written(f))
}

/// The example `example`, numbered `=7`, as the passage `Nothing ->
/// Equation7` that the harness calls.
fn called(mut example: FunctionDef) -> [Item; 2] {
    let name = example.name.name.replace(crate::ast::EQUATION, "Equation");
    let bool = std::mem::replace(
        &mut example.return_ty,
        TypeExpr::Named {
            name: name.clone(),
            generics: Vec::new(),
            span: example.span,
        },
    );
    example.name.name = name;
    example.anonymous = true;
    let is = TypeDef {
        name: example.name.clone(),
        generic_params: Vec::new(),
        body: bool,
        function: false,
        span: example.span,
    };
    [Item::TypeDef(is), Item::Function(example)]
}

/// `name` with each name in it that has a module (`Box<acme.billing.Id>`)
/// written as one of its own.
fn respelled(name: &str) -> String {
    let mut out = String::new();
    for word in name.split_inclusive(['<', ',', '>', ' ']) {
        let end = word.trim_end_matches(['<', ',', '>', ' ']).len();
        let mut own = crate::ast::capitalised(&word[..end]);
        respell(&mut own);
        out += &own;
        out += &word[end..];
    }
    out
}

/// Writes `name`, when two modules declare it, as one type name of its
/// own: `acme.billing.Id` becomes `AcmeBilling.Id`.
fn respell(name: &mut String) {
    let Some((home, own)) = name.rsplit_once('.') else {
        return;
    };
    let home: String = home
        .split(['.', '-', '@', '/', ':'])
        .map(crate::ast::capitalised)
        .collect();
    let word = format!("{home}.{own}");
    *name = match name.starts_with(char::is_lowercase) {
        true => crate::ast::lowercased(&word),
        false => word,
    };
}

/// The reachability key of an item and the set of names it references.
/// Shared shape with `lint_dead_code`'s inline collection.
fn item_refs(item: &Item) -> (String, HashSet<String>) {
    match item {
        Item::Function(func) => {
            let mut out = HashSet::new();
            if let Some(r) = &func.receiver {
                out.insert(r.name.clone());
            }
            for p in &func.params {
                collect_type_names(&p.ty, &mut out);
            }
            collect_type_names(&func.return_ty, &mut out);
            for e in &func.body.exprs {
                collect_expr_names(e, &mut out);
            }
            (decl_key(func), out)
        }
        Item::TypeDef(td) => {
            let mut out = HashSet::new();
            collect_type_names(&td.body, &mut out);
            (td.name.name.clone(), out)
        }
    }
}

/// What a module declares, by name.
pub(crate) fn symbol_table(module: &Module) -> SymbolTable {
    let mut types: HashSet<String> = BUILTIN_TYPES.iter().map(|s| s.to_string()).collect();
    let mut generic_types: HashMap<String, Vec<String>> = BUILTIN_GENERIC_TYPES
        .iter()
        .map(|(s, arity)| {
            let params = (0..*arity).map(|i| format!("${}", i + 1)).collect();
            (s.to_string(), params)
        })
        .collect();
    let mut variant_of: HashMap<String, String> = HashMap::new();

    variant_of.insert("None".to_string(), "Option".to_string());
    variant_of.insert("Some".to_string(), "Option".to_string());
    variant_of.insert("Ok".to_string(), "Result".to_string());
    variant_of.insert("Err".to_string(), "Result".to_string());
    types.insert("None".to_string());
    types.insert("Some".to_string());
    types.insert("Ok".to_string());
    types.insert("Err".to_string());
    variant_of.insert("False".to_string(), "Bool".to_string());
    variant_of.insert("True".to_string(), "Bool".to_string());
    let mut union_members: HashMap<String, Vec<String>> = [
        ("Bool", ["False", "True"]),
        ("Option", ["None", "Some"]),
        ("Result", ["Err", "Ok"]),
    ]
    .into_iter()
    .map(|(u, vs)| (u.to_string(), vs.map(String::from).to_vec()))
    .collect();

    for item in &module.items {
        if let Item::TypeDef(td) = item {
            let name = &td.name.name;
            if types.contains(name) || generic_types.contains_key(name) {
                continue;
            }
            if td.generic_params.is_empty() {
                types.insert(name.clone());
            } else {
                let params = td.generic_params.iter().map(|g| g.name.name.clone());
                generic_types.insert(name.clone(), params.collect());
            }
        }
    }

    for item in &module.items {
        if let Item::TypeDef(td) = item {
            if let TypeExpr::Union { variants, .. } = &td.body {
                for variant in variants {
                    if let TypeExpr::Named { name, generics, .. } = variant {
                        let name_s = name.clone();
                        // A variant may also have its own TypeDef (carrying a
                        // payload). Register `types` only if it isn't already
                        // there, but always record the variant → union link
                        // so dispatch patterns and constructor-type lookups
                        // resolve correctly. A generic-applied variant
                        // (`Node<K, V>` inside `Map<K, V> = Empty + Node<K, V>`)
                        // records the link under its head name; its own
                        // parameterized TypeDef supplies the type entry.
                        if generics.is_empty()
                            && !types.contains(&name_s)
                            && !generic_types.contains_key(&name_s)
                        {
                            types.insert(name_s.clone());
                        }
                        let members = union_members.entry(td.name.name.clone()).or_default();
                        if !members.contains(&name_s) {
                            members.push(name_s.clone());
                        }
                        // `Tried = Int | Text`: an `Int` stays an `Int`
                        // until it is asked to be a `Tried`.
                        if !is_primitive_type_name(&name_s) {
                            variant_of
                                .entry(name_s)
                                .or_insert_with(|| td.name.name.clone());
                        }
                    }
                }
            }
        }
    }

    // Field access table. Two shapes of typedef contribute:
    //
    //   * `T = A * B * ...`  — a real product; each named component is a
    //     field on `T`.
    //   * `T = U`           — a newtype alias; `T` has a single field
    //     named after the underlying type `U` (see the language spec § "Newtypes
    //     Are 1-Component Products"). This makes `value.U` a valid
    //     unwrap expression: `Greeting("hi").String` yields the inner
    //     `String`. Method lookup still walks the alias chain (so
    //     `Greeting("hi").print()` works without an explicit unwrap),
    //     but the unwrap form exists for cases where the explicit step
    //     reads more clearly.
    let mut product_fields: HashMap<String, Vec<String>> = HashMap::new();
    let mut repetitions: HashMap<String, (String, u64)> = HashMap::new();
    for item in &module.items {
        if let Item::TypeDef(td) = item {
            // A parameterized typedef's fields only mean something per
            // instantiation (its component spellings mention the type
            // parameters); the field table gets the instantiated copies,
            // never the schema.
            if !td.generic_params.is_empty() {
                continue;
            }
            match &td.body {
                TypeExpr::Product { fields, .. } => {
                    let names: Vec<String> = fields
                        .iter()
                        .filter_map(|f| {
                            if let TypeExpr::Named { name, .. } = f {
                                Some(name.clone())
                            } else {
                                None
                            }
                        })
                        .collect();
                    if !names.is_empty() {
                        product_fields.insert(td.name.name.clone(), names);
                    }
                }
                TypeExpr::Named { name, .. } => {
                    // Newtype `T = U` (or `T = U<…>`): one component named
                    // after the underlying type. The generic args don't
                    // affect the field's name — `MessageContent = Option<Content>`
                    // still has a single field named `Option`. See the language spec
                    // § "Newtypes Are 1-Component Products".
                    product_fields.insert(td.name.name.clone(), vec![name.clone()]);
                }
                TypeExpr::Repeat { ty, count, .. } => {
                    // `T^N` is the N-fold product: N components of one
                    // type, positional by definition.
                    if let Some(elem) = ty.simple_name() {
                        product_fields.insert(
                            td.name.name.clone(),
                            vec![elem.to_string(); *count as usize],
                        );
                        repetitions.insert(td.name.name.clone(), (elem.to_string(), *count));
                    }
                }
                _ => {}
            }
        }
    }

    let mut methods: HashMap<(String, String), MethodSig> = HashMap::new();
    let mut member_arities: HashMap<(String, String), HashSet<usize>> = HashMap::new();
    let mut messages: HashMap<(String, String), MethodSig> = HashMap::new();
    for item in &module.items {
        if let Item::Function(func) = item {
            // A command is reached only through its message, so it is
            // registered there and nowhere a constructor family is read.
            if let Some((receiver, message)) = crate::ast::message_shape(func)
                .filter(|(_, message)| !is_primitive_type_name(message))
            {
                let (return_ty, result_ok_ty) = method_return_summary(&func.return_ty);
                messages.insert(
                    (receiver, message),
                    MethodSig {
                        arity: 1,
                        return_ty,
                        returns: peel_future(&func.return_ty),
                        result_ok_ty,
                    },
                );
                continue;
            }
            if let Some(recv) = &func.receiver {
                let (return_ty, result_ok_ty) = method_return_summary(&func.return_ty);
                let primary_key = (recv.name.clone(), func.name.name.clone());
                let arity = params_arity(&func.params);
                let primary_sig = MethodSig {
                    arity,
                    return_ty: return_ty.clone(),
                    returns: peel_future(&func.return_ty),
                    result_ok_ty: result_ok_ty.clone(),
                };
                // Constructor families: several `Self` members share the
                // `(Type, "Self")` key. The zero-arg member owns it — the
                // `T()` legality check reads this slot's arity — while
                // parameterized members are typed through the per-param
                // commutative entries below. Mirrors codegen's
                // `assign_func_indices` keying.
                member_arities
                    .entry(primary_key.clone())
                    .or_default()
                    .insert(arity);
                if func.name.name == "Self" && !func.params.is_empty() {
                    methods.entry(primary_key).or_insert(primary_sig);
                } else {
                    methods.insert(primary_key, primary_sig);
                }
                // Register under each param type for commutative calling.
                // For constructors (name == "Self"), also register the TYPE NAME as the method
                // so that `param_val.TypeName()` (commutative constructor call) is recognized.
                // For product-type params (A * B), register each component separately.
                // `ctor_arity` is the number of remaining args when that component is the receiver.
                let mut components: Vec<String> = Vec::new();
                for param in &func.params {
                    push_component_names(&param.ty, &mut components);
                }
                // When one component is the receiver, the caller passes
                // the rest as arguments — the same count regardless of
                // whether the components were declared as one product
                // param or (post-flatten, for constructors) as N params.
                let ctor_arity = components.len().saturating_sub(1);
                for (at, param_name) in components.iter().enumerate() {
                    // A constructor is asked by its type's name:
                    // "str".JsonValue() (arity 0) or
                    // Port(...).HttpServer(state) (arity 1).
                    let (name, arity) = match &func.name.name[..] {
                        "Self" => (&recv.name, ctor_arity),
                        _ => (&func.name.name, arity),
                    };
                    let key = (param_name.clone(), name.clone());
                    member_arities.entry(key.clone()).or_default().insert(arity);
                    let sig = MethodSig {
                        arity,
                        return_ty: return_ty.clone(),
                        returns: peel_future(&func.return_ty),
                        result_ok_ty: result_ok_ty.clone(),
                    };
                    // The member whose first input this is owns the name.
                    if at == 0 && func.name.name == "Self" {
                        methods.insert(key, sig);
                    } else {
                        methods.entry(key).or_insert(sig);
                    }
                }
            }
        }
    }

    let mut standalone_types: HashSet<String> = HashSet::new();
    for item in &module.items {
        if let Item::TypeDef(td) = item {
            standalone_types.insert(td.name.name.clone());
        }
    }

    // Type aliases: `A = B` or `A = B<...>` where the right-hand side is a
    // single named type. The checker uses these to resolve method lookups
    // and dispatch-arm pattern matches through alias chains, so methods
    // and variants declared on the base type apply to the alias too.
    //
    // Generic arguments on the right-hand side are stripped at the alias
    // level — `MessageContent = Option<Content>` is recorded as
    // `MessageContent -> Option`. This makes a dispatch on a
    // `MessageContent` value match patterns like `None` / `Some<Content>`
    // (which live under `variant_of["None"] == "Option"`) by walking
    // through the alias.
    let mut aliases: HashMap<String, String> = HashMap::new();
    let mut elem_of: HashMap<String, String> = HashMap::new();
    let mut payload_of: HashMap<String, String> = HashMap::new();
    let mut functions: HashMap<String, MethodSig> = HashMap::new();
    for item in &module.items {
        if let Item::TypeDef(td) = item {
            // A function type aliases its canonical spelling, which is
            // also a lambda's type: a lambda fills a function-typed slot
            // as any value fills a slot of its newtype.
            if let TypeExpr::Function {
                params, return_ty, ..
            } = &td.body
            {
                aliases.insert(td.name.name.clone(), type_expr_canonical(&td.body));
                let (ret, result_ok_ty) = method_return_summary(return_ty);
                functions.insert(
                    td.name.name.clone(),
                    MethodSig {
                        arity: params.len(),
                        return_ty: ret,
                        returns: peel_future(return_ty),
                        result_ok_ty,
                    },
                );
            }
            if let TypeExpr::Named { name, generics, .. } = &td.body {
                aliases.insert(td.name.name.clone(), name.clone());
                if name == "List" || name == "Stream" {
                    if let [TypeExpr::Named { name: elem, .. }] = generics.as_slice() {
                        elem_of.insert(td.name.name.clone(), elem.clone());
                    }
                }
                if matches!(name.as_str(), "Option" | "Result") {
                    if let Some(TypeExpr::Named { name: payload, .. }) = generics.first() {
                        payload_of.insert(td.name.name.clone(), payload.clone());
                    }
                }
            }
        }
    }

    // JSON prelude: a JSON literal types as `Json` even when the module
    // never mentions `canon/Json` (the loader auto-injects the stdlib
    // module only when interpolation / the `Json` validator / `Encoded` is
    // actually used — a fully static literal is a plain constant). For the
    // static case the checker still needs `Json` to be a known type whose
    // alias chain reaches `String`, so `{"k":"v"}.print()` and a `-> Json`
    // annotation work import-free. A user- or stdlib-defined `Json` wins.
    if !types.contains("Json") && !generic_types.contains_key("Json") {
        types.insert("Json".to_string());
        aliases.insert("Json".to_string(), "String".to_string());
    }

    // Same for `Html`: a fully static HTML literal (`<div>hi</div>` —
    // a compile-time constant) is typed `Html` without the stdlib's
    // `web/html.can` in scope, so the checker needs the alias chain to
    // reach `String` intrinsically. A user- or stdlib-defined `Html`
    // wins (the stdlib's is the same `Html = String`).
    if !types.contains("Html") && !generic_types.contains_key("Html") {
        types.insert("Html".to_string());
        aliases.insert("Html".to_string(), "String".to_string());
    }

    // Free functions: every `FunctionDef` with no receiver and a name
    // distinct from `main` and `Self`. These can be invoked with constructor
    // syntax (`Foo()`, `bar(x)`); the checker accepts them in that role and
    // the codegen routes the call through `func_table` lookups.
    let mut free_funcs: HashMap<String, MethodSig> = HashMap::new();
    for item in &module.items {
        if let Item::Function(func) = item {
            if func.receiver.is_some() {
                continue;
            }
            if func.name.name == "main" || func.name.name == "Self" {
                continue;
            }
            let (return_ty, result_ok_ty) = method_return_summary(&func.return_ty);
            free_funcs.insert(
                func.name.name.clone(),
                MethodSig {
                    arity: func.params.len(),
                    return_ty,
                    returns: peel_future(&func.return_ty),
                    result_ok_ty,
                },
            );
        }
    }

    SymbolTable {
        types,
        generic_types,
        variant_of,
        union_members,
        methods,
        member_arities,
        product_fields,
        standalone_types,
        free_funcs,
        aliases,
        elem_of,
        payload_of,
        repetitions,
        messages,
        functions,
    }
}

pub(crate) fn is_primitive_type_name(name: &str) -> bool {
    matches!(
        name,
        "Bool" | "Float" | "Int" | "String" | "Unit" | "Never" | "List" | "Option" | "Result"
    )
}

/// A parameter list's call-site arity: a `T^N` parameter counts as N
/// values, everything else as one.
fn params_arity(params: &[Param]) -> usize {
    params
        .iter()
        .map(|p| match &p.ty {
            TypeExpr::Repeat { count, .. } => *count as usize,
            _ => 1,
        })
        .sum()
}

/// Flatten a parameter type into its component type names: a named type
/// contributes itself, a product its fields, and a `T^N` repetition N
/// copies of its element — one name per call-site value.
fn push_component_names(ty: &TypeExpr, components: &mut Vec<String>) {
    match ty {
        TypeExpr::Named { name, .. } => components.push(name.clone()),
        TypeExpr::Product { fields, .. } => {
            for field in fields {
                push_component_names(field, components);
            }
        }
        TypeExpr::Repeat { ty, count, .. } => {
            if let TypeExpr::Named { name, .. } = ty.as_ref() {
                for _ in 0..*count {
                    components.push(name.clone());
                }
            }
        }
        _ => {}
    }
}

/// A WASI interface's capability is the type its binding file names
/// after the interface (`wasi/clocks@0.3.3/system-clock/main.can`
/// declares `SystemClock = Unit`): the program reaches the host through
/// it, so only the entry (or a test) receives one.
pub fn capabilities(items: &[Item]) -> HashSet<String> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::TypeDef(td)
                if matches!(&td.body, TypeExpr::Named { name, generics, .. } if name == "Unit" && generics.is_empty()) =>
            {
                let bare = td.name.name.rsplit('.').next().unwrap_or(&td.name.name);
                crate::loader::names_interface(bare, td.span.file).then(|| td.name.name.clone())
            }
            _ => None,
        })
        .collect()
}

/// The element type a list-typed expression carries, when its syntax
/// says: a `List(…)` literal's first element, a `List((T) => U {…})` lambda's return
/// type, the receiver of a transform that keeps the element type, or a
/// named list (`Todos = List<Todo>`) reached through the alias chain.
/// `None` when the checker cannot tell — every check built on it stays
/// silent then.
fn list_elem_type(expr: &Expr, symbols: &SymbolTable) -> Option<String> {
    match expr {
        Expr::Constructor { name, args, .. } if name.name == "List" => {
            let first = flatten_product_args(args).first()?;
            let ty = expr_type_name_in_scope(first, symbols);
            (ty != "<unknown>").then_some(ty)
        }
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } if !symbols.methods.keys().any(|(_, m)| m == &method.name) => {
            let stem = method.name.split('<').next().unwrap_or_default();
            match crate::ast::builtin_method_alias(stem).unwrap_or(stem) {
                "map" | "List" => match args.first() {
                    Some(Expr::Lambda {
                        return_ty: TypeExpr::Named { name, .. },
                        ..
                    }) => Some(name.clone()),
                    _ => None,
                },
                "take" | "skip" | "append" | "concat" | "Filter" | "Stream" => {
                    list_elem_type(receiver, symbols)
                }
                "unfold" => {
                    let seed = expr_type_name_in_scope(receiver, symbols);
                    unfold_step(args.first()?, &seed, symbols).map(|(chunk, _)| chunk)
                }
                _ => named_list_elem(&expr_type_name_in_scope(expr, symbols), symbols),
            }
        }
        other => named_list_elem(&expr_type_name_in_scope(other, symbols), symbols),
    }
}

/// The `(chunk, seed)` field types of an `Unfolded` lambda's step —
/// the product its `Option<Step>` return carries, whose one field
/// names the seed's type `recv_ty` (a `String` seed is told from a
/// `String` chunk by its newtype) and whose other, `String`-rooted
/// field is the chunk. `None` for any other shape.
fn unfold_step(lambda: &Expr, recv_ty: &str, symbols: &SymbolTable) -> Option<(String, String)> {
    let Expr::Lambda {
        return_ty:
            TypeExpr::Named {
                name: option,
                generics,
                ..
            },
        ..
    } = lambda
    else {
        return None;
    };
    let [TypeExpr::Named { name: step, .. }] = generics.as_slice() else {
        return None;
    };
    if option != "Option" {
        return None;
    }
    let fields = product_fields_of(step, symbols)?.1;
    let [a, b] = fields.as_slice() else {
        return None;
    };
    let is_string = |f: &str| symbols.resolve_alias(f) == "String";
    let is_seed = |f: &str| widens_to(f, recv_ty, symbols);
    match (is_seed(a), is_seed(b)) {
        (true, false) if is_string(b) => Some((b.clone(), a.clone())),
        (false, true) if is_string(a) => Some((a.clone(), b.clone())),
        _ => None,
    }
}

/// The element type behind a list newtype, through its alias chain.
fn named_list_elem(name: &str, symbols: &SymbolTable) -> Option<String> {
    let mut current = name;
    for _ in 0..20 {
        if let Some(elem) = symbols.elem_of.get(current) {
            return Some(elem.clone());
        }
        current = symbols.aliases.get(current)?;
    }
    None
}

/// A call's arguments with a lone product flattened to its components.
fn flatten_product_args(args: &[Expr]) -> &[Expr] {
    match args {
        [Expr::ProductValue { fields, .. }] => fields,
        other => other,
    }
}

fn repetition_of(name: &str, symbols: &SymbolTable) -> Option<(String, u64)> {
    let mut current = name;
    for _ in 0..20 {
        if let Some((elem, count)) = symbols.repetitions.get(current) {
            return Some((elem.clone(), *count));
        }
        current = symbols.aliases.get(current)?;
    }
    None
}

/// The product a construction of `name` builds and the fields it has to
/// supply: `name` itself, or — for a newtype of a product (`Parsed =
/// Todo`, itself a one-field entry in `product_fields`) — the product it
/// aliases, so a lone argument can't slip through the wrapper. A name
/// with a constructor family of its own is a call, not a construction,
/// and the family's arity is checked by method lookup instead.
fn product_fields_of(name: &str, symbols: &SymbolTable) -> Option<(String, Vec<String>)> {
    let mut current = name;
    for _ in 0..20 {
        if let Some(fields) = symbols.product_fields.get(current) {
            if fields.len() >= 2 {
                return Some((current.to_string(), fields.clone()));
            }
        }
        if symbols.methods.keys().any(|(_, m)| m == current) {
            return None;
        }
        current = symbols.aliases.get(current)?;
    }
    None
}

/// Whether a value of type `ty` is a `target` through its newtype chain
/// (`Outer = Tables` makes an `Outer` a `Tables`, and a `Tables` an
/// `Outer`'s payload either way round).
fn widens_to(ty: &str, target: &str, symbols: &SymbolTable) -> bool {
    let chain = |from: &str| {
        let mut out = vec![from.to_string()];
        let mut current = from;
        for _ in 0..20 {
            match symbols.aliases.get(current) {
                Some(next) => {
                    current = next;
                    out.push(next.clone());
                }
                None => break,
            }
        }
        out
    };
    chain(ty).iter().any(|t| t == target) || chain(target).iter().any(|t| t == ty)
}

/// When the lone arg is a value-level product, flatten it: `m(A * B)` has
/// arity 2, not 1. Otherwise the arity is just `args.len()`.
fn effective_call_arity(args: &[Expr]) -> usize {
    if args.len() == 1 {
        if let Expr::ProductValue { fields, .. } = &args[0] {
            return fields.len();
        }
    }
    args.len()
}

/// Summarises a function's declared return type into:
///   - the bare name used for type-checking comparisons (`"Result"`,
///     `"Unit"`, …), and
///   - the Ok-payload name when the return is a `Result<X, Y>` or
///     `Option<X>`, so `?` can give the extracted value its proper type.
///
/// `Future<T>` is transparent here: what a passage answers is there when
/// it is read.
///
/// `Stream<T>` is **not** peeled. A function returning `Stream<T>` is
/// producing a stream value that downstream combinators (`map`, `take`,
/// `concat`, …) operate on directly.
fn peel_future(ty: &TypeExpr) -> TypeExpr {
    match ty {
        TypeExpr::Named { name, generics, .. } if name == "Future" && generics.len() == 1 => {
            generics[0].clone()
        }
        other => other.clone(),
    }
}

fn method_return_summary(ty: &TypeExpr) -> (String, Option<String>) {
    match ty {
        TypeExpr::Named { name, generics, .. } => {
            // Peel one layer of `Future<…>` only — the await is implicit so
            // the rest of the checker only ever sees the already-awaited
            // type. `Stream<…>` stays as-is (producer-side type).
            if name == "Future" && generics.len() == 1 {
                return method_return_summary(&generics[0]);
            }
            let bare = name.clone();
            let ok_ty = match name.as_str() {
                "Result" | "Option" => generics.first().and_then(|g| match g {
                    TypeExpr::Named { name, .. } => Some(name.clone()),
                    _ => None,
                }),
                _ => None,
            };
            (bare, ok_ty)
        }
        _ => ("<complex>".to_string(), None),
    }
}

/// Combined method lookup: tries the receiver type as given, then walks the
/// type-alias chain (`Path → String`, `Now → String`, …) up to the depth
/// cap, checking both `is_known_method` (built-ins) and `symbols.methods`
/// (user/extern declarations) at each step.
fn method_known_via_aliases(
    receiver_ty: &str,
    method: &str,
    arg_count: usize,
    symbols: &SymbolTable,
) -> bool {
    let mut current = receiver_ty;
    let mut depth = 0;
    loop {
        // Newtype unwrap projection reaches any ancestor type in the alias
        // chain: `Cleared = Todos = String` makes `Cleared.String` (or the
        // piped `-> String`) a valid unwrap. Newtypes are 1-component
        // products, so the projection composes the whole way down.
        if arg_count == 0 && current == method {
            return true;
        }
        if is_known_method(current, method, arg_count) {
            return true;
        }
        // Every member's arity, not the one `methods` keeps per key:
        // `Caption -> Tile("b")` is the `Caption * String` member even
        // beside `Actions * Caption * String => Tile`.
        if symbols
            .member_arities
            .get(&(current.to_string(), method.to_string()))
            .is_some_and(|arities| arities.contains(&arg_count))
        {
            return true;
        }
        if depth >= 20 {
            return false;
        }
        match symbols.aliases.get(current) {
            Some(next) => {
                current = next.as_str();
                depth += 1;
            }
            None => return false,
        }
    }
}

fn is_known_method(receiver_ty: &str, method: &str, arg_count: usize) -> bool {
    // A receiver the checker cannot type accepts nothing: what it
    // cannot see, codegen cannot lower faithfully (accepted = implemented).
    if receiver_ty == "Self" {
        return true;
    }
    // Types-only vocabulary (`Print`/`Sum`/`Joined`/…) maps to the
    // camelCase builtin; only consulted here after user/stdlib lookup
    // missed, so a same-named function still wins.
    let method = crate::ast::builtin_method_alias(method).unwrap_or(method);
    // `print` takes its stream's capability: `-> Print(Stdout)`,
    // `-> Eprint(Stderr)` (`check_expr` checks which).
    if matches!(
        (receiver_ty, method, arg_count),
        ("String" | "Int" | "Float" | "Bool", "print" | "eprint", 1)
    ) {
        return true;
    }
    // Only the base comparisons (`eq`/`lt`) are builtins; the derived
    // `ne`/`le`/`gt`/`ge` are stdlib constructor families
    // (`canon/{int,float,string}.can`) found via `symbols.methods`.
    if matches!(receiver_ty, "Int" | "Float")
        && matches!(method, "add" | "sub" | "mul" | "div" | "rem" | "eq" | "lt")
        && arg_count == 1
    {
        return true;
    }
    if receiver_ty == "Int"
        && matches!(method, "bitAnd" | "bitOr" | "bitXor" | "shl" | "shr")
        && arg_count == 1
    {
        return true;
    }
    if receiver_ty == "String"
        && matches!(
            (method, arg_count),
            ("concat", 1)
                | ("length", 0)
                | ("byteAt", 1)
                | ("substring", 2)
                | ("eq", 1)
                | ("lt", 1)
        )
    {
        return true;
    }
    if receiver_ty == "List"
        && matches!(
            (method, arg_count),
            ("length", 0)
                | ("first", 0)
                | ("get", 1)
                | ("map", 1)
                | ("fold", 2)
                | ("take", 1)
                | ("skip", 1)
                | ("append", 1)
                | ("concat", 1)
                | ("Stream", 0)
        )
    {
        return true;
    }
    if receiver_ty == "Stream"
        && matches!(
            (method, arg_count),
            ("first", 0) | ("map", 1) | ("fold", 2) | ("take", 1)
        )
    {
        return true;
    }
    // Any value seeds a stream.
    if (method, arg_count) == ("unfold", 1) {
        return true;
    }
    // NOTE: `Map` and `Set` have no builtin entries — they are pure
    // Canon (`canon/Map`, `canon/Set`: sorted recursive
    // unions), so their methods arrive through `symbols.methods` like
    // any other stdlib declaration once the module is imported.
    false
}

pub fn did_you_mean<'n>(name: &str, in_scope: impl Iterator<Item = &'n str>) -> String {
    match crate::add::declaring_packages(name).as_slice() {
        [] => {}
        [package] => {
            return format!(
                " — the package `{package}` declares it: `{}`",
                crate::add::moved_add(package)
            )
        }
        several => {
            return format!(
                " — the packages `{}` declare it (https://almaju.github.io/canon-packages/)",
                several.join("`, `")
            )
        }
    }
    let budget = (name.chars().count() / 3).max(1);
    let fixed: Vec<&str> = crate::ast::builtin_pipe_vocabulary()
        .chain(crate::loader::prelude_names())
        .collect();
    in_scope
        .chain(fixed)
        .filter(|c| *c != name && c.starts_with(|ch: char| ch.is_ascii_uppercase()))
        .filter(|c| !crate::names::written(c).ends_with('_'))
        .map(|c| (edit_distance(name, c), c))
        .filter(|(d, _)| *d <= budget)
        .min_by_key(|&(d, c)| (d, edit_distance(&name.to_lowercase(), &c.to_lowercase()), c))
        .map(|(_, c)| format!(" — did you mean `{c}`?"))
        .unwrap_or_default()
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

/// The case a value is, when that case is a type of its own: what takes
/// the case is looked for before what takes its choice.
fn own_case<'a>(value: &'a Expr, symbols: &SymbolTable) -> Option<&'a str> {
    let (Expr::Ident(name) | Expr::Constructor { name, .. }) = value else {
        return None;
    };
    let is_own = symbols.standalone_types.contains(&name.name)
        && symbols.variant_of.contains_key(&name.name);
    is_own.then_some(name.name.as_str())
}

/// The static type name of an expression, or `"<unknown>"` when the
/// analysis can't see through it. Crate-visible for tooling: LSP
/// completion types the chain left of the cursor with the same rules
/// the checker applies at construction sites.
pub(crate) fn expr_type_name_in_scope(expr: &Expr, symbols: &SymbolTable) -> String {
    match expr {
        Expr::Ident(ident) => {
            // A bare variant *tag* — a name declared only by appearing in
            // a union — widens to that union. A variant with its own
            // `TypeDef` does not: an identifier is a parameter or an
            // arm binding, and there it holds the variant's payload, so
            // `Name = Text` inside `Token = Name + Number` is a `Text`.
            // Widening it made a literal dispatch on such a parameter
            // report the union as the scrutinee.
            match symbols.variant_of.get(&ident.name) {
                Some(parent) if !symbols.standalone_types.contains(&ident.name) => parent.clone(),
                _ => ident.name.clone(),
            }
        }
        Expr::StringLit { .. } => "String".to_string(),
        Expr::IntLit { .. } => "Int".to_string(),
        Expr::FloatLit { .. } => "Float".to_string(),
        Expr::Constructor { name, .. }
            if !symbols.knows_type(&name.name)
                && !symbols.variant_of.contains_key(&name.name)
                && !symbols.free_funcs.contains_key(&name.name) =>
        {
            "<unknown>".to_string()
        }
        Expr::Constructor { name, args, .. } => {
            // Variants widen to their parent union (e.g. `Some(x)` typed as
            // `Option`); free-function constructors take their declared
            // return type; everything else is treated as the type name
            // itself (newtype wrap). A variant built by a constructor of
            // its own is what this one returns.
            let member = |from: &String| {
                let mut cur = from.clone();
                for _ in 0..20 {
                    if let Some(sig) = symbols.methods.get(&(cur.clone(), name.name.clone())) {
                        return Some(sig.return_ty.clone());
                    }
                    cur = symbols.aliases.get(&cur)?.clone();
                }
                None
            };
            let from = args.first().map(|a| expr_type_name_in_scope(a, symbols));
            let variant = symbols.widens_into(&name.name);
            if let Some(parent) = variant.filter(|_| from.as_ref().and_then(member).is_none()) {
                parent.clone()
            } else if let Some(t) = from.filter(|t| t != &name.name) {
                // A constructor is identity when the argument already has
                // the target type (`Int(1)` is an `Int`, `Label("x")`
                // wraps) and a *declared conversion* otherwise
                // (conversion is construction, the language spec
                // § Conversions). A conversion is a self-named
                // constructor on the source type — `Int = (String) ->
                // Result<Int, MalformedInt>` registers as `("String",
                // "Int")` — so its declared return type wins for
                // non-matching arguments. This is what types each member
                // of a constructor *family* (`Json = (Bool) -> Json` vs
                // `Json = (String) -> Result<Json, MalformedJson>`) at
                // its call site. The lookup walks the argument's alias
                // chain so a newtyped argument still finds a member
                // declared on its underlying type. No declaration found
                // = plain newtype/product wrap, typed as the
                // constructor's name.
                member(&t).unwrap_or_else(|| {
                    symbols
                        .free_funcs
                        .get(&name.name)
                        .map(|sig| sig.return_ty.clone())
                        .unwrap_or_else(|| name.name.clone())
                })
            } else if let Some(sig) = symbols.free_funcs.get(&name.name) {
                sig.return_ty.clone()
            } else if let Some(sig) = symbols
                .methods
                .get(&(name.name.clone(), "Self".to_string()))
                .filter(|sig| sig.arity == 0)
            {
                // A zero-arg construction takes the nullary constructor's
                // declared return type — an accessor-style constructor may
                // construct into a wrapper (`Unit => Option<Head>`), and the
                // dispatch/`?` on `Head()` must see `Option<Head>`, not `Head`.
                sig.return_ty.clone()
            } else {
                name.name.clone()
            }
        }
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } => {
            // A value piped into a function-typed input applies it.
            if let Some(sig) = symbols
                .functions
                .get(&method.name)
                .filter(|_| crate::ast::applies_function(&method.name, args))
            {
                return sig.return_ty.clone();
            }
            // `Folded` yields whatever its lambda accumulates: the
            // lambda's declared return type.
            if let Some(ty) = fold_result_type(&method.name, args) {
                return ty;
            }
            let recv_ty = expr_type_name_in_scope(receiver, symbols);
            // A declared member is found on the receiver's type or any
            // ancestor on its alias chain, the way `method_known_via_aliases`
            // accepts the call: `LimbsLeftover -> LimbsBelow(…)` with
            // `LimbsLeftover = Limbs` is the member declared on `Limbs`.
            let canonical = crate::ast::builtin_method_alias(&method.name);
            let own = own_case(receiver, symbols).into_iter();
            for mut current in own.chain([recv_ty.as_str()]) {
                for _ in 0..20 {
                    if let Some(sig) = symbols.message_sig(current, &method.name) {
                        return sig.return_ty.clone();
                    }
                    // A member taking more or fewer inputs doesn't take this
                    // call: `body -> Reply` beside `Body * Endpoint => Reply`
                    // relabels (or builds the product), as codegen compiles it.
                    let key = (current.to_string(), method.name.clone());
                    if symbols.types.contains(&method.name)
                        && symbols
                            .member_arities
                            .get(&key)
                            .is_some_and(|arities| !arities.contains(&effective_call_arity(args)))
                    {
                        return method.name.clone();
                    }
                    if let Some(sig) = symbols.methods.get(&key) {
                        return sig.return_ty.clone();
                    }
                    if let Some(sig) = canonical
                        .and_then(|c| symbols.methods.get(&(current.to_string(), c.to_string())))
                    {
                        return sig.return_ty.clone();
                    }
                    match symbols.aliases.get(current) {
                        Some(next) => current = next.as_str(),
                        None => break,
                    }
                }
            }
            // A list relabelled into a declared list newtype (`list ->
            // Todos` with `Todos = List<Todo>`) is a `Todos` — the wrap
            // the method paths above cannot see when `Todos` also has a
            // constructor family keyed on other inputs.
            if matches!(recv_ty.as_str(), "List" | "<unknown>")
                && symbols.elem_of.contains_key(&method.name)
            {
                return method.name.clone();
            }
            // Newtype unwrap projection: `cleared -> String` where
            // `Cleared = Todos = String` yields `String` — the method name
            // is an ancestor type reached along the receiver's alias chain.
            {
                let mut current = recv_ty.clone();
                for _ in 0..20 {
                    if current == method.name {
                        return method.name.clone();
                    }
                    match symbols.aliases.get(&current) {
                        Some(next) => current = next.clone(),
                        None => break,
                    }
                }
            }
            // Piped construction (`A -> B(rest)` builds a `B`, exactly as
            // `B(A * rest)` does): a variant widens to its parent union
            // (`x -> Some` is an `Option`); a primitive or any other type
            // constructor produces its own type (`5 -> Int`, `7 -> Left`).
            // Mirrors the `Expr::Constructor` arm. Names with a
            // shape/constructor body (`Served`, `Route`, `TestResult`) are
            // excluded — their declared return type is resolved by the
            // lookups above (or the builtin fallback), so a shape's result
            // is never masked by its own newtype declaration.
            if let Some(parent) = symbols.widens_into(&method.name) {
                return parent.clone();
            }
            let is_shape = symbols.methods.keys().any(|(_, m)| m == &method.name)
                || crate::ast::is_builtin_pipe_vocabulary(&method.name);
            if !is_shape
                && (symbols.standalone_types.contains(&method.name)
                    || matches!(method.name.as_str(), "Int" | "Float" | "String" | "Bool"))
            {
                return method.name.clone();
            }
            // A builtin on a newtype receiver is the base's operation
            // with the base's result: `Limbs -> Length` with `Limbs =
            // List<Int>` is the list's `Length`, and `Unix ->
            // Remainder(60)` is an `Int` — a relabel (`-> Second`) gives
            // it a name again. Walk the alias chain to the base the
            // table knows.
            let mut current = recv_ty.as_str();
            for _ in 0..20 {
                let ty = method_return_type(current, &method.name);
                if ty != "<unknown>" {
                    return ty;
                }
                match symbols.aliases.get(current) {
                    Some(next) => current = next.as_str(),
                    None => break,
                }
            }
            // A pipe into a declared type that no member takes is the
            // relabel `Streamed -> Read`, and a pipe into a variant tags
            // the value (`Unit() -> Ok` is a `Result`) — the same rule
            // the `Constructor` arm applies to `Read(streamed)`.
            if args.is_empty() {
                if let Some(parent) = symbols.widens_into(&method.name) {
                    return parent.clone();
                }
                if symbols.types.contains(&method.name) {
                    return method.name.clone();
                }
            }
            "<unknown>".to_string()
        }
        Expr::Match { arms, .. } => arms
            .first()
            .map(|arm| match &arm.return_ty {
                TypeExpr::Named { name, .. } => name.clone(),
                _ => "<unknown>".to_string(),
            })
            .unwrap_or_else(|| "<unknown>".to_string()),
        Expr::Try { inner, .. } => {
            // The payload a named `Option<T>` / `Result<T, _>` alias
            // carries (`MaybeValue = Option<Int>`), reached along the
            // inner expression's alias chain — the fallback every
            // branch below ends in.
            let aliased_payload = || {
                let ty = expr_type_name_in_scope(inner, symbols);
                let mut current = ty.as_str();
                for _ in 0..20 {
                    if let Some(payload) = symbols.payload_of.get(current) {
                        return payload.clone();
                    }
                    match symbols.aliases.get(current) {
                        Some(next) => current = next.as_str(),
                        None => break,
                    }
                }
                "<unknown>".to_string()
            };
            // `?` extracts the Ok/Some payload. We compute its type by
            // either inspecting the inner constructor directly (`Ok(x)?`)
            // or, for a method call returning `Result<X, _>` / `Option<X>`,
            // looking up the method's signature in the symbol table.
            match &**inner {
                Expr::Constructor { name, args, .. } => {
                    if matches!(name.name.as_str(), "Ok" | "Some") && !args.is_empty() {
                        return expr_type_name_in_scope(&args[0], symbols);
                    }
                    // Free-function constructor (`Now = () -> Now`):
                    if let Some(sig) = symbols.free_funcs.get(&name.name) {
                        if let Some(ok) = &sig.result_ok_ty {
                            return ok.clone();
                        }
                    }
                    // A nullary member (`Unit => Result<Stdin, IoError>`)
                    // sits under its type's `Self` key.
                    if args.is_empty() {
                        if let Some(sig) = symbols
                            .methods
                            .get(&(name.name.clone(), "Self".to_string()))
                        {
                            if let Some(ok) = &sig.result_ok_ty {
                                return ok.clone();
                            }
                        }
                    }
                    // Method-style constructor invoked as `Name(arg)`
                    // (e.g. `Url("…")` dispatches to
                    // `Url = (String) -> Result<Url, InvalidUrl>`). The
                    // receiver type is inferred from `args[0]` and the
                    // function is registered in `methods[(recv, name)]`.
                    if let Some(arg) = args.first() {
                        let arg_ty = expr_type_name_in_scope(arg, symbols);
                        let mut current = arg_ty.as_str();
                        for _ in 0..20 {
                            if let Some(sig) = symbols
                                .methods
                                .get(&(current.to_string(), name.name.clone()))
                            {
                                if let Some(ok) = &sig.result_ok_ty {
                                    return ok.clone();
                                }
                                break;
                            }
                            match symbols.aliases.get(current) {
                                Some(next) => current = next.as_str(),
                                None => break,
                            }
                        }
                    }
                    aliased_payload()
                }
                Expr::MethodCall {
                    receiver, method, ..
                } => {
                    // `list -> At(n)?` / `list -> First?` hands back an
                    // element, typed from the list: a literal's first
                    // element, or a declared list newtype's element.
                    if matches!(
                        crate::ast::builtin_method_alias(&method.name),
                        Some("get" | "first")
                    ) {
                        if let Some(elem) = list_elem_type(receiver, symbols) {
                            return elem;
                        }
                    }
                    let recv_ty = expr_type_name_in_scope(receiver, symbols);
                    if crate::ast::builtin_method_alias(&method.name) == Some("byteAt")
                        && symbols.resolve_alias(&recv_ty) == "String"
                    {
                        return "Byte".to_string();
                    }
                    if let Some(sig) = symbols.message_sig(&recv_ty, &method.name) {
                        return sig.result_ok_ty.clone().unwrap_or_else(aliased_payload);
                    }
                    let mut current = recv_ty.as_str();
                    for _ in 0..20 {
                        if let Some(sig) = symbols
                            .methods
                            .get(&(current.to_string(), method.name.clone()))
                        {
                            if let Some(ok) = &sig.result_ok_ty {
                                return ok.clone();
                            }
                            break;
                        }
                        match symbols.aliases.get(current) {
                            Some(next) => current = next.as_str(),
                            None => break,
                        }
                    }
                    aliased_payload()
                }
                _ => aliased_payload(),
            }
        }
        Expr::Lambda {
            params,
            return_ty,
            span,
            ..
        } => type_expr_canonical(&TypeExpr::Function {
            generic_params: Vec::new(),
            params: params.iter().map(|p| p.ty.clone()).collect(),
            return_ty: Box::new(return_ty.clone()),
            span: *span,
        }),
        Expr::ProductValue { .. } => "<unknown>".to_string(),
        Expr::FieldAccess {
            receiver, field, ..
        } => {
            // Positional access into a repetition parameter (`Int.1`):
            // every component has the element's type, which is the
            // receiver's own name. Validity (the receiver really is a
            // repeated parameter, the index is in range) is scope
            // information checked in `check_expr`.
            if field.name.parse::<u64>().is_ok() {
                let recv_ty = match receiver.as_ref() {
                    Expr::Ident(recv_ident) => recv_ident.name.clone(),
                    other => expr_type_name_in_scope(other, symbols),
                };
                return match repetition_of(&recv_ty, symbols) {
                    Some((elem, _)) => elem,
                    None => recv_ty,
                };
            }
            // If this is a zero-arg builtin method used without parens, return
            // its return type rather than the field name. We walk the alias
            // chain so `.print` on `Path` / `Now` / etc. resolves through to
            // the underlying `String`'s `print`.
            // A type on the receiver's own alias chain is the newtype
            // projection (`Loaded.Json`, `Loaded = Json`), never the
            // conversion its family may declare from a type further down
            // (`String => Result<Json, MalformedJson>`).
            let recv_ty = expr_type_name_in_scope(receiver, symbols);
            let mut current = recv_ty.as_str();
            for _ in 0..20 {
                if current == field.name {
                    return field.name.clone();
                }
                let ret = method_return_type(current, &field.name);
                if ret != "<unknown>" {
                    return ret;
                }
                if let Some(sig) = symbols
                    .methods
                    .get(&(current.to_string(), field.name.clone()))
                {
                    return sig.return_ty.clone();
                }
                match symbols.aliases.get(current) {
                    Some(next) => current = next.as_str(),
                    None => break,
                }
            }
            field.name.clone()
        }
        // A JSON literal expression has type `Json` (declared in
        // `canon/json.can` as `Json = String`). The checker resolves
        // method dispatch on `Json` through the normal newtype-aliasing
        // path, so `.print` (on String), `.concat` (on String), and
        // `Json`-specific methods all line up.
        //
        // Requires `use canon/Json` to be in scope at the call site
        // — same shape as any other stdlib type. JSON literal syntax
        // is first-class, but its *type name* is part of the stdlib.
        Expr::JsonLit { .. } => "Json".to_string(),
        // HTML literals are `Html` (a `String` newtype) — like `Json`,
        // the type name is intrinsically known to the checker so a
        // fully static literal needs no import (see `symbol_table`).
        Expr::HtmlLit { .. } => "Html".to_string(),
        // A backtick format string produces a plain `String`.
        Expr::FormatLit { .. } => "String".to_string(),
    }
}

/// The type a `Folded` call produces — its lambda's declared return
/// type, the accumulator — or `None` for any other method. The fold's
/// argument is `init * lambda` in either order.
pub(crate) fn fold_result_type(method: &str, args: &[Expr]) -> Option<String> {
    if crate::ast::builtin_method_alias(method).unwrap_or(method) != "fold" {
        return None;
    }
    let parts: &[Expr] = match args {
        [Expr::ProductValue { fields, .. }] => fields,
        other => other,
    };
    parts.iter().find_map(|e| match e {
        Expr::Lambda {
            return_ty: TypeExpr::Named { name, .. },
            ..
        } => Some(name.clone()),
        _ => None,
    })
}

/// The builtin-method fallback table: what `receiver_ty -> method`
/// returns when no user/stdlib declaration claims the pair, or
/// `"<unknown>"` when the builtin doesn't exist on that receiver.
/// Crate-visible for tooling: LSP completion gates the builtin pipe
/// vocabulary (`Sum`, `Print`, `Joined`, …) on the same table.
pub(crate) fn method_return_type(receiver_ty: &str, method: &str) -> String {
    let method = crate::ast::builtin_method_alias(method).unwrap_or(method);
    match (receiver_ty, method) {
        ("String" | "Int" | "Float" | "Bool", "print" | "eprint") => "Unit".to_string(),
        (
            "Int",
            "add" | "sub" | "mul" | "div" | "rem" | "bitAnd" | "bitOr" | "bitXor" | "shl" | "shr",
        ) => "Int".to_string(),
        ("Float", "Int") => "Int".to_string(),
        ("Int", "Float") => "Float".to_string(),
        ("Float", "add" | "sub" | "mul" | "div" | "rem") => "Float".to_string(),
        ("Int", "eq" | "lt") => "Bool".to_string(),
        ("Float", "eq" | "lt") => "Bool".to_string(),
        ("String", "concat" | "substring") => "String".to_string(),
        ("String", "length") => "Int".to_string(),
        ("String", "byteAt") => "Option".to_string(),
        ("String", "eq" | "lt") => "Bool".to_string(),
        ("List", "length") => "Int".to_string(),
        ("List", "take" | "skip") => "List".to_string(),
        ("List", "first") => "Option".to_string(),
        ("List", "get") => "Option".to_string(),
        ("List", "append" | "concat") => "List".to_string(),
        ("List", "Stream") | ("Stream", "map" | "take") | (_, "unfold") => "Stream".to_string(),
        ("Stream", "first") => "Option".to_string(),
        _ => "<unknown>".to_string(),
    }
}

/// Gives each field that `module` reads the spelling its receiver declares,
/// and each choice a value is one of, the one its type names.
/// Loading spells a contested name as the file imports it, but a field is
/// reached through its record, not imported: `Row.Value` reads the `Value`
/// that `Row` declares, whichever module that is from.
pub(crate) fn settle_fields(module: &mut Module, symbols: &SymbolTable) {
    for item in &mut module.items {
        let Item::Function(f) = item else { continue };
        for expr in &mut f.body.exprs {
            settle_field(expr, symbols);
        }
    }
}

/// What is read inside goes first: it says the type that `expr` reads.
fn settle_field(expr: &mut Expr, symbols: &SymbolTable) {
    for within in crate::ast::within(expr) {
        settle_field(within, symbols);
    }
    let bare = |n: &str| n.rsplit('.').next().unwrap_or(n).to_string();
    let settle = |name: &mut String, among: &mut dyn Iterator<Item = &String>| {
        let mut among = among.filter(|n| bare(n) == bare(name)).peekable();
        let first = among.peek().map(|n| n.to_string());
        if let Some(declared) = first.filter(|_| !among.any(|n| n == name)) {
            *name = declared;
        }
    };
    let named = |name: &&String| symbols.aliases.get(*name);
    match expr {
        // A part of a record, or what a name stands for.
        Expr::FieldAccess {
            receiver, field, ..
        } => {
            let of = expr_type_name_in_scope(receiver, symbols);
            let names = std::iter::successors(Some(&of), named).take(20);
            let fields = names
                .clone()
                .filter_map(|of| symbols.product_fields.get(of));
            settle(&mut field.name, &mut fields.flatten().chain(names.skip(1)));
        }
        Expr::MethodCall {
            receiver, method, ..
        } => {
            let of = expr_type_name_in_scope(receiver, symbols);
            let called = (of, method.name.clone());
            if !symbols.methods.contains_key(&called) {
                let mut names = std::iter::successors(named(&&called.0), named).take(20);
                settle(&mut method.name, &mut names);
            }
        }
        _ => {}
    }
}
