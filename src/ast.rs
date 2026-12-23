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

#[derive(Debug, Clone)]
pub enum Item {
    Function(FunctionDef),
    TypeDef(TypeDef),
}

#[derive(Debug, Clone)]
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

#[derive(Debug, Clone)]
pub struct GenericParam {
    pub name: Ident,
    pub bound: Option<TypeExpr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct FunctionDef {
    pub receiver: Option<Ident>,
    pub name: Ident,
    pub generic_params: Vec<GenericParam>,
    pub params: Vec<Param>,
    pub return_ty: TypeExpr,
    pub body: Block,
    pub extern_wasm: Option<ExternWasm>,
    /// Declared in the anonymous-arrow form `(A) => B { … }`
    /// (the language spec, § Types and Functions): the constructor of its output type, with
    /// `name` synthesized from the constructed type. The flag exists so
    /// the formatter round-trips the arrow form instead of inventing a
    /// `B = ` prefix.
    pub anonymous: bool,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ExternWasm {
    /// WASI import path, e.g. `"wasi:filesystem/types@0.3.3#read-via-stream"`
    pub path: String,
    pub is_async: bool,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub ty: TypeExpr,
    pub span: Span,
}

#[derive(Debug, Clone)]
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

#[derive(Debug, Clone)]
pub struct Block {
    pub exprs: Vec<Expr>,
    pub span: Span,
}

/// One piece of a JSON literal expression — see `Expr::JsonLit`.
#[derive(Debug, Clone)]
pub enum JsonLitPart {
    /// A pre-encoded chunk of JSON text (e.g. `{"k":` or `,"k2":"hi"}`).
    /// Inlined verbatim into the output.
    Static(String),
    /// An interpolated Canon expression. Its runtime value is converted
    /// to JSON via `-> Encoded` and concatenated into the surrounding
    /// JSON text.
    Interp(Box<Expr>),
}

/// One piece of a backtick format-string expression — see
/// `Expr::FormatLit`.
#[derive(Debug, Clone)]
pub enum FormatLitPart {
    /// A raw chunk of the string text (escapes and `{{` / `}}` already
    /// resolved by the scanner). Inlined verbatim into the output.
    Static(String),
    /// An interpolated Canon expression (`{expr}` in the literal). Its
    /// runtime value is converted to `String` via `-> String` and
    /// concatenated into the surrounding text.
    Interp(Box<Expr>),
}

/// One piece of an HTML literal expression — see `Expr::HtmlLit`.
#[derive(Debug, Clone)]
pub enum HtmlLitPart {
    /// A raw chunk of HTML text (e.g. `<div>` or `</li></ul>`).
    /// Inlined verbatim into the output.
    Static(String),
    /// An interpolated Canon expression (`{expr}` in the literal). Its
    /// runtime value is converted to HTML via `-> Escaped` — escaping
    /// for `String`/`Int`, identity for `Html` — and concatenated into
    /// the surrounding HTML text.
    Interp(Box<Expr>),
}

#[derive(Debug, Clone)]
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
        /// spelling for the formatter.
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
        /// The variants of `inner`'s union that leave the enclosing
        /// declaration, as `checker::try_plan` decided them from the
        /// types (the one variant not listed continues). Empty until
        /// that pass runs.
        exits: Vec<String>,
        /// The leaving variants whose payload a constructor carries into
        /// the return type's same-named variant (`Err<Error>` leaves
        /// `Run` as `Err<String>` through `Error => String`): each
        /// variant with the type it is constructed as. Set by the same
        /// pass as `exits`.
        converted: Vec<(String, String)>,
        span: Span,
    },
    Lambda {
        params: Vec<Param>,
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
        parts: Vec<JsonLitPart>,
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
        parts: Vec<HtmlLitPart>,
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
        parts: Vec<FormatLitPart>,
        span: Span,
    },
    /// Inserted by the checker when a `Future<T>` expression is used in a position
    /// that expects `T`. Never produced by the parser.
    Await {
        inner: Box<Expr>,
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
            Expr::Await { span, .. } => *span,
        }
    }
}

#[derive(Debug, Clone)]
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

/// A literal pattern in a dispatch arm. Equality-dispatch is limited to
/// the two primitive kinds with unambiguous literal syntax.
#[derive(Debug, Clone, PartialEq)]
pub enum ArmLiteral {
    Int(i64),
    Str(String),
}

#[derive(Debug, Clone)]
pub struct Ident {
    pub name: String,
    pub span: Span,
}

/// Which WASI world's primary export shape a function's return type
/// matches, if any. Used by both the parser (to suppress receiver
/// extraction for entry-shaped functions) and the checker (for the
/// entry-detection rule documented in the entry-point rule (docs/src/spec/functions.md)).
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

