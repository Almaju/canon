use crate::error::Span;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct Module {
    pub imports: Vec<Import>,
    pub items: Vec<Item>,
    pub span: Span,
    /// The WIT the program's bindings import: the project's `wit/` over
    /// the vendored WASI. `None` is the vendored WASI alone.
    pub wit: Option<std::sync::Arc<wit_parser::Resolve>>,
}

/// `Name <- path`: the file names `Name`, declared in the module at
/// `path` — another folder of its package, or another package.
#[derive(Debug, Clone)]
pub struct Import {
    pub name: Ident,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Function(FunctionDef),
    TypeDef(TypeDef),
}

impl Item {
    pub fn span(&self) -> Span {
        match self {
            Item::Function(f) => f.span,
            Item::TypeDef(t) => t.span,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TypeDef {
    pub name: Ident,
    pub generic_params: Vec<GenericParam>,
    pub body: TypeExpr,
    /// What a function gives, under the name of the function
    /// (`take<T> = Int * List<T> => List<T>`): no source writes this
    /// type, and its values are those of `body`.
    pub function: bool,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GenericParam {
    pub name: Ident,
    pub bound: Option<TypeExpr>,
    pub span: Span,
}

/// A passage, its inputs one by one, under the name of the type it gives.
#[derive(Debug, Clone, PartialEq)]
pub struct FunctionDef {
    pub name: Ident,
    pub generic_params: Vec<GenericParam>,
    pub params: Vec<TypeExpr>,
    pub return_ty: TypeExpr,
    pub body: Block,
    pub extern_wasm: Option<ExternWasm>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExternWasm {
    /// WASI import path, e.g. `"wasi:filesystem/types@0.3.3#read-via-stream"`
    pub path: String,
    pub is_async: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TypeExpr {
    Named {
        name: String,
        generics: Vec<TypeExpr>,
        span: Span,
    },
    Union {
        variants: Vec<TypeExpr>,
        span: Span,
    },
    Product {
        fields: Vec<TypeExpr>,
        span: Span,
    },
    Repeat {
        ty: Box<TypeExpr>,
        count: u64,
        span: Span,
    },
    Function {
        generic_params: Vec<GenericParam>,
        params: Vec<TypeExpr>,
        return_ty: Box<TypeExpr>,
        span: Span,
    },
}

impl TypeExpr {
    pub fn span(&self) -> Span {
        match self {
            TypeExpr::Named { span, .. } => *span,
            TypeExpr::Union { span, .. } => *span,
            TypeExpr::Product { span, .. } => *span,
            TypeExpr::Repeat { span, .. } => *span,
            TypeExpr::Function { span, .. } => *span,
        }
    }

    pub fn simple_name(&self) -> Option<&str> {
        if let TypeExpr::Named { name, generics, .. } = self {
            if generics.is_empty() {
                return Some(name);
            }
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub exprs: Vec<Expr>,
    pub span: Span,
}

/// One piece of a literal with holes: a JSON, HTML or format literal.
#[derive(Debug, Clone, PartialEq)]
pub enum LitPart {
    /// Text of the literal's own language (`{"k":`, `<div>`), inlined
    /// verbatim into the output.
    Static(String),
    /// An interpolated Canon expression, whose value is converted at run
    /// time (`-> Encoded`, `-> Escaped`, `-> String`) and concatenated
    /// into the surrounding text.
    Interp(Box<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Ident(Ident),
    StringLit {
        value: String,
        span: Span,
    },
    IntLit {
        value: i64,
        span: Span,
    },
    FloatLit {
        value: f64,
        span: Span,
    },
    Constructor {
        name: Ident,
        /// Explicit type arguments at the call site (`Map<String, Int>()`).
        /// Empty for the ordinary un-annotated call. Only meaningful on
        /// generic type names — the checker rejects them elsewhere.
        type_args: Vec<TypeExpr>,
        args: Vec<Expr>,
        span: Span,
    },
    MethodCall {
        receiver: Box<Expr>,
        method: Ident,
        /// Explicit type arguments at the call site — see
        /// `Constructor::type_args`; carried on both the dot and pipe forms.
        type_args: Vec<TypeExpr>,
        args: Vec<Expr>,
        /// Written in the pipe form `value -> Name(rest…)` — the third
        /// spelling of the commutative call (`Name(value, rest…)` /
        /// `value.Name(rest…)`), mirroring the declaration arrow
        /// `(A) => B { … }` at the value level. Semantics are identical
        /// to the dot form; the flag only preserves the surface
        /// spelling for `emit`.
        piped: bool,
        span: Span,
    },
    Match {
        scrutinee: Box<Expr>,
        arms: Vec<MatchArm>,
        span: Span,
    },
    Try {
        inner: Box<Expr>,
        span: Span,
    },
    Lambda {
        params: Vec<TypeExpr>,
        return_ty: TypeExpr,
        body: Block,
        span: Span,
    },
    ProductValue {
        fields: Vec<Expr>,
        span: Span,
    },
    FieldAccess {
        receiver: Box<Expr>,
        field: Ident,
        span: Span,
    },
    /// A JSON object or array literal: `{"k": value, ...}` / `[v, ...]`.
    ///
    /// Compiled-out at parse time into an alternating list of `Static`
    /// (pre-encoded JSON text fragments) and `Interp` (arbitrary Canon
    /// expressions whose runtime values are `-> Encoded`-converted and
    /// concatenated into the surrounding scaffolding). When `parts`
    /// contains a single `Static`, the literal is fully constant and
    /// codegen lowers it to a single string-literal load; otherwise it
    /// emits a `String.concat` chain over the parts.
    JsonLit {
        parts: Vec<LitPart>,
        span: Span,
    },
    /// An HTML element literal: `<div>hello {Model}</div>`.
    ///
    /// Lexed as raw text (an HTML literal starts at a `<` immediately
    /// followed by a lowercase tag name — a position where `<` is never
    /// valid Canon) and compiled-out at parse time into an alternating
    /// list of `Static` (raw HTML text fragments) and `Interp`
    /// (arbitrary Canon expressions in `{…}` holes whose runtime values
    /// are `-> Escaped`-converted and concatenated into the surrounding
    /// markup). When `parts` is a single `Static`, the literal is fully
    /// constant and codegen lowers it to one string-literal load;
    /// otherwise it emits a `String.concat` chain over the parts.
    HtmlLit {
        parts: Vec<LitPart>,
        span: Span,
    },
    /// A backtick format string: `` `count: {n}` ``.
    ///
    /// The plain-`String` mirror of `HtmlLit`/`JsonLit`. Lexed as raw
    /// text with `{…}` interpolation holes (`{{` / `}}` escape literal
    /// braces) and compiled-out at codegen into an alternating list of
    /// `Static` (raw text fragments) and `Interp` (arbitrary Canon
    /// expressions whose runtime values are `-> String`-converted and
    /// concatenated). A backtick string with no holes is folded to a
    /// plain `StringLit` by the parser, so `FormatLit` always carries at
    /// least one `Interp` part.
    FormatLit {
        parts: Vec<LitPart>,
        span: Span,
    },
}

impl Expr {
    pub fn span(&self) -> Span {
        match self {
            Expr::Ident(ident) => ident.span,
            Expr::StringLit { span, .. } => *span,
            Expr::IntLit { span, .. } => *span,
            Expr::FloatLit { span, .. } => *span,
            Expr::Constructor { span, .. } => *span,
            Expr::MethodCall { span, .. } => *span,
            Expr::Match { span, .. } => *span,
            Expr::Try { span, .. } => *span,
            Expr::Lambda { span, .. } => *span,
            Expr::ProductValue { span, .. } => *span,
            Expr::FieldAccess { span, .. } => *span,
            Expr::JsonLit { span, .. } => *span,
            Expr::HtmlLit { span, .. } => *span,
            Expr::FormatLit { span, .. } => *span,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MatchArm {
    pub param_ty: TypeExpr, // variant type, e.g. Err<String>, Ok<Int>, Branch, Leaf
    /// The literals of a literal-pattern arm (`* "/notes" { … }`,
    /// `* 404 + 410 { … }`) dispatching on a `String` / `Int`
    /// scrutinee: the arm matches any of them. When non-empty,
    /// `param_ty` holds the scrutinee's primitive type name (`String` /
    /// `Int`) so type-shaped consumers stay well-formed. An arm with
    /// none in a literal dispatch is the mandatory catch-all.
    pub literals: Vec<ArmLiteral>,
    pub return_ty: TypeExpr, // arm return type (same across all arms)
    pub body: Block,
    pub span: Span,
}

impl MatchArm {
    /// Literal arms come first, the arm for any other value last, and the
    /// arms of a union in the order of its cases.
    pub fn rank(&self) -> (bool, String) {
        match self.literals.is_empty() {
            true => {
                let case = type_expr_canonical(&self.param_ty);
                (true, plain_name(&case).to_string())
            }
            false => (false, String::new()),
        }
    }
}

/// A literal pattern in a dispatch arm. Equality-dispatch is limited to
/// the two primitive kinds with unambiguous literal syntax.
#[derive(Debug, Clone, PartialEq)]
pub enum ArmLiteral {
    Int(i64),
    Str(String),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ident {
    pub name: String,
    pub span: Span,
}

/// Which WASI world's primary export shape a function's return type
/// matches, if any. Used by both the parser (to suppress receiver
/// extraction for entry-shaped functions) and the checker (for the
/// entry-detection rule documented in the entry-point rule (docs/src/spec/passages.md)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryWorld {
    /// `wasi:cli/command`, exporting `wasi:cli/run.run`.
    Cli,
    /// `wasi:http/service`, exporting `wasi:http/handler.handle`.
    Http,
}

/// Returns the WASI world whose primary export shape this return type
/// matches, or `None` if it's not a world-shape type.
///
/// Shape registry (matches the table in the language spec (docs/src/spec/)):
///
/// | Return type                                        | World |
/// |----------------------------------------------------|-------|
/// | `Run`, `Unit`                                  | Cli   |
/// | `Response` (and `Result<Response, _>`)             | Http  |
///
/// `Run` (`= Result<Unit, String>`, from `canon`) is the CLI world
/// type, matching the ABI: `wasi:cli/run.run` takes nothing (the
/// entry's inputs are capabilities, zero-width: `Environment -> Args`
/// reads argv) and returns a `result` (an exact code is `Exit ->
/// Exited(n)`).
/// `Unit` stays accepted so the `canon test`-synthesized entry still
/// classifies.
pub fn entry_world_of(ty: &TypeExpr) -> Option<EntryWorld> {
    match ty {
        TypeExpr::Named { name, generics, .. } if generics.is_empty() => match name.as_str() {
            "Run" | "Unit" => Some(EntryWorld::Cli),
            "Response" => Some(EntryWorld::Http),
            _ => None,
        },
        TypeExpr::Named { name, generics, .. } if name == "Result" && !generics.is_empty() => {
            (entry_world_of(&generics[0]) == Some(EntryWorld::Http)).then_some(EntryWorld::Http)
        }
        _ => None,
    }
}

/// Whether `f`, one of `items`, is where `world` comes in: a file that
/// declares a type of that name gives its own.
pub fn is_entry(f: &FunctionDef, items: &[Item], world: EntryWorld) -> bool {
    let is_own = |item: &Item| {
        matches!(item, Item::TypeDef(t)
            if t.name.name == f.name.name && t.span.file == f.span.file)
    };
    f.extern_wasm.is_none()
        && entry_world_of(&f.return_ty) == Some(world)
        && !items.iter().any(is_own)
}

/// A test is a result newtype of `TestResult` (`SumIsThree = TestResult`)…
pub fn is_test_newtype(t: &TypeDef) -> bool {
    t.generic_params.is_empty()
        && matches!(
            &t.body,
            TypeExpr::Named { name, generics, .. } if name == "TestResult" && generics.is_empty()
        )
}

/// …and what gives it takes capabilities only.
pub fn is_test_constructor(
    f: &FunctionDef,
    test_types: &HashSet<String>,
    capabilities: &HashSet<String>,
) -> bool {
    test_types.contains(&f.name.name)
        && f.params
            .iter()
            .all(|ty| ty.simple_name().is_some_and(|n| capabilities.contains(n)))
}

/// A **message** is the one input a command takes beside the value it
/// gives back: `Insert & Map -> Map` applies an `Insert` to a `Map`.
/// `None` for a passage that gives back neither of two inputs.
pub fn message(f: &FunctionDef) -> Option<&TypeExpr> {
    let given = constructed_type_expr(&f.return_ty).map(type_expr_canonical);
    let [a, b] = &f.params[..] else { return None };
    let is_given = |ty: &TypeExpr| Some(type_expr_canonical(ty)) == given;
    match (is_given(a), is_given(b)) {
        (true, false) => Some(b),
        (false, true) => Some(a),
        _ => None,
    }
}

/// Whether `items` make a web app (docs/src/reference/web-target.md), by
/// the shape of three passages: `Model -> Html`, `Nothing -> Init` where
/// `Init` is the model by another name, and `Message & Model -> Model`, the
/// message being the one the host delivers.
pub fn is_page(items: &[Item]) -> bool {
    has_triple(items, |message| matches!(message, "Msg" | "Json"))
}

/// Whether `items` hold a web app's triple, its update taking any
/// message: a package's entry scan sees its own files only, and the
/// message may be a dependency's type (`Frame`).
pub fn has_web_triple(items: &[Item]) -> bool {
    has_triple(items, |message| message != "Html" && !is_primitive(message))
}

/// A type that is no model.
fn is_primitive(name: &str) -> bool {
    matches!(name, "Bool" | "Byte" | "Float" | "Int" | "String" | "Unit")
}

fn has_triple(items: &[Item], accepts: impl Fn(&str) -> bool) -> bool {
    let mut alias: HashMap<&str, &str> = HashMap::new();
    let mut passages = Vec::new();
    for item in items {
        match item {
            Item::TypeDef(t) => {
                alias.extend(t.body.simple_name().map(|name| (&t.name.name[..], name)))
            }
            Item::Function(f) if f.extern_wasm.is_none() => passages.push(f),
            Item::Function(_) => {}
        }
    }
    let gives = |f: &FunctionDef, model: &str| {
        let first = f.return_ty.simple_name();
        std::iter::successors(first, |name| alias.get(name).copied())
            .take(24)
            .any(|name| name == model)
    };
    // A package may give a page of something else (`Markdown -> Html`): the
    // model is the one that something starts and something updates.
    let models = passages.iter().filter_map(|f| match &f.params[..] {
        [from] if f.return_ty.simple_name() == Some("Html") => from.simple_name(),
        _ => None,
    });
    let is_run = |model: &&str| {
        let given = || passages.iter().copied().filter(|f| gives(f, model));
        let is_update = |f: &&FunctionDef| {
            f.name.name == *model
                && message(f)
                    .and_then(|m| m.simple_name())
                    .is_some_and(&accepts)
        };
        !is_primitive(model)
            && *model != "Html"
            && given().filter(|f| f.params.is_empty()).count() == 1
            && given().filter(is_update).count() == 1
    };
    models.filter(is_run).count() == 1
}

/// Canonical spelling of a type expression, ignoring spans — the
/// language's type-equality story is *syntactic* (alphabetical order
/// gives every type exactly one spelling), so two definitions are the
/// same type iff their canonical spellings match. Used to merge
/// structurally identical duplicate type definitions across files
/// (`Length = Int` declared by both map.can and set.can is one type,
/// not a clash — the language spec, § Types and Functions).
pub fn type_expr_canonical(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Named { name, generics, .. } => {
            if generics.is_empty() {
                name.clone()
            } else {
                let gs: Vec<String> = generics.iter().map(type_expr_canonical).collect();
                format!("{}<{}>", name, gs.join(", "))
            }
        }
        TypeExpr::Union { variants, .. } => {
            let vs: Vec<String> = variants.iter().map(type_expr_canonical).collect();
            vs.join(" + ")
        }
        TypeExpr::Product { fields, .. } => {
            let fs: Vec<String> = fields.iter().map(type_expr_canonical).collect();
            fs.join(" * ")
        }
        TypeExpr::Repeat { ty, count, .. } => format!("{}^{}", type_expr_canonical(ty), count),
        TypeExpr::Function {
            generic_params,
            params,
            return_ty,
            ..
        } => {
            let gs = if generic_params.is_empty() {
                String::new()
            } else {
                let names: Vec<String> =
                    generic_params.iter().map(|g| g.name.name.clone()).collect();
                format!("<{}>", names.join(", "))
            };
            let ps: Vec<String> = params.iter().map(type_expr_canonical).collect();
            format!(
                "{}({}) -> {}",
                gs,
                ps.join(" * "),
                type_expr_canonical(return_ty)
            )
        }
    }
}

/// Substitute type parameters by name throughout a type expression.
/// `Named` references with no arguments are replaced by their mapped
/// expression; arguments substitute recursively (`T<X>` is a checker
/// error, so an applied head is never itself a parameter). A nested
/// function type's own generic parameters shadow the mapping.
pub fn substitute_type_params(
    ty: &TypeExpr,
    map: &std::collections::HashMap<String, TypeExpr>,
) -> TypeExpr {
    match ty {
        TypeExpr::Named {
            name,
            generics,
            span,
        } => {
            if generics.is_empty() {
                if let Some(replacement) = map.get(name) {
                    return replacement.clone();
                }
                ty.clone()
            } else {
                TypeExpr::Named {
                    name: name.clone(),
                    generics: generics
                        .iter()
                        .map(|g| substitute_type_params(g, map))
                        .collect(),
                    span: *span,
                }
            }
        }
        TypeExpr::Union { variants, span } => TypeExpr::Union {
            variants: variants
                .iter()
                .map(|v| substitute_type_params(v, map))
                .collect(),
            span: *span,
        },
        TypeExpr::Product { fields, span } => TypeExpr::Product {
            fields: fields
                .iter()
                .map(|f| substitute_type_params(f, map))
                .collect(),
            span: *span,
        },
        TypeExpr::Repeat { ty, count, span } => TypeExpr::Repeat {
            ty: Box::new(substitute_type_params(ty, map)),
            count: *count,
            span: *span,
        },
        TypeExpr::Function {
            generic_params,
            params,
            return_ty,
            span,
        } => {
            // The nested function type's own binders shadow the map;
            // clone it only when there is something to shadow.
            let narrowed;
            let inner = if generic_params.is_empty() {
                map
            } else {
                let mut m = map.clone();
                for g in generic_params {
                    m.remove(&g.name.name);
                }
                narrowed = m;
                &narrowed
            };
            TypeExpr::Function {
                generic_params: generic_params.clone(),
                params: params
                    .iter()
                    .map(|p| substitute_type_params(p, inner))
                    .collect(),
                return_ty: Box::new(substitute_type_params(return_ty, inner)),
                span: *span,
            }
        }
    }
}

/// The operations the compiler owns.
const BUILTINS: &[&str] = &[
    "Append",
    "At",
    "BitAnd",
    "BitOr",
    "BitXor",
    "ByteAt",
    "Difference",
    "Eprint",
    "Eq",
    "First",
    "Folded",
    "Joined",
    "Length",
    "Lt",
    "Mapped",
    "Print",
    "Product",
    "Quotient",
    "Remainder",
    "ShiftedLeft",
    "ShiftedRight",
    "Skip",
    "Substring",
    "Sum",
    "Take",
    "Unfolded",
];

/// The name the tree gives the function written `take`.
pub fn capitalised(name: &str) -> String {
    let mut chars = name.chars();
    let first = chars.next().into_iter().flat_map(char::to_uppercase);
    first.chain(chars).collect()
}

/// The spelling of the function the tree names `Take`.
pub fn lowercased(name: &str) -> String {
    let mut chars = name.chars();
    let first = chars.next().into_iter().flat_map(char::to_lowercase);
    first.chain(chars).collect()
}

/// Whether `name` is an operation the compiler owns.
pub fn is_builtin_pipe_vocabulary(name: &str) -> bool {
    BUILTINS.contains(&name)
}

/// Every one of them.
pub fn builtin_pipe_vocabulary() -> impl Iterator<Item = &'static str> {
    BUILTINS.iter().copied()
}

/// The type a passage constructs: what it gives, past the containers
/// (`Result<Url, InvalidUrl>` constructs `Url`), its arguments kept
/// (`List<U>` for `Option<List<U>>`).
pub fn constructed_type_expr(ty: &TypeExpr) -> Option<&TypeExpr> {
    match ty {
        TypeExpr::Named { name, generics, .. }
            if matches!(name.as_str(), "Result" | "Option" | "Future") && !generics.is_empty() =>
        {
            constructed_type_expr(&generics[0])
        }
        TypeExpr::Named { .. } => Some(ty),
        _ => None,
    }
}

/// The name an equation (`expr = expected`) is declared under: no type
/// is named `=`, so it never meets a constructor. `canon test` numbers
/// each one behind it (`=7`) to call it.
pub const EQUATION: &str = "=";

/// The equation `left = right` as the declaration the passes see: `=`,
/// a nullary `Bool` whose body compares both sides (`left -> Eq(right)`).
/// Its name's span is the `=` written between them.
pub fn equation(left: Expr, right: Expr, sign: Span, span: Span) -> FunctionDef {
    FunctionDef {
        name: Ident {
            name: EQUATION.to_string(),
            span: sign,
        },
        generic_params: Vec::new(),
        params: Vec::new(),
        return_ty: TypeExpr::Named {
            name: "Bool".to_string(),
            generics: Vec::new(),
            span,
        },
        body: Block {
            exprs: vec![Expr::MethodCall {
                receiver: Box::new(left),
                method: Ident {
                    name: "Eq".to_string(),
                    span,
                },
                type_args: Vec::new(),
                args: vec![right],
                piped: true,
                span,
            }],
            span,
        },
        extern_wasm: None,
        span,
    }
}

impl FunctionDef {
    /// An equation's two sides, `left = right`.
    pub fn sides(&self) -> Option<(&Expr, &Expr)> {
        if !self.name.name.starts_with(EQUATION) {
            return None;
        }
        match self.body.exprs.as_slice() {
            [Expr::MethodCall { receiver, args, .. }] if args.len() == 1 => {
                Some((receiver, &args[0]))
            }
            [left, right] => Some((left, right)),
            _ => None,
        }
    }

    /// A law: an equation that holds for every value of the types it
    /// names. Its inputs are those types, its body both sides. It is
    /// checked and never run.
    pub fn is_law(&self) -> bool {
        self.name.name == EQUATION && self.body.exprs.len() == 2
    }
}

pub fn constructed_type_name(ty: &TypeExpr) -> Option<String> {
    match constructed_type_expr(ty)? {
        TypeExpr::Named { name, .. } => Some(name.clone()),
        _ => None,
    }
}

/// Every name of an item that has another in `map`, by that one. A
/// builtin's spelling (`-> Length` on a string) names no declaration,
/// whichever module also declares the name.
pub fn rename_item(item: &mut Item, map: &HashMap<String, String>) {
    rename_by(item, &|name, _| map.get(name).cloned());
}

/// `rename_item`, by the new name that `to` gives. One behind an arrow or
/// a part is asked for with the file that says what it is.
pub fn rename_by(item: &mut Item, to: &dyn Fn(&str, Option<u32>) -> Option<String>) {
    names_in(item, &mut |name, place| {
        let of = match place {
            Place::Arrow(_) if is_builtin_pipe_vocabulary(name) => return,
            Place::Arrow(file) | Place::Part(file) => Some(file),
            Place::Plain => None,
        };
        if let Some(to) = to(name, of) {
            *name = to;
        }
    });
}

/// What a passage is given, each value on its own.
pub fn inputs(f: &FunctionDef) -> Vec<TypeExpr> {
    let each = |ty: &TypeExpr| match ty {
        TypeExpr::Repeat { ty, count, .. } => vec![(**ty).clone(); *count as usize],
        ty => vec![ty.clone()],
    };
    f.params.iter().flat_map(each).collect()
}

/// The expressions `e` is directly made of.
pub fn within(e: &mut Expr) -> Vec<&mut Expr> {
    match e {
        Expr::Constructor { args, .. } | Expr::ProductValue { fields: args, .. } => {
            args.iter_mut().collect()
        }
        Expr::MethodCall { receiver, args, .. } => {
            [&mut **receiver].into_iter().chain(args).collect()
        }
        Expr::Try { inner, .. }
        | Expr::FieldAccess {
            receiver: inner, ..
        } => vec![inner],
        Expr::Match {
            scrutinee, arms, ..
        } => {
            let bodies = arms.iter_mut().flat_map(|arm| &mut arm.body.exprs);
            [&mut **scrutinee].into_iter().chain(bodies).collect()
        }
        Expr::Lambda { body, .. } => body.exprs.iter_mut().collect(),
        Expr::JsonLit { parts, .. }
        | Expr::HtmlLit { parts, .. }
        | Expr::FormatLit { parts, .. } => {
            let holes = parts.iter_mut().filter_map(|part| match part {
                LitPart::Interp(e) => Some(&mut **e),
                LitPart::Static(_) => None,
            });
            holes.collect()
        }
        Expr::Ident(_) | Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {
            vec![]
        }
    }
}

/// Whether `test` holds of `e` or of an expression in it.
pub fn any_within(e: &Expr, test: &mut dyn FnMut(&Expr) -> bool) -> bool {
    fn any(e: &mut Expr, test: &mut dyn FnMut(&Expr) -> bool) -> bool {
        test(e) || within(e).into_iter().any(|e| any(e, test))
    }
    any(&mut e.clone(), test)
}

/// Hands `see` every name `item` declares or uses. One behind an arrow or
/// a part is asked for with the file that says what it is.
pub fn each_name(item: &mut Item, see: &mut dyn FnMut(&mut String, Option<u32>)) {
    names_in(item, &mut |name, place| match place {
        Place::Arrow(file) | Place::Part(file) => see(name, Some(file)),
        Place::Plain => see(name, None),
    });
}

/// Where a name stands: behind an arrow or as the part asked of a value,
/// each with the file that says what it is, or anywhere else.
enum Place {
    Arrow(u32),
    Part(u32),
    Plain,
}

/// Hands `see` every name of `item`, and where it stands.
fn names_in(item: &mut Item, see: &mut dyn FnMut(&mut String, Place)) {
    match item {
        Item::TypeDef(td) => {
            see(&mut td.name.name, Place::Plain);
            names_in_ty(&mut td.body, see);
        }
        Item::Function(f) => {
            see(&mut f.name.name, Place::Plain);
            for bound in f.generic_params.iter_mut().flat_map(|g| &mut g.bound) {
                names_in_ty(bound, see);
            }
            for p in &mut f.params {
                names_in_ty(p, see);
            }
            names_in_ty(&mut f.return_ty, see);
            for e in &mut f.body.exprs {
                names_in_expr(e, see);
            }
        }
    }
}

fn names_in_ty(ty: &mut TypeExpr, see: &mut dyn FnMut(&mut String, Place)) {
    match ty {
        TypeExpr::Named { name, generics, .. } => {
            see(name, Place::Plain);
            for g in generics {
                names_in_ty(g, see);
            }
        }
        TypeExpr::Union { variants: tys, .. } | TypeExpr::Product { fields: tys, .. } => {
            for t in tys {
                names_in_ty(t, see);
            }
        }
        TypeExpr::Repeat { ty, .. } => names_in_ty(ty, see),
        TypeExpr::Function {
            params, return_ty, ..
        } => {
            for p in params {
                names_in_ty(p, see);
            }
            names_in_ty(return_ty, see);
        }
    }
}

fn names_in_expr(expr: &mut Expr, see: &mut dyn FnMut(&mut String, Place)) {
    match expr {
        Expr::Ident(id) => see(&mut id.name, Place::Plain),
        Expr::Constructor {
            name, type_args, ..
        } => {
            see(&mut name.name, Place::Plain);
            type_args.iter_mut().for_each(|t| names_in_ty(t, see));
        }
        Expr::MethodCall {
            method, type_args, ..
        } => {
            see(&mut method.name, Place::Arrow(method.span.file));
            type_args.iter_mut().for_each(|t| names_in_ty(t, see));
        }
        Expr::Match { arms, .. } => {
            for arm in arms {
                names_in_ty(&mut arm.param_ty, see);
                names_in_ty(&mut arm.return_ty, see);
            }
        }
        Expr::Lambda {
            params, return_ty, ..
        } => {
            for p in params {
                names_in_ty(p, see);
            }
            names_in_ty(return_ty, see);
        }
        Expr::FieldAccess { field, .. } => {
            see(&mut field.name, Place::Part(field.span.file));
        }
        _ => {}
    }
    for e in within(expr) {
        names_in_expr(e, see);
    }
}

/// Whether `name` is a type name: PascalCase, or the internal spelling
/// the loader gives a contested declaration (`canon.time.Now` — its
/// package and module, each with a dot, then the type). A name that is
/// neither is a camelCase FFI alias.
pub fn is_type_name(name: &str) -> bool {
    name.rsplit('.')
        .next()
        .and_then(|last| last.chars().next())
        .is_some_and(char::is_uppercase)
}

/// `text` with the loader's leading qualifier removed: the key
/// everything alphabetical sorts by, so `canon.Key` takes `Key`'s
/// place. Accepts a rendered expression as well as a name
/// (`canon.Key("a")`).
pub fn plain_name(text: &str) -> &str {
    let mut rest = text;
    while let Some((segment, tail)) = rest.split_once('.') {
        let is_module = segment
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase())
            && segment
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'));
        if !is_module {
            return text;
        }
        if tail.chars().next().is_some_and(char::is_uppercase) {
            return tail;
        }
        rest = tail;
    }
    text
}

/// Sentinel type name the parser records for a dispatch arm written
/// without `=> Type`. An arm may elide its type exactly where context
/// supplies it — the dispatch is the return value of the enclosing
/// declaration (transitively: the last expression of a function, lambda,
/// or arm body) — and `propagate_elided_arm_types` fills the sentinel
/// with that context type. A sentinel nothing resolves is a checker
/// error, never a codegen input.
pub const ELIDED_RETURN: &str = "<elided>";

pub fn elided_return_ty(span: Span) -> TypeExpr {
    TypeExpr::Named {
        name: ELIDED_RETURN.to_string(),
        generics: Vec::new(),
        span,
    }
}

pub fn is_elided_return_ty(ty: &TypeExpr) -> bool {
    matches!(ty, TypeExpr::Named { name, .. } if name == ELIDED_RETURN)
}

/// Give each arm whose type is left out the type of its context, so
/// everything downstream of the parser sees fully-typed arms.
pub fn propagate_elided_arm_types(module: &mut Module) {
    for item in &mut module.items {
        if let Item::Function(func) = item {
            let expected = func.return_ty.clone();
            arm_ty_block(&mut func.body, Some(&expected));
        }
    }
}

fn arm_ty_block(block: &mut Block, expected: Option<&TypeExpr>) {
    let n = block.exprs.len();
    for (i, expr) in block.exprs.iter_mut().enumerate() {
        let exp = if i + 1 == n { expected } else { None };
        arm_ty_expr(expr, exp);
    }
}

fn arm_ty_expr(expr: &mut Expr, expected: Option<&TypeExpr>) {
    match expr {
        Expr::Match {
            scrutinee, arms, ..
        } => {
            arm_ty_expr(scrutinee, None);
            for arm in arms {
                if is_elided_return_ty(&arm.return_ty) {
                    if let Some(t) = expected {
                        arm.return_ty = t.clone();
                    }
                }
                let known = Some(&arm.return_ty).filter(|ty| !is_elided_return_ty(ty));
                arm_ty_block(&mut arm.body, known);
            }
        }
        Expr::Lambda {
            return_ty, body, ..
        } => {
            let t = return_ty.clone();
            arm_ty_block(body, Some(&t));
        }
        Expr::MethodCall { receiver, args, .. } => {
            arm_ty_expr(receiver, None);
            for a in args {
                arm_ty_expr(a, None);
            }
        }
        Expr::Constructor { args, .. } => {
            for a in args {
                arm_ty_expr(a, None);
            }
        }
        Expr::Try { inner, .. } => {
            arm_ty_expr(inner, None);
        }
        Expr::FieldAccess { receiver, .. } => {
            arm_ty_expr(receiver, None);
        }
        Expr::ProductValue { fields, .. } => {
            for f in fields {
                arm_ty_expr(f, None);
            }
        }
        Expr::JsonLit { parts, .. }
        | Expr::HtmlLit { parts, .. }
        | Expr::FormatLit { parts, .. } => {
            for p in parts {
                if let LitPart::Interp(e) = p {
                    arm_ty_expr(e, None);
                }
            }
        }
        Expr::Ident(_) | Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {}
    }
}
