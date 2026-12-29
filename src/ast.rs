#[derive(Debug, Clone)]
pub struct Module {
    pub imports: Vec<Import>,
    pub items: Vec<Item>,
    /// The WIT the program's bindings import: the project's `wit/` over
    /// the vendored WASI. `None` is the vendored WASI alone.
    pub wit: Option<std::sync::Arc<wit_parser::Resolve>>,
}

/// `Name <- path`: the file names `Name`, declared in the module at
/// `path` — another folder of its package, or another package.
#[derive(Debug, Clone)]
pub struct Import {
    pub name: String,
    pub path: String,
}

impl Module {
    /// The module as `file` declares it.
    pub fn of(mut self, file: u32) -> Self {
        for (n, item) in self.items.iter_mut().enumerate() {
            item.come_from(Origin { file, rank: n + 1 });
        }
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Function(FunctionDef),
    TypeDef(TypeDef),
}

impl Item {
    pub fn at(&self) -> Origin {
        match self {
            Item::Function(f) => f.at,
            Item::TypeDef(t) => t.at,
        }
    }

    pub fn come_from(&mut self, origin: Origin) {
        match self {
            Item::Function(f) => f.at = origin,
            Item::TypeDef(t) => t.at = origin,
        }
    }
}

/// Which declaration of a file an item is, or comes from: a law the solver
/// states or a body it finds is of the one written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Origin {
    /// The file, by its id (`error::file_id`).
    pub file: u32,
    /// Its rank among the declarations of the file, from 1.
    pub rank: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TypeDef {
    pub name: String,
    pub generic_params: Vec<GenericParam>,
    pub body: TypeExpr,
    /// What a function gives, under the name of the function
    /// (`take<T> = Int * List<T> => List<T>`): no source writes this
    /// type, and its values are those of `body`.
    pub function: bool,
    pub at: Origin,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GenericParam {
    pub name: String,
    pub bound: Option<TypeExpr>,
}

/// A passage, its inputs one by one, under the name of the type it gives.
#[derive(Debug, Clone, PartialEq)]
pub struct FunctionDef {
    pub name: String,
    pub generic_params: Vec<GenericParam>,
    pub params: Vec<TypeExpr>,
    pub return_ty: TypeExpr,
    pub body: Vec<Expr>,
    pub at: Origin,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TypeExpr {
    Named {
        name: String,
        generics: Vec<TypeExpr>,
    },
    Union {
        variants: Vec<TypeExpr>,
    },
    Product {
        fields: Vec<TypeExpr>,
    },
    Repeat {
        ty: Box<TypeExpr>,
        count: u64,
    },
    Function {
        generic_params: Vec<GenericParam>,
        params: Vec<TypeExpr>,
        return_ty: Box<TypeExpr>,
    },
}

impl TypeExpr {
    pub fn simple_name(&self) -> Option<&str> {
        if let TypeExpr::Named { name, generics, .. } = self {
            if generics.is_empty() {
                return Some(name);
            }
        }
        None
    }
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
    Ident(String),
    StringLit {
        value: String,
    },
    IntLit {
        value: i64,
    },
    FloatLit {
        value: f64,
    },
    Constructor {
        name: String,
        /// Explicit type arguments at the call site (`Map<String, Int>()`).
        /// Empty for the ordinary un-annotated call. Only meaningful on
        /// generic type names — the checker rejects them elsewhere.
        type_args: Vec<TypeExpr>,
        args: Vec<Expr>,
    },
    MethodCall {
        receiver: Box<Expr>,
        method: String,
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
    },
    Match {
        scrutinee: Box<Expr>,
        arms: Vec<MatchArm>,
    },
    Try {
        inner: Box<Expr>,
    },
    Lambda {
        params: Vec<TypeExpr>,
        return_ty: TypeExpr,
        body: Vec<Expr>,
    },
    ProductValue {
        fields: Vec<Expr>,
    },
    FieldAccess {
        receiver: Box<Expr>,
        field: String,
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
    },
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
    /// What each case gives, when that is not what the passage does.
    pub return_ty: Option<TypeExpr>,
    pub body: Vec<Expr>,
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

/// Canonical spelling of a type expression, — the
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
                let names: Vec<String> = generic_params.iter().map(|g| g.name.clone()).collect();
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

/// Every operation the compiler owns.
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
pub fn equation(left: Expr, right: Expr) -> FunctionDef {
    FunctionDef {
        name: EQUATION.to_string(),
        generic_params: Vec::new(),
        params: Vec::new(),
        return_ty: TypeExpr::Named {
            name: "Bool".to_string(),
            generics: Vec::new(),
        },
        body: vec![Expr::MethodCall {
            receiver: Box::new(left),
            method: "Eq".to_string(),
            type_args: Vec::new(),
            args: vec![right],
            piped: true,
        }],
        at: Origin::default(),
    }
}

impl FunctionDef {
    /// An equation's two sides, `left = right`.
    pub fn sides(&self) -> Option<(&Expr, &Expr)> {
        if !self.name.starts_with(EQUATION) {
            return None;
        }
        match self.body.as_slice() {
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
        self.name == EQUATION && self.body.len() == 2
    }
}

pub fn constructed_type_name(ty: &TypeExpr) -> Option<String> {
    match constructed_type_expr(ty)? {
        TypeExpr::Named { name, .. } => Some(name.clone()),
        _ => None,
    }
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
            let bodies = arms.iter_mut().flat_map(|arm| &mut arm.body);
            [&mut **scrutinee].into_iter().chain(bodies).collect()
        }
        Expr::Lambda { body, .. } => body.iter_mut().collect(),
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

/// Hands `see` every name `item` declares or uses.
pub fn each_name(item: &mut Item, see: &mut dyn FnMut(&mut String)) {
    match item {
        Item::TypeDef(td) => {
            see(&mut td.name);
            names_in_ty(&mut td.body, see);
        }
        Item::Function(f) => {
            see(&mut f.name);
            for bound in f.generic_params.iter_mut().flat_map(|g| &mut g.bound) {
                names_in_ty(bound, see);
            }
            for p in &mut f.params {
                names_in_ty(p, see);
            }
            names_in_ty(&mut f.return_ty, see);
            for e in &mut f.body {
                names_in_expr(e, see);
            }
        }
    }
}

fn names_in_ty(ty: &mut TypeExpr, see: &mut dyn FnMut(&mut String)) {
    match ty {
        TypeExpr::Named { name, generics, .. } => {
            see(name);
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

fn names_in_expr(expr: &mut Expr, see: &mut dyn FnMut(&mut String)) {
    match expr {
        Expr::Ident(id) => see(id),
        Expr::Constructor {
            name, type_args, ..
        } => {
            see(name);
            type_args.iter_mut().for_each(|t| names_in_ty(t, see));
        }
        Expr::MethodCall {
            method, type_args, ..
        } => {
            see(method);
            type_args.iter_mut().for_each(|t| names_in_ty(t, see));
        }
        Expr::Match { arms, .. } => {
            for arm in arms {
                names_in_ty(&mut arm.param_ty, see);
                arm.return_ty.iter_mut().for_each(|ty| names_in_ty(ty, see));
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
            see(field);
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