/// The Elm-architecture entry triple that makes a program a web app
/// (see the web target, docs/src/reference/web-target.md). All three are
/// anonymous, type-selected constructors — no names:
///
///   - **view** — `Model => Html`: renders the model.
///   - **init** — `Unit => Init` where `Init = Model`: the initial model.
///   - **update** — `Model * Msg => Model`: the model's command for the
///     stdlib `Msg`, the message the host delivers — or for `Json`, the
///     message as JSON (see `web_message_reader`). `Init` is a
///     model-alias marker newtype that gives `init` a constructor key of
///     its own (it would otherwise be the model's nullary constructor).
///
/// `Model` is the user's own type; `Html` / `Init` / `Msg` are the
/// distinguishing types. `WebEntry` carries the lookup key of each so
/// codegen resolves them without re-scanning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebEntry {
    /// The model type name — `view`'s receiver as written in source.
    pub model: String,
    /// `func_table` keys `(receiver, name)` for `init` and `view`.
    pub init: (Option<String>, String),
    /// The model's message type: `update` is the command `Model * Msg =>
    /// Model`, keyed `(model, message)` in codegen's command table.
    pub update: String,
    pub view: (Option<String>, String),
}

/// A test is a result newtype of `TestResult` (`SumIsThree = TestResult`)…
pub fn is_test_newtype(t: &TypeDef) -> bool {
    t.generic_params.is_empty()
        && matches!(
            &t.body,
            TypeExpr::Named { name, generics, .. } if name == "TestResult" && generics.is_empty()
        )
}

/// …and a test's body is the newtype's constructor from the capabilities
/// it receives (`Unit => X { … }` for a pure test, `MonotonicClock => X
/// { … }` for one that reads the clock). After `resolve_new_syntax` a
/// constructor carries its constructed type as its *receiver* and the
/// name `Self` (the lone `Unit` input is already stripped to zero
/// params), so discovery is: a `Self` constructor whose receiver is a
/// test newtype and whose inputs are all capabilities.
pub fn is_test_constructor(
    f: &FunctionDef,
    test_types: &HashSet<String>,
    capabilities: &HashSet<String>,
) -> bool {
    f.name.name == "Self"
        && f.receiver
            .as_ref()
            .is_some_and(|r| test_types.contains(&r.name))
        && f.params.iter().all(|p| {
            matches!(&p.ty, TypeExpr::Named { name, generics, .. }
                if generics.is_empty() && capabilities.contains(name))
        })
}

/// True when `items` declare at least one test: an equation, or a
/// `TestResult` pair. A test file has no entry of its own — `canon test`
/// synthesises the `main` that runs the tests — so a test *is* its entry
/// shape, and the checker accepts a file built from it the same way it
/// accepts a CLI, HTTP, or web entry.
pub fn has_test_entry(items: &[Item], capabilities: &HashSet<String>) -> bool {
    if items
        .iter()
        .any(|item| matches!(item, Item::Function(f) if f.sides().is_some()))
    {
        return true;
    }
    let test_types: HashSet<String> = items
        .iter()
        .filter_map(|item| match item {
            Item::TypeDef(t) if is_test_newtype(t) => Some(t.name.name.clone()),
            _ => None,
        })
        .collect();
    items.iter().any(
        |item| matches!(item, Item::Function(f) if is_test_constructor(f, &test_types, capabilities)),
    )
}

/// A **message** is the one input a command takes beside the value it
/// returns: `Map * Insert => Map` applies an `Insert` to a `Map`. After
/// `resolve_new_syntax` that arrow is either a `Self` constructor whose
/// two params include its own receiver, or — declared away from the
/// type's file — a receiver-extracted function named after one of its
/// two inputs. Returns `(receiver type, message type)` for either shape,
/// `None` for anything that is not an arrow returning one of two inputs.
pub fn message_shape(func: &FunctionDef) -> Option<(String, String)> {
    let is_self = func.name.name == "Self";
    let constructed = if is_self {
        func.receiver.as_ref()?.name.clone()
    } else {
        func.name.name.clone()
    };
    // Inputs as (full spelling, name): a builtin generic (`List<T>`)
    // keeps its arguments structured even once instantiated, so the
    // full spelling tells `List<Int> => List<String>` (a construction)
    // from `List<Int> => List<Int>`, and the name keys it.
    let mut components: Vec<(String, String)> = Vec::new();
    if !is_self {
        let r = func.receiver.as_ref()?.name.clone();
        components.push((r.clone(), r));
    }
    for param in &func.params {
        let TypeExpr::Named { name, .. } = &param.ty else {
            return None;
        };
        components.push((type_expr_canonical(&param.ty), name.clone()));
    }
    let full = constructed_type_expr(&func.return_ty)
        .map(type_expr_canonical)
        .unwrap_or_else(|| constructed.clone());
    let [a, b] = components.as_slice() else {
        return None;
    };
    let returned = |c: &(String, String)| c.1 == constructed && c.0 == full;
    match (returned(a), returned(b)) {
        (true, false) => Some((constructed, b.1.clone())),
        (false, true) => Some((constructed, a.1.clone())),
        _ => None,
    }
}

/// Detects the web-app entry triple among `items` by *shape*, not name.
/// The anchor is `view` — the sole `Model => Html` whose receiver is a
/// user type (excluding primitive receivers filters out stdlib `Escaped`,
/// which converts `Html`/`Int`/`String` to `Html`). From the model,
/// `init` is the unique nullary constructor whose result aliases the
/// model, and `update` the model's command for `Msg` or `Json` —
/// `Model * Msg => Model`, the message the host delivers. Returns `None`
/// unless all three resolve uniquely.
pub fn find_web_entry(items: &[Item]) -> Option<WebEntry> {
    web_entry_by(items, |message| matches!(message, "Msg" | "Json"))
}

/// The web app whose update takes a message type of its own: `Model *
/// Message => Model` with `Message` a union (`Add + Clear + Toggle`), or
/// one product when the app has one kind of message (`Model * Frame =>
/// Model`), read from the JSON the host delivers — a product under its
/// snake-case key (`{"frame":{…}}`), as it would be as a union's variant.
/// The loader writes the update the host calls, `Model * Json => Model`,
/// which reads the message and applies it, leaving the model as it was
/// when the JSON is no message.
pub fn web_message_reader(items: &[Item]) -> Option<(String, String)> {
    if find_web_entry(items).is_some() {
        return None;
    }
    let shapes: HashMap<&str, bool> = items
        .iter()
        .filter_map(|item| match item {
            Item::TypeDef(td) => match td.body {
                TypeExpr::Union { .. } => Some((td.name.name.as_str(), true)),
                TypeExpr::Product { .. } => Some((td.name.name.as_str(), false)),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let entry = web_entry_by(items, |message| shapes.contains_key(message))?;
    let (model, message) = (entry.model, entry.update);
    let read = format!(
        "{message} -> (\n        \
         * Err<MalformedJson> {{ {model} }}\n        \
         * Ok<{message}> {{ {model} -> {message}({message}) }}\n    )"
    );
    let body = match shapes[message.as_str()] {
        true => format!("Json -> {read}"),
        false => format!(
            "Json -> Field(\"{}\") -> (\n        \
             * Err<MalformedJson> {{ {model} }}\n        \
             * Ok<Field> {{ Field -> {read} }}\n    )",
            crate::derive::snake_case(&message)
        ),
    };
    let source = format!("{model} * Json => {model} {{\n    {body}\n}}\n");
    Some((model, source))
}

/// Whether `items` hold a web app's triple, its update taking any
/// message: a package's entry scan sees its own files only, and the
/// message may be a dependency's type (`Frame <- game`).
pub fn has_web_triple(items: &[Item]) -> bool {
    web_entry_by(items, |message| {
        !matches!(
            message,
            "Bool" | "Byte" | "Float" | "Html" | "Int" | "String" | "Unit"
        )
    })
    .is_some()
}

fn web_entry_by(items: &[Item], accepts: impl Fn(&str) -> bool) -> Option<WebEntry> {
    // Newtype alias map (`X = Y`) for resolving marker types to the model.
    let mut alias: HashMap<&str, &str> = HashMap::new();
    for item in items {
        if let Item::TypeDef(td) = item {
            if let TypeExpr::Named { name, generics, .. } = &td.body {
                if generics.is_empty() {
                    alias.insert(td.name.name.as_str(), name.as_str());
                }
            }
        }
    }
    let fns: Vec<&FunctionDef> = items
        .iter()
        .filter_map(|item| match item {
            Item::Function(f) if f.extern_wasm.is_none() => Some(f),
            _ => None,
        })
        .collect();

    // Primitive receivers can't be the model, so they mark stdlib
    // conversions (`Escaped`) rather than the user's `view`.
    let is_primitive = |n: &str| {
        matches!(
            n,
            "Html" | "String" | "Int" | "Float" | "Bool" | "Unit" | "Byte"
        )
    };
    // Every `_ => Html` with a non-primitive receiver is a *candidate*
    // view. There can be more than one — e.g. `markdown`'s
    // `Markdown => Html` renderer is a non-primitive `_ => Html` too — so
    // the receiver being a user type is necessary but not sufficient. The
    // real view is the candidate whose receiver is also the model of a
    // complete init/update triple; a helper like `Markdown => Html` has
    // no `Unit => Init` / `Model * Msg => Model`, so it drops out.
    let candidate_views: Vec<&&FunctionDef> = fns
        .iter()
        .filter(|f| {
            f.params.is_empty()
                && f.receiver.as_ref().is_some_and(|r| !is_primitive(&r.name))
                && matches!(&f.return_ty, TypeExpr::Named { name, generics, .. }
                            if name == "Html" && generics.is_empty())
        })
        .collect();

    // Does a named type alias-resolve to `model`?
    let aliases = |ty: &TypeExpr, model: &str| -> bool {
        let TypeExpr::Named { name, generics, .. } = ty else {
            return false;
        };
        if !generics.is_empty() {
            return false;
        }
        let mut cur = name.as_str();
        for _ in 0..24 {
            if cur == model {
                return true;
            }
            match alias.get(cur) {
                Some(next) => cur = next,
                None => return false,
            }
        }
        false
    };

    let key = |f: &FunctionDef| {
        (
            f.receiver.as_ref().map(|r| r.name.clone()),
            f.name.name.clone(),
        )
    };

    // Resolve each candidate view to a full triple; keep only those that
    // do. Exactly one complete triple makes a web app.
    let mut resolved: Vec<WebEntry> = Vec::new();
    for view in &candidate_views {
        let Some(model) = view.receiver.as_ref().map(|r| r.name.clone()) else {
            continue;
        };

        // init: nullary constructor returning a model-aliased type.
        let inits: Vec<&&FunctionDef> = fns
            .iter()
            .filter(|f| {
                f.name.name == "Self" && f.params.is_empty() && aliases(&f.return_ty, &model)
            })
            .collect();
        let [init] = inits.as_slice() else {
            continue;
        };

        // update: `Model * Msg => Model` — the model's command for
        // `Msg`, the message the host delivers (`canon/web`). The model
        // may have other commands; this is the one the host applies.
        let updates: Vec<(String, String)> = fns
            .iter()
            .filter(|f| aliases(&f.return_ty, &model))
            .filter_map(|f| message_shape(f))
            .filter(|(receiver, message)| *receiver == model && accepts(message))
            .collect();
        let [(_, msg)] = updates.as_slice() else {
            continue;
        };

        resolved.push(WebEntry {
            model,
            init: key(init),
            update: msg.clone(),
            view: key(view),
        });
    }

    match resolved.as_slice() {
        [entry] => Some(entry.clone()),
        _ => None,
    }
}

/// Extract the receiver type from the first component of a parameter list.
/// In the new syntax `name = (A * B * C) -> ...`, A is the receiver and B, C are params.
/// For a single param `name = (A) -> ...`, A is the receiver with no extra params.
/// Returns `(receiver_name, remaining_params)`.
pub fn extract_receiver_from_params(params: Vec<Param>) -> (Option<Ident>, Vec<Param>) {
    if params.is_empty() {
        return (None, params);
    }

    let mut param_iter = params.into_iter();
    let first_param = param_iter.next().unwrap();
    let remaining_original: Vec<Param> = param_iter.collect();

    match first_param.ty {
        TypeExpr::Product { fields, .. } => {
            if let Some(first_field) = fields.first() {
                let recv = match first_field {
                    TypeExpr::Named { name, span, .. } => Some(Ident {
                        name: name.clone(),
                        span: *span,
                    }),
                    _ => None,
                };
                let mut remaining: Vec<Param> = fields[1..]
                    .iter()
                    .map(|f| Param {
                        ty: f.clone(),
                        span: f.span(),
                    })
                    .collect();
                remaining.extend(remaining_original);
                (recv, remaining)
            } else {
                (None, remaining_original)
            }
        }
        TypeExpr::Named { ref name, span, .. } => {
            let recv = Some(Ident {
                name: name.clone(),
                span,
            });
            (recv, remaining_original)
        }
        _ => {
            let mut result = vec![first_param];
            result.extend(remaining_original);
            (None, result)
        }
    }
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

/// Canonical spelling of a whole type definition, declaration-side
/// parameters included. Parameter names are normalized positionally
/// (`Map<K, V> = Node<K, V>` and `Map<A, B> = Node<A, B>` spell the
/// same type; a bound stays part of the identity), so the structural
/// merge compares what the definition means, not what its binders are
/// called. A parameter-free definition spells exactly as its body,
/// keeping every existing merge unchanged.
pub fn type_def_canonical(td: &TypeDef) -> String {
    if td.generic_params.is_empty() {
        return type_expr_canonical(&td.body);
    }
    let mut map = std::collections::HashMap::new();
    let mut binders: Vec<String> = Vec::new();
    for (i, g) in td.generic_params.iter().enumerate() {
        let positional = format!("${}", i + 1);
        match &g.bound {
            Some(b) => binders.push(format!("{}: {}", positional, type_expr_canonical(b))),
            None => binders.push(positional.clone()),
        }
        map.insert(
            g.name.name.clone(),
            TypeExpr::Named {
                name: positional,
                generics: Vec::new(),
                span: g.span,
            },
        );
    }
    let body = substitute_type_params(&td.body, &map);
    format!("<{}> {}", binders.join(", "), type_expr_canonical(&body))
}

/// The PascalCase pipe/vocabulary spelling of a compiler builtin
/// method → its canonical (camelCase) implementation name. This is the
/// tree's surface for operations the compiler owns: `x -> print`,
/// `1 -> sum(2)`, `"a" -> joined("b")`, `list -> take(3)`. The alias
/// only resolves at the *builtin* layer — a user/stdlib function of the
/// same name is found first (func_table lookup precedes the builtin
/// fallback in both checker and codegen), so `map -> length` still hits
/// the stdlib `length` on `Map` while `"hi" -> length` falls through to
/// the `String` builtin. camelCase spellings keep working during
/// migration; they simply don't pass through here.
/// A pipe into a function-typed input named `name` applies it — the
/// value piped in is its first input, the arguments the rest — unless
/// an argument is a function of that type, a lambda or the input
/// itself, which hands it to a command (`list -> Keep((T) => Bool {…})`,
/// `rest -> Keep(Keep)`).
pub fn applies_function(name: &str, args: &[Expr]) -> bool {
    !args.iter().any(|a| match a {
        Expr::Ident(id) => id.name == name,
        Expr::Lambda { .. } => true,
        _ => false,
    })
}

pub fn builtin_method_alias(name: &str) -> Option<&'static str> {
    BUILTIN_ALIASES
        .iter()
        .find(|(pascal, _)| *pascal == name)
        .map(|(_, camel)| *camel)
}

/// Extern-import namespaces HTTP mode emits through its own fixed
/// import block rather than the generic extern machinery: the handler
/// intrinsics (`wasi:http/types`). Both the checker's gap rejection
/// (`checker::codegen_gap_errors`) and codegen's `WasmGen::new_http`
/// consult this one list, so the two can't drift.
pub const HTTP_WORLD_IMPORT_PREFIXES: &[&str] = &["wasi:http/types"];

/// One table, both directions: (PascalCase pipe spelling, canonical
/// camelCase implementation name) for every compiler builtin.
const BUILTIN_ALIASES: &[(&str, &str)] = &[
    // Effects
    ("Eprint", "eprint"),
    ("Print", "print"),
    // Int / Float arithmetic — result-type nouns
    ("Sum", "add"),
    ("Difference", "sub"),
    ("Product", "mul"),
    ("Quotient", "div"),
    ("Remainder", "rem"),
    // Int bits — the wasm bitwise instructions
    ("BitAnd", "bitAnd"),
    ("BitOr", "bitOr"),
    ("BitXor", "bitXor"),
    ("ShiftedLeft", "shl"),
    ("ShiftedRight", "shr"),
    // Comparison — the two base predicates (wasm numerics). The derived
    // comparisons (`Ne`/`Le`/`Gt`/`Ge`) are pure Canon in `canon`
    // (`int.can`/`float.can`/`string.can`), one dispatch over `Lt`/`Eq`.
    ("Eq", "eq"),
    ("Lt", "lt"),
    // String / List
    ("Joined", "concat"),
    ("ByteAt", "byteAt"),
    ("Length", "length"),
    ("Substring", "substring"),
    // Stream (a list maps by constructing: `List((T) => U {…})`)
    ("Mapped", "map"),
    // List
    ("Folded", "fold"),
    ("Take", "take"),
    ("Skip", "skip"),
    ("First", "first"),
    ("At", "get"),
    ("Append", "append"),
    // Stream
    ("Unfolded", "unfold"),
    // Concurrency combinators
    ("Parallel", "parallel"),
    ("Race", "race"),
];

/// The PascalCase pipe spelling `canon check --fix` emits for a builtin method
/// — the inverse direction of `builtin_method_alias`, from the same
/// table. A name with no mapping (already-PascalCase user/stdlib
/// methods, and the `String`/`Json` conversion methods) is emitted
/// unchanged.
pub fn builtin_pipe_name(name: &str) -> &str {
    BUILTIN_ALIASES
        .iter()
        .find(|(_, camel)| *camel == name)
        .map(|(pascal, _)| *pascal)
        .unwrap_or(name)
}

/// The full builtin pipe-vocabulary table — (PascalCase pipe spelling,
/// canonical camelCase implementation name) pairs. Crate-visible for
/// tooling: LSP completion offers the builtins applicable to the piped
/// value's type (gated by the checker's builtin-method table).
pub(crate) fn builtin_pipe_aliases() -> &'static [(&'static str, &'static str)] {
    BUILTIN_ALIASES
}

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

/// `message` naming each function as the source writes it: `sort`, not
/// the type `Sort` its declaration stands for.
pub fn in_lowercase(message: &str, functions: &HashSet<&str>) -> String {
    let mut out = String::new();
    for part in message.split_inclusive(|c: char| !c.is_alphanumeric()) {
        let name = part.trim_end_matches(|c: char| !c.is_alphanumeric());
        let applied = out.ends_with("-> ") || (out.ends_with('`') && part.ends_with('`'));
        if applied && functions.contains(name) {
            out.push_str(&lowercased(part));
        } else {
            out.push_str(part);
        }
    }
    out
}

/// Whether `name` is the PascalCase pipe spelling of a compiler builtin
/// (`Sum`, `Print`, `Joined`, …). Builtins are receiver-oriented machine
/// operations, not constructions — they have no prefix call form, so
/// `canon check --fix`'s literal-collapse (`"hi" -> Greeting` → `Greeting("hi")`)
/// must not touch them. The list shrinks as builtins migrate to stdlib
/// result newtypes (the minimal-primitives doctrine).
pub fn is_builtin_pipe_vocabulary(name: &str) -> bool {
    let name = capitalised(name);
    BUILTIN_ALIASES.iter().any(|(pascal, _)| *pascal == name)
}

/// Every builtin's pipe spelling (`Print`, `Sum`, …).
pub fn builtin_pipe_vocabulary() -> impl Iterator<Item = &'static str> {
    BUILTIN_ALIASES.iter().map(|(pascal, _)| *pascal)
}

/// The type an arrow *constructs*: its return type with the standard
/// containers peeled — `Result<Url, InvalidUrl>` constructs `Url`,
/// `Option<Value>` constructs `Value`, `Future<T>` constructs `T`.
/// `None` when the return type doesn't name a type (a bare function
/// type, a product, …), in which case an anonymous declaration has no
/// derivable identity and is rejected at parse time.
/// The type an arrow constructs, its arguments kept (`List<U>` for
/// `Option<List<U>>`).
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
        receiver: None,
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
        anonymous: false,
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
    match ty {
        TypeExpr::Named { name, generics, .. } => {
            if matches!(name.as_str(), "Result" | "Option" | "Future") && !generics.is_empty() {
                constructed_type_name(&generics[0])
            } else {
                Some(name.clone())
            }
        }
        _ => None,
    }
}

/// Every name of an item that has another in `map`, by that one.
pub fn rename_item(item: &mut Item, map: &std::collections::HashMap<String, String>) {
    let rename = |id: &mut Ident| {
        if let Some(to) = map.get(&id.name) {
            id.name = to.clone();
        }
    };
    match item {
        Item::TypeDef(td) => {
            rename(&mut td.name);
            rename_ty(&mut td.body, map);
        }
        Item::Function(f) => {
            if let Some(r) = &mut f.receiver {
                rename(r);
            }
            rename(&mut f.name);
            for p in &mut f.params {
                rename_ty(&mut p.ty, map);
            }
            rename_ty(&mut f.return_ty, map);
            for e in &mut f.body.exprs {
                rename_expr(e, map);
            }
        }
    }
}

fn rename_ty(ty: &mut TypeExpr, map: &std::collections::HashMap<String, String>) {
    match ty {
        TypeExpr::Named { name, generics, .. } => {
            if let Some(to) = map.get(name) {
                *name = to.clone();
            }
            for g in generics {
                rename_ty(g, map);
            }
        }
        TypeExpr::Union { variants: tys, .. } | TypeExpr::Product { fields: tys, .. } => {
            for t in tys {
                rename_ty(t, map);
            }
        }
        TypeExpr::Repeat { ty, .. } => rename_ty(ty, map),
        TypeExpr::Function {
            params, return_ty, ..
        } => {
            for p in params {
                rename_ty(p, map);
            }
            rename_ty(return_ty, map);
        }
    }
}

fn rename_expr(expr: &mut Expr, map: &std::collections::HashMap<String, String>) {
    let rename = |id: &mut Ident| {
        if let Some(to) = map.get(&id.name) {
            id.name = to.clone();
        }
    };
    match expr {
        Expr::Ident(id) => rename(id),
        Expr::Constructor {
            name,
            type_args,
            args,
            ..
        } => {
            rename(name);
            for t in type_args {
                rename_ty(t, map);
            }
            for a in args {
                rename_expr(a, map);
            }
        }
        Expr::MethodCall {
            receiver,
            method,
            type_args,
            args,
            ..
        } => {
            rename_expr(receiver, map);
            // A builtin's spelling (`-> Length` on a string) names no
            // declaration, whichever module also declares the name.
            if !is_builtin_pipe_vocabulary(&method.name) {
                rename(method);
            }
            for t in type_args {
                rename_ty(t, map);
            }
            for a in args {
                rename_expr(a, map);
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            rename_expr(scrutinee, map);
            for arm in arms {
                rename_ty(&mut arm.param_ty, map);
                rename_ty(&mut arm.return_ty, map);
                for e in &mut arm.body.exprs {
                    rename_expr(e, map);
                }
            }
        }
        Expr::Try { inner, .. } | Expr::Await { inner, .. } => rename_expr(inner, map),
        Expr::Lambda {
            params,
            return_ty,
            body,
            ..
        } => {
            for p in params {
                rename_ty(&mut p.ty, map);
            }
            rename_ty(return_ty, map);
            for e in &mut body.exprs {
                rename_expr(e, map);
            }
        }
        Expr::ProductValue { fields, .. } => {
            for f in fields {
                rename_expr(f, map);
            }
        }
        Expr::FieldAccess {
            receiver, field, ..
        } => {
            rename_expr(receiver, map);
            rename(field);
        }
        Expr::JsonLit { parts, .. } => {
            for p in parts {
                if let JsonLitPart::Interp(e) = p {
                    rename_expr(e, map);
                }
            }
        }
        Expr::HtmlLit { parts, .. } => {
            for p in parts {
                if let HtmlLitPart::Interp(e) = p {
                    rename_expr(e, map);
                }
            }
        }
        Expr::FormatLit { parts, .. } => {
            for p in parts {
                if let FormatLitPart::Interp(e) = p {
                    rename_expr(e, map);
                }
            }
        }
        Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {}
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
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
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

/// Post-parse transformation: resolve PascalCase function definitions.
/// - If the name matches a TypeDef in the same module → it's a validated constructor
///   (set receiver = type name, rename to "Self")
/// - Otherwise → it's a trait implementation
///   (extract first param as receiver)
pub fn resolve_new_syntax(module: &mut Module) {
    // `List` is the one builtin type a declaration may construct
    // (`(Each<T, U> * List<T>) => List<U>`).
    let type_names: HashSet<String> = module
        .items
        .iter()
        .filter_map(|item| {
            if let Item::TypeDef(td) = item {
                // Skip trait definitions (function types) — they're not constructible types
                if matches!(td.body, TypeExpr::Function { .. }) {
                    return None;
                }
                Some(td.name.name.clone())
            } else {
                None
            }
        })
        .chain(std::iter::once("List".to_string()))
        .collect();

    for item in &mut module.items {
        if let Item::Function(func) = item {
            // A lone `Unit` input is the nullary case: `Unit => AddForm` ≡
            // `() => AddForm`, and `Unit => Run` ≡ the entry. `Unit`
            // is the single-value type — it carries no data and is
            // auto-supplied at call sites — so strip it to zero params and
            // let the zero-arg-constructor machinery take over unchanged
            // (`AddForm()` still calls it, the entry still renames to
            // `main` below).
            if func.anonymous && func.params.len() == 1 {
                if let TypeExpr::Named { name, generics, .. } = &func.params[0].ty {
                    if name == "Unit" && generics.is_empty() {
                        func.params.clear();
                    }
                }
            }
            if func.receiver.is_none() && func.name.name != "main" && is_type_name(&func.name.name)
            {
                // A repetition has no first input to land on, and landing
                // on a generic one would drop its parameters: these arrows
                // join the family of the type they build wherever that
                // type is declared (`Point^2 => Eq` beside the prelude's
                // `Eq`, `<T>(Bag<T>) => Length` beside its `Length`).
                let joins = func.anonymous
                    && (!func.generic_params.is_empty()
                        || matches!(
                            func.params.first().map(|p| &p.ty),
                            Some(TypeExpr::Repeat { .. })
                        ));
                if type_names.contains(&func.name.name) || joins {
                    // Constructor (including zero-arg): set receiver to type name, rename to "Self"
                    let recv_name = func.name.name.clone();
                    let recv_span = func.name.span;
                    func.receiver = Some(Ident {
                        name: recv_name,
                        span: recv_span,
                    });
                    func.name = Ident {
                        name: "Self".to_string(),
                        span: func.name.span,
                    };
                    // A multi-input constructor parses its input product
                    // as ONE Product param (`Map * Key => Contains`).
                    // Trait impls split that product via
                    // `extract_receiver_from_params`; constructors keep
                    // no runtime receiver, so flatten it into one param
                    // per component here — downstream (wasm param
                    // lowering, local-scope registration, commutative
                    // keying) only understands `Named` params.
                    if func.params.len() == 1 {
                        if let TypeExpr::Product { fields, .. } = &func.params[0].ty {
                            func.params = fields
                                .iter()
                                .map(|f| Param {
                                    ty: f.clone(),
                                    span: f.span(),
                                })
                                .collect();
                        }
                    }
                } else if func.anonymous && entry_world_of(&func.return_ty).is_some() {
                    // An anonymous entry, selected by its world-shaped
                    // return: `Stdout * SystemClock => Run { … }` or
                    // `Environment * Request => Response { … }`. Keep it a
                    // free function (no input extracted as a receiver),
                    // one param per input: the capabilities it receives
                    // (none: `Unit => Run`, the `Unit` param was already
                    // stripped above), and the request. A CLI entry is
                    // renamed to the canonical `main` so entry selection,
                    // the ordering exemption, and codegen's `$start`
                    // inlining all recognize it.
                    if let [Param {
                        ty: TypeExpr::Product { fields, .. },
                        ..
                    }] = func.params.as_slice()
                    {
                        func.params = fields
                            .iter()
                            .map(|f| Param {
                                ty: f.clone(),
                                span: f.span(),
                            })
                            .collect();
                    }
                    if entry_world_of(&func.return_ty) == Some(EntryWorld::Cli) {
                        func.name = Ident {
                            name: "main".to_string(),
                            span: func.name.span,
                        };
                    }
                } else if !func.params.is_empty() {
                    // Trait impl: extract first component as receiver
                    let old_params = std::mem::take(&mut func.params);
                    let (receiver, new_params) = extract_receiver_from_params(old_params);
                    func.receiver = receiver;
                    func.params = new_params;
                }
            }
        }
    }

    propagate_elided_arm_types(module);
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

/// The two directions of the elided-arm-type walk. `Fill` (the loader,
/// inside `resolve_new_syntax`) replaces each sentinel in return
/// position with the context type, so everything downstream of the
/// parser sees fully-typed arms. `Strip` (the formatter) is its exact
/// inverse: an explicit annotation that merely restates the context
/// type is ceremony, so it becomes the sentinel and the emitter drops
/// it. Running Fill after Strip is the identity, which is what makes
/// the elided form canonical and the rewrite semantics-preserving.
#[derive(Clone, Copy, PartialEq)]
enum ArmTyPass {
    Fill,
    Strip,
}

pub fn propagate_elided_arm_types(module: &mut Module) {
    arm_ty_module(module, ArmTyPass::Fill);
}

pub fn strip_contextual_arm_types(module: &mut Module) {
    arm_ty_module(module, ArmTyPass::Strip);
}

fn arm_ty_module(module: &mut Module, pass: ArmTyPass) {
    for item in &mut module.items {
        if let Item::Function(func) = item {
            let expected = func.return_ty.clone();
            arm_ty_block(&mut func.body, Some(&expected), pass);
        }
    }
}

fn arm_ty_block(block: &mut Block, expected: Option<&TypeExpr>, pass: ArmTyPass) {
    let n = block.exprs.len();
    for (i, expr) in block.exprs.iter_mut().enumerate() {
        let exp = if i + 1 == n { expected } else { None };
        arm_ty_expr(expr, exp, pass);
    }
}

fn arm_ty_expr(expr: &mut Expr, expected: Option<&TypeExpr>, pass: ArmTyPass) {
    match expr {
        Expr::Match {
            scrutinee, arms, ..
        } => {
            arm_ty_expr(scrutinee, None, pass);
            for arm in arms {
                match pass {
                    ArmTyPass::Fill => {
                        if is_elided_return_ty(&arm.return_ty) {
                            if let Some(t) = expected {
                                arm.return_ty = t.clone();
                            }
                        }
                    }
                    ArmTyPass::Strip => {
                        if let Some(t) = expected {
                            if !is_elided_return_ty(&arm.return_ty)
                                && type_expr_canonical(&arm.return_ty) == type_expr_canonical(t)
                            {
                                arm.return_ty = elided_return_ty(arm.return_ty.span());
                            }
                        }
                    }
                }
                // The arm body's return position carries the arm's
                // *semantic* type: the annotation when one survives, the
                // context type when the arm is (or just became) elided.
                let semantic = if is_elided_return_ty(&arm.return_ty) {
                    expected.cloned()
                } else {
                    Some(arm.return_ty.clone())
                };
                arm_ty_block(&mut arm.body, semantic.as_ref(), pass);
            }
        }
        Expr::Lambda {
            return_ty, body, ..
        } => {
            let t = return_ty.clone();
            arm_ty_block(body, Some(&t), pass);
        }
        Expr::MethodCall { receiver, args, .. } => {
            arm_ty_expr(receiver, None, pass);
            for a in args {
                arm_ty_expr(a, None, pass);
            }
        }
        Expr::Constructor { args, .. } => {
            for a in args {
                arm_ty_expr(a, None, pass);
            }
        }
        Expr::Try { inner, .. } | Expr::Await { inner, .. } => {
            arm_ty_expr(inner, None, pass);
        }
        Expr::FieldAccess { receiver, .. } => {
            arm_ty_expr(receiver, None, pass);
        }
        Expr::ProductValue { fields, .. } => {
            for f in fields {
                arm_ty_expr(f, None, pass);
            }
        }
        Expr::JsonLit { parts, .. } => {
            for p in parts {
                if let JsonLitPart::Interp(e) = p {
                    arm_ty_expr(e, None, pass);
                }
            }
        }
        Expr::HtmlLit { parts, .. } => {
            for p in parts {
                if let HtmlLitPart::Interp(e) = p {
                    arm_ty_expr(e, None, pass);
                }
            }
        }
        Expr::FormatLit { parts, .. } => {
            for p in parts {
                if let FormatLitPart::Interp(e) = p {
                    arm_ty_expr(e, None, pass);
                }
            }
        }
        Expr::Ident(_) | Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {}
    }
}

pub(crate) fn type_name(ty: &TypeExpr) -> Option<String> {
    match ty {
        TypeExpr::Named { .. } => Some(type_expr_canonical(ty)),
        _ => None,
    }
}

/// What a body calls an input: a `List<Int>` is also a `List`.
pub(crate) fn names(ty: &TypeExpr) -> Vec<String> {
    let head = match ty {
        TypeExpr::Named { name, .. } => Some(name.clone()),
        _ => None,
    };
    type_name(ty).into_iter().chain(head).collect()
}

/// The names a dispatch arm binds: its variant and the variant's payload
/// (`Some<Player>` binds `Player`).
pub(crate) fn arm_bindings(ty: &TypeExpr, bound: &mut std::collections::HashSet<String>) {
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

/// Replaces each free read in `e` of a name in `reads` with its
/// expression.
pub(crate) fn replace_in(
    e: &mut Expr,
    reads: &std::collections::HashMap<String, Expr>,
    shadowed: &std::collections::HashSet<String>,
) {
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
