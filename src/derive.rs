//! Reading a type from JSON and writing it back, and showing it as text,
//! derived from its shape.
//!
//! A type's name is its JSON key, so a product, a list or a union of
//! payload-less variants already says how it reads and writes: `Message =
//! Content * StopReason` is an object with `"content"` and
//! `"stop_reason"`, `Content = List<Block>` an array, `Type = Text +
//! Thinking` the string `"text"` or `"thinking"`, and a variant carrying
//! a value an object of one key, `Toggle = Int` written `{"toggle":3}`. A key the name can't
//! spell is declared beside the type, `FooBar => JsonKey { "fooBar" }`.
//! For every such type a program reads (`json -> Message?`) or writes
//! (`message -> Encoded`, a `{"m":Message}` hole) without a `Json =>
//! Message` or `Message => Encoded` of its own, the loader writes that
//! constructor in Canon over the prelude's `Field`, `Elements`,
//! `Decoded`, `Number`, `Bool` and `Encoded`, and loads it beside the
//! type as if the type's file had declared it.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::ast::{
    constructed_type_expr, substitute_type_params, type_expr_canonical, Expr, FunctionDef, Item,
    LitPart, TypeDef, TypeExpr,
};
use crate::syntax::{written as written_name, NAMELESS};

/// One derived reader or writer: the index of the type's declaration
/// among `items`, and the Canon source of its constructors.
pub struct Derived {
    pub type_index: usize,
    pub source: String,
}

/// The readers and writers `items` need: one per type a declaration
/// `written` admits (the program's own, not the toolchain's) reads from
/// or writes to JSON, and per type such a shape reaches.
pub fn json_codecs(items: &[Item], written: impl Fn(usize) -> bool) -> Vec<Derived> {
    let defs: HashMap<&str, (usize, &TypeExpr)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| match item {
            Item::TypeDef(td) => Some((td.name.name.as_str(), (i, &td.body))),
            Item::Function(_) => None,
        })
        .collect();
    // `Key<K> = K`: a newtype of its one type parameter, read and
    // written as the type it is given (`Key<String>` as a string).
    let wrappers: BTreeSet<&str> = items
        .iter()
        .filter_map(|item| match item {
            Item::TypeDef(td) => match (td.generic_params.as_slice(), &td.body) {
                ([param], TypeExpr::Named { name, generics, .. })
                    if generics.is_empty() && *name == param.name.name =>
                {
                    Some(td.name.name.as_str())
                }
                _ => None,
            },
            Item::Function(_) => None,
        })
        .collect();
    let mut readers_declared = HashMap::new();
    let mut readers_named = BTreeSet::new();
    let mut texts_declared = BTreeSet::new();
    let mut checks = HashMap::new();
    let mut writers_declared = BTreeSet::new();
    let mut keys = HashMap::new();
    for item in items {
        let Item::Function(f) = item else { continue };
        let left = leaving(f);
        if let (Some(r), Some(_), [input]) = (&f.receiver, &left, f.params.as_slice()) {
            checks.insert((r.name.as_str(), type_expr_canonical(&input.ty)), f);
        }
        // A constructor taking one input carries it as its receiver; an
        // anonymous one returning a `Result` is named `Self` on its type.
        let (built, input) = match (&f.receiver, f.params.first().map(|p| &p.ty)) {
            (Some(r), Some(TypeExpr::Named { name, .. })) if f.name.name == "Self" => {
                (r.name.as_str(), name.as_str())
            }
            (Some(r), None) => (f.name.name.as_str(), r.name.as_str()),
            _ => continue,
        };
        match built {
            "Encoded" => {
                writers_declared.insert(input);
            }
            "JsonKey" => {
                if let [Expr::StringLit { value, .. }] = f.body.exprs.as_slice() {
                    keys.insert(input, value.clone());
                }
            }
            _ if input == "Json" => {
                readers_declared.insert(built, left.unwrap_or_default());
            }
            // A reader of its own may take a newtype of `Json` (`Trial
            // => Result<Votes, MalformedJson>`, `Trial = Json`), which a
            // part is not read from.
            _ if json_rooted(input, &defs) => {
                readers_named.insert(built);
            }
            _ if input == "String" => {
                texts_declared.insert(built);
            }
            _ => {}
        }
    }
    let shapes = Shapes {
        defs: &defs,
        keys: &keys,
        wrappers: &wrappers,
        writers_declared: &writers_declared,
        readers_declared: &readers_declared,
        texts_declared: &texts_declared,
        checks: &checks,
    };
    let mut targets = Targets::default();
    for (i, item) in items.iter().enumerate() {
        if let Item::Function(f) = item {
            if written(i) {
                for e in &f.body.exprs {
                    targets.collect(e, &shapes);
                }
            }
        }
    }
    let mut derived: BTreeMap<(&str, bool), String> = BTreeMap::new();
    let mut queue: Vec<(&str, bool)> = targets
        .read
        .iter()
        .filter(|t| shapes.reads(t) && !readers_named.contains(t.as_str()))
        .map(|t| (t.as_str(), false))
        .chain(
            targets
                .written
                .iter()
                .map(|t| shapes.under(t))
                .filter(|t| shapes.writes(t))
                .map(|t| (t, true)),
        )
        .filter_map(|(t, w)| defs.get_key_value(t).map(|(k, _)| (*k, w)))
        .collect();
    while let Some((name, writes)) = queue.pop() {
        let declared = match writes {
            true => writers_declared.contains(name),
            false => readers_declared.contains_key(name),
        };
        if declared || derived.contains_key(&(name, writes)) {
            continue;
        }
        let (source, reached) = match writes {
            true => shapes.writer(name),
            false => shapes.reader(name),
        };
        derived.insert((name, writes), source);
        queue.extend(reached.into_iter().map(|r| (r, writes)));
    }
    derived
        .into_iter()
        .map(|((name, _), source)| Derived {
            type_index: defs[name].0,
            source,
        })
        .collect()
}

/// How the value of a constructor that may refuse its input is taken out
/// of its result, the refusal leaving: `?`, after `None` is given a
/// reason. `None` for one that always builds its type.
fn leaving(f: &FunctionDef) -> Option<String> {
    match &f.return_ty {
        TypeExpr::Named { name, generics, .. } if name == "Result" && generics.len() == 2 => {
            Some("?".to_string())
        }
        TypeExpr::Named { name, generics, .. } if name == "Option" && generics.len() == 1 => {
            Some(format!(
                " -> Required(\"not a {}\")?",
                crate::ast::plain_name(&type_expr_canonical(&generics[0]))
            ))
        }
        _ => None,
    }
}

/// Whether `name` is `Json` or a newtype of it.
fn json_rooted<'a>(mut name: &'a str, defs: &HashMap<&str, (usize, &'a TypeExpr)>) -> bool {
    for _ in 0..32 {
        if name == "Json" {
            return true;
        }
        match defs.get(name).map(|(_, body)| *body) {
            Some(TypeExpr::Named {
                name: next,
                generics,
                ..
            }) if generics.is_empty() => name = next,
            _ => return false,
        }
    }
    false
}

struct Shapes<'a> {
    defs: &'a HashMap<&'a str, (usize, &'a TypeExpr)>,
    /// The keys declared with `T => JsonKey { "…" }`.
    keys: &'a HashMap<&'a str, String>,
    /// The newtypes of their one type parameter (`Key<K> = K`).
    wrappers: &'a BTreeSet<&'a str>,
    /// The types with a `T => Encoded` of their own: a part a writer
    /// pipes into it, whatever its shape.
    writers_declared: &'a BTreeSet<&'a str>,
    /// The types with a `Json => T` of their own, and how its value is
    /// taken out of its result ([`leaving`]).
    readers_declared: &'a HashMap<&'a str, String>,
    /// The types with a `String => T` of their own, which a JSON is not
    /// given to.
    texts_declared: &'a BTreeSet<&'a str>,
    /// The one-input constructors that may refuse, by the type they build
    /// and their input: a value read for the type goes through them.
    checks: &'a HashMap<(&'a str, String), &'a FunctionDef>,
}

/// How a part of a shape reads from the JSON value in hand.
enum Part<'a> {
    /// The value itself, unread (`Json` and its newtypes).
    Raw,
    /// A string, unquoted and unescaped.
    Text,
    /// A number, read as an `Int`.
    Number,
    /// `true` or `false`.
    Truth,
    /// A type with a derived reader of its own.
    Shape(&'a str),
    /// A newtype of `Option<T>`, read from the enclosing object under
    /// its own key: absent or `null` is `None`.
    Optional(&'a str),
}

impl<'a> Shapes<'a> {
    /// Whether `name` is a product, a list or a payload-less union whose
    /// every part reads.
    fn reads(&self, name: &str) -> bool {
        self.reads_within(name, false, &mut Vec::new())
    }

    /// Whether `name` writes: each part reads, or has a writer of its own.
    fn writes(&self, name: &str) -> bool {
        self.reads_within(name, true, &mut Vec::new())
    }

    /// The shape `name` is one more name of, or `name`.
    fn under<'b>(&self, mut name: &'b str) -> &'b str
    where
        'a: 'b,
    {
        while let Some((
            _,
            TypeExpr::Named {
                name: under,
                generics,
                ..
            },
        )) = self.defs.get(name)
        {
            if !generics.is_empty() || !self.defs.contains_key(under.as_str()) {
                break;
            }
            name = under;
        }
        name
    }

    fn reads_within(&self, name: &str, writing: bool, seen: &mut Vec<String>) -> bool {
        let declared = match writing {
            true => self.writers_declared.contains(name),
            false => self.readers_declared.contains_key(name),
        };
        if declared || seen.iter().any(|s| s == name) {
            return true;
        }
        seen.push(name.to_string());
        match self.defs.get(name).map(|(_, body)| *body) {
            Some(TypeExpr::Product { fields, .. }) => {
                fields.iter().all(|f| self.part_reads(f, writing, seen))
            }
            Some(TypeExpr::Named {
                name: list,
                generics,
                ..
            }) if list == "List" && generics.len() == 1 => {
                !matches!(self.part(&generics[0]), Some(Part::Optional(_)))
                    && self.part_reads(&generics[0], writing, seen)
            }
            Some(TypeExpr::Named {
                name: option,
                generics,
                ..
            }) if option == "Option" && generics.len() == 1 => {
                !matches!(self.part(&generics[0]), Some(Part::Optional(_)))
                    && self.part_reads(&generics[0], writing, seen)
            }
            // One more name of a shape.
            Some(body @ TypeExpr::Named { name: under, .. }) => {
                matches!(self.part(body), Some(Part::Shape(_) | Part::Optional(_)))
                    && self.reads_within(under, writing, seen)
            }
            Some(TypeExpr::Union { variants, .. }) => {
                variants.iter().all(|v| match self.variant(v) {
                    Some(None) => true,
                    Some(Some(payload)) => {
                        !matches!(self.part(payload), Some(Part::Optional(_)))
                            && self.part_reads(payload, writing, seen)
                    }
                    None => false,
                })
            }
            _ => false,
        }
    }

    fn part_reads(&self, ty: &TypeExpr, writing: bool, seen: &mut Vec<String>) -> bool {
        if !writing && self.checked(ty).is_some() {
            return true;
        }
        match self.part(ty) {
            Some(Part::Shape(name) | Part::Optional(name)) => {
                self.reads_within(name, writing, seen)
            }
            Some(_) => true,
            None => false,
        }
    }

    /// The part a field or element type is, following newtypes to a
    /// primitive or to a shape.
    fn part(&self, ty: &'a TypeExpr) -> Option<Part<'a>> {
        let TypeExpr::Named { name, generics, .. } = ty else {
            return None;
        };
        match generics.as_slice() {
            [] => {}
            [given] if self.wrappers.contains(name.as_str()) => return self.part(given),
            _ => return None,
        }
        let mut current: &str = name;
        for _ in 0..32 {
            match current {
                "Json" => return Some(Part::Raw),
                "String" => return Some(Part::Text),
                "Int" => return Some(Part::Number),
                "Bool" => return Some(Part::Truth),
                _ => {}
            }
            match self.defs.get(current).map(|(_, body)| *body) {
                Some(TypeExpr::Named {
                    name: next,
                    generics,
                    ..
                }) if generics.is_empty() => current = next,
                Some(TypeExpr::Named { name: option, .. }) if option == "Option" => {
                    return Some(Part::Optional(name))
                }
                Some(_) => return Some(Part::Shape(name)),
                None => return None,
            }
        }
        None
    }

    /// A union's variant: `Some(None)` when it carries nothing —
    /// declared `= Unit`, or not declared at all — and `Some(Some(v))`
    /// when it carries a value, read as a part.
    fn variant(&self, v: &'a TypeExpr) -> Option<Option<&'a TypeExpr>> {
        let TypeExpr::Named { name, generics, .. } = v else {
            return None;
        };
        if !generics.is_empty() {
            return None;
        }
        match self.defs.get(name.as_str()).map(|(_, body)| *body) {
            None => Some(None),
            Some(TypeExpr::Named { name: unit, .. }) if unit == "Unit" => Some(None),
            Some(_) => Some(Some(v)),
        }
    }

    /// The end of a reader of `name`, a list or an option, once the value
    /// it is a newtype of is built: `-> Ok`, or what a constructor from
    /// that value that may refuse answers.
    fn end(&self, name: &str) -> String {
        let Some(TypeExpr::Named { generics, .. }) = self
            .checks
            .get(&(name, type_expr_canonical(self.defs[name].1)))
            .map(|f| &f.return_ty)
        else {
            return " -> Ok".to_string();
        };
        let (left, why, held) = match generics.get(1).map(type_expr_canonical) {
            None => {
                let why = format!("MalformedJson(\"not a {}\")", crate::ast::plain_name(name));
                ("None".to_string(), why, "Some")
            }
            Some(error) => {
                let why = format!("MalformedJson(`{{{error}}}`)");
                (format!("Err<{error}>"), why, "Ok")
            }
        };
        format!(
            " -> (\n* {left} {{ {why} -> Err }}\n\
             * {held}<{name}> {{ {name} -> Ok }}\n)"
        )
    }

    /// The steps from a JSON value to a newtype of a primitive when one of
    /// them is a constructor the program declares and that may refuse: a
    /// `Json => T`, or one from a type it is a newtype of.
    fn checked(&self, ty: &TypeExpr) -> Option<String> {
        let TypeExpr::Named { name, generics, .. } = ty else {
            return None;
        };
        if let [given] = generics.as_slice() {
            let given = self.checked(given)?;
            return self
                .wrappers
                .contains(name.as_str())
                .then(|| format!("{given} -> {name}"));
        }
        if matches!(name.as_str(), "Bool" | "Int" | "Json" | "String") {
            return None;
        }
        if let Some(mark) = self.readers_declared.get(name.as_str()) {
            return Some(format!(" -> {name}{mark}"));
        }
        let mut below = Vec::new();
        let mut current = ty;
        while let TypeExpr::Named { name: at, .. } = current {
            if matches!(at.as_str(), "Bool" | "Int" | "Json" | "String") {
                break;
            }
            let Some((_, next @ TypeExpr::Named { generics, .. })) = self.defs.get(at.as_str())
            else {
                break;
            };
            if !generics.is_empty() || below.len() == 32 {
                return None;
            }
            below.push(*next);
            current = next;
        }
        let steps = |to: &TypeExpr| -> Option<String> {
            self.checked(to).or_else(|| {
                Some(match self.part(to)? {
                    Part::Raw => String::new(),
                    Part::Text => " -> Decoded?".to_string(),
                    Part::Number => " -> Number?".to_string(),
                    Part::Truth => " -> Bool?".to_string(),
                    Part::Shape(_) | Part::Optional(_) => return None,
                })
            })
        };
        for from in &below {
            let key = (name.as_str(), type_expr_canonical(from));
            if let Some(mark) = self.checks.get(&key).and_then(|f| leaving(f)) {
                return Some(format!("{} -> {name}{mark}", steps(from)?));
            }
        }
        Some(format!("{} -> {name}", self.checked(below.first()?)?))
    }

    /// The Canon source of `name`'s reader, and the shapes it reaches.
    fn reader(&self, name: &'a str) -> (String, Vec<&'a str>) {
        let mut reached = Vec::new();
        let mut naming = BTreeSet::new();
        let mut read = |ty: &'a TypeExpr, from: String| -> String {
            if let Some(steps) = self.checked(ty) {
                return format!("{from}{steps}");
            }
            let part = self.part(ty).expect("a reading shape's parts read");
            let TypeExpr::Named { name: ty_name, .. } = ty else {
                unreachable!("parts are named")
            };
            match part {
                Part::Raw if self.texts_declared.contains(ty_name.as_str()) => {
                    naming.insert(ty_name);
                    format!("{NAMELESS}(0) -> {ty_name}({from})")
                }
                Part::Raw => format!("{from} -> {ty_name}"),
                Part::Text => format!("{from} -> Decoded? -> {ty_name}"),
                Part::Number => format!("{from} -> Number? -> {ty_name}"),
                Part::Truth => format!("{from} -> Bool? -> {ty_name}"),
                Part::Shape(shape) => {
                    reached.push(shape);
                    format!("{from} -> {shape}?")
                }
                Part::Optional(shape) => {
                    reached.push(shape);
                    format!("Json -> {shape}?")
                }
            }
        };
        let source = match self.defs[name].1 {
            TypeExpr::Product { fields, .. } => {
                let parts: Vec<String> = fields
                    .iter()
                    .map(|f| {
                        let TypeExpr::Named { name: key, .. } = f else {
                            unreachable!("parts are named")
                        };
                        read(
                            f,
                            format!("Json -> Field(\"{}\")?", escaped(&self.key(key))),
                        )
                    })
                    .collect();
                format!(
                    "Json => Result<{name}, MalformedJson> {{\n    {name}({}) -> Ok\n}}\n",
                    parts.join(" * ")
                )
            }
            TypeExpr::Named {
                name: option,
                generics,
                ..
            } if option == "Option" => {
                let value = read(&generics[0], "Field".to_string());
                let end = match self.end(name) {
                    end if end == " -> Ok" => end,
                    end => format!(" -> {name}{end}"),
                };
                format!(
                    "Json => Result<{name}, MalformedJson> {{\n    \
                     Json -> Field(\"{}\") -> (\n        \
                     * Err<MalformedJson> {{ None(){end} }}\n        \
                     * Ok<Field> {{\n            Field -> Eq(\"null\") -> (\n                \
                     * False {{ {value} -> Some{end} }}\n                \
                     * True {{ None(){end} }}\n            )\n        }}\n    )\n}}\n",
                    escaped(&self.key(name))
                )
            }
            body @ TypeExpr::Named { generics, .. } if generics.is_empty() => {
                let value = read(body, "Json".to_string());
                let end = self.end(name);
                format!(
                    "Json => Result<{name}, MalformedJson> {{\n    {value} -> {name}{end}\n}}\n"
                )
            }
            TypeExpr::Named { generics, .. } => {
                let element = read(&generics[0], "Json".to_string());
                // A constructor that may refuse the list is given the whole
                // of it, gathered as a list of a name of its own.
                let end = self.end(name);
                let mut each = name.to_string();
                let (mut gathered, mut whole) = (String::new(), String::new());
                if end != " -> Ok" {
                    each = format!("{}Elements", crate::ast::plain_name(name));
                    while self.defs.contains_key(each.as_str()) {
                        each.push('s');
                    }
                    let list = type_expr_canonical(self.defs[name].1);
                    gathered = format!("{each} = {list}\n\n");
                    whole = format!("? -> {name}{end}");
                }
                format!(
                    "{gathered}Json => Result<{name}, MalformedJson> {{\n    \
                     Json -> Elements? -> Reverse -> Elements -> {each}{whole}\n}}\n\n\
                     Elements => Result<{each}, MalformedJson> {{\n    \
                     Elements -> First -> (\n        \
                     * None {{ List() -> {each} -> Ok }}\n        \
                     * Some<Json> {{ Elements -> Skip(1) -> Elements -> {each}? \
                     -> Append({element}) -> {each} -> Ok }}\n    )\n}}\n"
                )
            }
            TypeExpr::Union { variants, .. } => {
                let named = |v: &'a TypeExpr| match v {
                    TypeExpr::Named { name, .. } => name.as_str(),
                    _ => unreachable!("variants are named"),
                };
                let empty: Vec<&str> = variants
                    .iter()
                    .filter(|v| matches!(self.variant(v), Some(None)))
                    .map(named)
                    .collect();
                // A variant carrying a value is an object of one key: each
                // is tried in turn, and a value that is none of them is the
                // string of a variant carrying nothing.
                let none = format!("MalformedJson(`no {name} is {{Json}}`) -> Err");
                let unread = match empty.as_slice() {
                    [] => none,
                    _ => {
                        let arms: String = empty
                            .iter()
                            .map(|v| {
                                format!(
                                    "* \"{}\" {{ {v}() -> {name} -> Ok }}\n",
                                    escaped(&self.key(v))
                                )
                            })
                            .collect();
                        format!(
                            "Json -> Decoded -> (\n* Err<MalformedJson> {{ {none} }}\n\
                             * Ok<Decoded> {{\nDecoded -> (\n{arms}* String {{ {none} }}\n)\n}}\n)"
                        )
                    }
                };
                let body = variants
                    .iter()
                    .filter(|v| !matches!(self.variant(v), Some(None)))
                    .rev()
                    .fold(unread, |rest, v| {
                        let value = read(v, "Field".to_string());
                        format!(
                            "Json -> Field(\"{}\") -> (\n* Err<MalformedJson> {{\n{rest}\n}}\n\
                             * Ok<Field> {{ {value} -> {name} -> Ok }}\n)",
                            escaped(&self.key(named(v)))
                        )
                    });
                format!("Json => Result<{name}, MalformedJson> {{\n{body}\n}}\n")
            }
            _ => unreachable!("only reading shapes get a reader"),
        };
        let named = naming.into_iter().map(|name| {
            format!("\n{NAMELESS} = Int\n\n{NAMELESS} * Json => {name} {{\n    Json\n}}\n")
        });
        (source + &named.collect::<String>(), reached)
    }
}

/// A type's JSON key spelled by its name: snake case (`StopReason` →
/// `stop_reason`).
pub(crate) fn snake_case(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in crate::ast::plain_name(name).chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// `text` inside a string literal, Canon's or JSON's.
fn escaped(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

impl<'a> Shapes<'a> {
    /// A type's JSON key: the one its `JsonKey` declares, or its name in
    /// snake case.
    fn key(&self, name: &str) -> String {
        self.keys
            .get(name)
            .cloned()
            .unwrap_or_else(|| snake_case(name))
    }

    /// The type a value's spelling names: a parameter or arm binding, a
    /// field, one of two inputs of a type (`Point.1`), or the type a pipe
    /// constructs.
    fn spelled(&self, expr: &'a Expr) -> Option<&'a str> {
        match expr {
            Expr::Try { inner, .. } => self.spelled(inner),
            Expr::Ident(id) => Some(&id.name),
            Expr::Constructor { name, .. } => Some(&name.name),
            Expr::FieldAccess {
                receiver, field, ..
            } if field.name.parse::<usize>().is_ok() => self.spelled(receiver),
            Expr::FieldAccess { field, .. } => Some(&field.name),
            Expr::MethodCall { method, .. } => Some(&method.name),
            _ => None,
        }
    }

    /// Whether `expr` is written as JSON: a JSON literal, or a value
    /// whose type, as its spelling names it, is `Json` or a newtype of it
    /// (`Field`, `MessageBody`).
    fn is_json(&self, expr: &'a Expr) -> bool {
        if let Expr::JsonLit { .. } = expr {
            return true;
        }
        self.spelled(expr)
            .is_some_and(|name| json_rooted(name, self.defs))
    }

    /// The Canon source of `name`'s writer, and the shapes it reaches.
    fn writer(&self, name: &'a str) -> (String, Vec<&'a str>) {
        let mut reached = Vec::new();
        let mut reach = |ty: &'a TypeExpr| {
            if let Some(Part::Shape(shape) | Part::Optional(shape)) = self.part(ty) {
                reached.push(self.under(shape));
            }
        };
        let body = match self.defs[name].1 {
            TypeExpr::Product { fields, .. } => {
                let members: Vec<String> = fields
                    .iter()
                    .map(|f| {
                        reach(f);
                        let TypeExpr::Named { name: field, .. } = f else {
                            unreachable!("parts are named")
                        };
                        format!("\"{}\":{name}.{field}", escaped(&self.key(field)))
                    })
                    .collect();
                format!("{{{}}}", members.join(","))
            }
            TypeExpr::Named {
                name: option,
                generics,
                ..
            } if option == "Option" => {
                reach(&generics[0]);
                let TypeExpr::Named { name: value, .. } = &generics[0] else {
                    unreachable!("parts are named")
                };
                format!(
                    "{name} -> (\n        * None {{ \"null\" }}\n        \
                     * Some<{value}> {{ {value} -> Encoded }}\n    )"
                )
            }
            TypeExpr::Named { generics, .. } => {
                reach(&generics[0]);
                format!("{name} -> Json")
            }
            TypeExpr::Union { variants, .. } => {
                let arms: String = variants
                    .iter()
                    .map(|v| {
                        let TypeExpr::Named { name: v_name, .. } = v else {
                            unreachable!("variants are named")
                        };
                        let key = escaped(&self.key(v_name));
                        match self.variant(v) {
                            Some(None) => {
                                let key = escaped(&key);
                                format!("        * {v_name} {{ \"\\\"{key}\\\"\" }}\n")
                            }
                            _ => {
                                reach(v);
                                format!("        * {v_name} {{ {{\"{key}\":{v_name}}} }}\n")
                            }
                        }
                    })
                    .collect();
                format!("{name} -> (\n{arms}    )")
            }
            _ => unreachable!("only writing shapes get a writer"),
        };
        (format!("{name} => Encoded {{\n    {body}\n}}\n"), reached)
    }
}

/// The types a program reads from JSON (`json -> Message`, `-> Json? ->
/// Message?`), writes to it (`message -> Encoded`, a `{"m":Message}`
/// hole) and compares (`point -> Eq(other)`).
#[derive(Default)]
struct Targets {
    read: BTreeSet<String>,
    written: BTreeSet<String>,
    compared: BTreeSet<String>,
}

impl Targets {
    fn collect<'a>(&mut self, expr: &'a Expr, shapes: &Shapes<'a>) {
        match expr {
            Expr::MethodCall {
                receiver,
                method,
                args,
                piped,
                ..
            } => {
                if method.name == "Eq" && args.len() == 1 {
                    self.compared
                        .extend(shapes.spelled(receiver).map(str::to_string));
                }
                if *piped && args.is_empty() {
                    if shapes.is_json(receiver) {
                        self.read.insert(method.name.clone());
                    }
                    if method.name == "Encoded" {
                        self.written
                            .extend(shapes.spelled(receiver).map(str::to_string));
                    }
                }
                self.collect(receiver, shapes);
                args.iter().for_each(|a| self.collect(a, shapes));
            }
            Expr::Constructor { args, .. } => args.iter().for_each(|a| self.collect(a, shapes)),
            Expr::Match {
                scrutinee, arms, ..
            } => {
                self.collect(scrutinee, shapes);
                for arm in arms {
                    arm.body.exprs.iter().for_each(|e| self.collect(e, shapes));
                }
            }
            Expr::Try { inner, .. } | Expr::Await { inner, .. } => self.collect(inner, shapes),
            Expr::Lambda { body, .. } => body.exprs.iter().for_each(|e| self.collect(e, shapes)),
            Expr::ProductValue { fields, .. } => {
                fields.iter().for_each(|f| self.collect(f, shapes))
            }
            Expr::FieldAccess { receiver, .. } => self.collect(receiver, shapes),
            Expr::JsonLit { parts, .. } => {
                for p in parts {
                    if let LitPart::Interp(e) = p {
                        self.written.extend(shapes.spelled(e).map(str::to_string));
                        self.collect(e, shapes);
                    }
                }
            }
            Expr::HtmlLit { parts, .. } | Expr::FormatLit { parts, .. } => {
                for p in parts {
                    if let LitPart::Interp(e) = p {
                        self.collect(e, shapes);
                    }
                }
            }
            Expr::Ident(_)
            | Expr::StringLit { .. }
            | Expr::IntLit { .. }
            | Expr::FloatLit { .. } => {}
        }
    }
}

/// How a part of a type reads when its value is shown.
enum Shown<'a> {
    /// A string, between quotes.
    Quoted,
    /// A number, as written.
    Bare,
    /// A type shown by a `-> String` of its own, declared or derived.
    Shape(&'a str),
}

/// The `T => String` a type gets when it has none of its own: its value
/// written as Canon would build it (`NoSuchDatabase`, `Io("disk full")`,
/// `Pair(Left = "a" & Right = 3)`). One per union or product a function
/// the program wrote returns as the error of a `Result`, and per type
/// such a shape reaches, so a `?` lets that error out of a `Run` and
/// a format hole shows it. A part with no such spelling (a list, a
/// generic) leaves its type, and the types holding it, underived.
pub fn shown<'a>(items: &'a [Item], written: impl Fn(usize) -> bool) -> Vec<Derived> {
    let defs: HashMap<&str, (usize, &TypeExpr)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| match item {
            Item::TypeDef(td) if td.generic_params.is_empty() => {
                Some((td.name.name.as_str(), (i, &td.body)))
            }
            _ => None,
        })
        .collect();
    let mut declared: BTreeSet<&str> = BTreeSet::from(["Bool"]);
    let mut errors: Vec<&str> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let Item::Function(f) = item else { continue };
        if let (Some(r), true, true) = (&f.receiver, f.params.is_empty(), f.name.name == "String") {
            declared.insert(r.name.as_str());
        }
        if let TypeExpr::Named { name, generics, .. } = &f.return_ty {
            if let (
                true,
                true,
                [_, TypeExpr::Named {
                    name: e,
                    generics: g,
                    ..
                }],
            ) = (written(i), name == "Result", generics.as_slice())
            {
                if g.is_empty() {
                    errors.push(e);
                }
            }
        }
    }
    let part = |name: &str| -> Option<Shown> {
        let mut current = name;
        for _ in 0..32 {
            match current {
                "String" => return Some(Shown::Quoted),
                "Int" | "Float" => return Some(Shown::Bare),
                _ => {}
            }
            match defs.get(current).map(|(_, body)| *body) {
                Some(TypeExpr::Named {
                    name: next,
                    generics,
                    ..
                }) if generics.is_empty() => current = next,
                Some(TypeExpr::Union { .. } | TypeExpr::Product { .. }) if current == name => {
                    return Some(Shown::Shape(defs.get_key_value(name)?.0))
                }
                _ => return (name == "Bool").then_some(Shown::Shape("Bool")),
            }
        }
        None
    };
    let written_as = |name: &str, value: &str| -> Option<String> {
        Some(match part(name)? {
            Shown::Quoted if name == "String" => format!("\"{{{value}}}\""),
            Shown::Quoted => format!("{}(\"{{{value}}}\")", written_name(name)),
            Shown::Bare if matches!(name, "Int" | "Float") => format!("{{{value}}}"),
            Shown::Bare => format!("{}({{{value}}})", written_name(name)),
            Shown::Shape(_) => format!("{{{value}}}"),
        })
    };
    fn named(t: &TypeExpr) -> Option<&str> {
        match t {
            TypeExpr::Named { name, generics, .. } if generics.is_empty() => Some(name),
            _ => None,
        }
    }
    let mut derived: BTreeMap<&'a str, (Option<String>, Vec<&'a str>)> = BTreeMap::new();
    let mut queue = errors;
    while let Some(name) = queue.pop() {
        let Some((name, (_, body))) = defs.get_key_value(name) else {
            continue;
        };
        if declared.contains(name) || derived.contains_key(name) {
            continue;
        }
        let mut reached = Vec::new();
        // A product reads as its construction, its parts read from
        // `value` (`Pair(Code = {Pair.Code} & Io = "{Pair.Io}")`): written
        // out in place even as a union's variant, whose own `-> String`
        // would be the union's.
        let built = |product: &str, fields: &[TypeExpr], reached: &mut Vec<&'a str>| {
            fields
                .iter()
                .map(|f| {
                    let f = named(f)?;
                    if let Some(Shown::Shape(s)) = part(f) {
                        reached.push(s);
                    }
                    let value = format!("{product}.{f}");
                    Some(match part(f)? {
                        // Among others, a part is told by its name.
                        Shown::Quoted if f != "String" => {
                            format!("{} = \"{{{value}}}\"", written_name(f))
                        }
                        Shown::Bare if !matches!(f, "Int" | "Float") => {
                            format!("{} = {{{value}}}", written_name(f))
                        }
                        _ => written_as(f, &value)?,
                    })
                })
                .collect::<Option<Vec<String>>>()
                .map(|parts| format!("{}({})", written_name(product), parts.join(" & ")))
        };
        let body = match body {
            TypeExpr::Union { variants, .. } => variants
                .iter()
                .map(|v| {
                    let v = named(v)?;
                    let text = match defs.get(v).map(|(_, b)| *b) {
                        None => written_name(v).to_string(),
                        Some(TypeExpr::Named { name: unit, .. }) if unit == "Unit" => {
                            written_name(v).to_string()
                        }
                        Some(TypeExpr::Product { fields, .. }) => built(v, fields, &mut reached)?,
                        Some(_) => {
                            if let Some(Shown::Shape(s)) = part(v) {
                                reached.push(s);
                            }
                            written_as(v, v)?
                        }
                    };
                    Some(format!("        * {v} {{ `{text}` }}\n"))
                })
                .collect::<Option<String>>()
                .map(|arms| format!("{name} -> (\n{arms}    )")),
            TypeExpr::Product { fields, .. } => {
                built(name, fields, &mut reached).map(|text| format!("`{text}`"))
            }
            _ => None,
        };
        queue.extend(reached.iter().copied());
        let source = body.map(|b| format!("{name} => String {{\n    {b}\n}}\n"));
        derived.insert(name, (source, reached));
    }
    // A shape shows only when every shape it reaches does.
    loop {
        let unshown: Vec<&str> = derived
            .iter()
            .filter(|(_, (source, reached))| {
                source.is_some()
                    && reached.iter().any(|r| {
                        !declared.contains(r) && derived.get(r).is_none_or(|(s, _)| s.is_none())
                    })
            })
            .map(|(name, _)| *name)
            .collect();
        if unshown.is_empty() {
            break;
        }
        for name in unshown {
            derived.get_mut(name).expect("derived").0 = None;
        }
    }
    derived
        .into_iter()
        .filter_map(|(name, (source, _))| {
            Some(Derived {
                type_index: defs[name].0,
                source: source?,
            })
        })
        .collect()
}

/// The `T^2 => Eq` a product or union gets when it has none of its own:
/// its parts compared in turn (`Point.1.X -> Eq(Point.2.X)`), a union's
/// payloads through `Option` (`Circle -> Some -> Eq(Shape.2 -> (…))`).
/// One per type a function the program wrote compares, and per type
/// such a shape reaches. A part of a generic newtype (`Key<Int>`)
/// compares as what it wraps. A part with no `Eq` (a function, a `Map`)
/// leaves its type, and the types holding it, underived.
pub fn equalities<'a>(items: &'a [Item], written: impl Fn(usize) -> bool) -> Vec<Derived> {
    let defs: HashMap<&str, (usize, &TypeExpr)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| match item {
            Item::TypeDef(td) if td.generic_params.is_empty() => {
                Some((td.name.name.as_str(), (i, &td.body)))
            }
            _ => None,
        })
        .collect();
    let newtypes: HashMap<&str, &TypeDef> = items
        .iter()
        .filter_map(|item| match item {
            Item::TypeDef(td)
                if !td.generic_params.is_empty() && matches!(td.body, TypeExpr::Named { .. }) =>
            {
                Some((td.name.name.as_str(), td))
            }
            _ => None,
        })
        .collect();
    let declared: BTreeSet<&str> = items
        .iter()
        .filter_map(|item| match item {
            Item::Function(f)
                if f.name.name == "Self" && f.receiver.as_ref().is_some_and(|r| r.name == "Eq") =>
            {
                match f.params.first().map(|p| &p.ty) {
                    Some(TypeExpr::Repeat { ty, .. }) => match ty.as_ref() {
                        TypeExpr::Named { name, generics, .. } if generics.is_empty() => {
                            Some(name.as_str())
                        }
                        _ => None,
                    },
                    _ => None,
                }
            }
            _ => None,
        })
        .collect();
    let (keys, wrappers, writers) = (HashMap::new(), BTreeSet::new(), BTreeSet::new());
    let shapes = Shapes {
        defs: &defs,
        keys: &keys,
        wrappers: &wrappers,
        writers_declared: &writers,
        readers_declared: &HashMap::new(),
        texts_declared: &BTreeSet::new(),
        checks: &HashMap::new(),
    };
    let mut targets = Targets::default();
    for (i, item) in items.iter().enumerate() {
        if let (Item::Function(f), true) = (item, written(i)) {
            for e in &f.body.exprs {
                targets.collect(e, &shapes);
            }
        }
    }
    // What a passage answers is compared with its refusals.
    let answers = items.iter().filter_map(|item| match item {
        Item::Function(f) => match (&f.return_ty, constructed_type_expr(&f.return_ty)) {
            (TypeExpr::Named { name, generics, .. }, Some(of)) if name == "Result" => {
                Some((of.simple_name()?, generics.get(1)?.simple_name()?))
            }
            _ => None,
        },
        _ => None,
    });
    let refusals: Vec<String> = answers
        .filter(|(of, _)| targets.compared.contains(*of))
        .map(|(_, refusal)| refusal.to_string())
        .collect();
    targets.compared.extend(refusals);
    // The shape a value of `ty` compares as, or `Some(None)` when `Eq`
    // takes it as it is; `None` when nothing compares it.
    fn compared<'a>(
        ty: &TypeExpr,
        defs: &HashMap<&'a str, (usize, &'a TypeExpr)>,
        newtypes: &HashMap<&str, &TypeDef>,
        seen: &mut Vec<String>,
    ) -> Option<Option<&'a str>> {
        let TypeExpr::Named { name, generics, .. } = ty else {
            return None;
        };
        match (name.as_str(), generics.as_slice()) {
            ("List" | "Option", [inner]) => compared(inner, defs, newtypes, seen),
            (_, []) => by_name(name, defs, newtypes, seen),
            (_, arguments) => {
                let newtype = newtypes.get(name.as_str())?;
                let parameters = newtype.generic_params.iter().map(|g| g.name.name.clone());
                let binding = parameters.zip(arguments.iter().cloned()).collect();
                compared(
                    &substitute_type_params(&newtype.body, &binding),
                    defs,
                    newtypes,
                    seen,
                )
            }
        }
    }
    fn by_name<'a>(
        name: &str,
        defs: &HashMap<&'a str, (usize, &'a TypeExpr)>,
        newtypes: &HashMap<&str, &TypeDef>,
        seen: &mut Vec<String>,
    ) -> Option<Option<&'a str>> {
        if matches!(name, "Bool" | "Float" | "Int" | "String" | "Unit") {
            return Some(None);
        }
        // A type defined through itself is the checker's to refuse.
        if seen.iter().any(|s| s == name) {
            return None;
        }
        seen.push(name.to_string());
        match defs.get_key_value(name)? {
            (shape, (_, TypeExpr::Union { .. } | TypeExpr::Product { .. })) => Some(Some(*shape)),
            (_, (_, body @ TypeExpr::Named { .. })) => compared(body, defs, newtypes, seen),
            _ => None,
        }
    }
    let named = |t: &'a TypeExpr| -> Option<&'a str> {
        match t {
            TypeExpr::Named { name, generics, .. } if generics.is_empty() => Some(name),
            _ => None,
        }
    };
    fn head(t: &TypeExpr) -> Option<&String> {
        match t {
            TypeExpr::Named { name, .. } => Some(name),
            _ => None,
        }
    }
    let payload_less = |v: &str| match defs.get(v).map(|(_, b)| *b) {
        None => true,
        Some(b) => b.simple_name() == Some("Unit"),
    };
    let mut derived: BTreeMap<&str, (Option<String>, Vec<&str>)> = BTreeMap::new();
    let mut queue: Vec<&str> = targets
        .compared
        .iter()
        .filter_map(|t| by_name(t, &defs, &newtypes, &mut vec![]).flatten())
        .collect();
    while let Some(name) = queue.pop() {
        if declared.contains(name) || derived.contains_key(name) {
            continue;
        }
        let mut reached = Vec::new();
        let mut reach = |shape: Option<Option<&'a str>>| -> Option<()> {
            reached.extend(shape?);
            Some(())
        };
        let body = match defs[name].1 {
            TypeExpr::Product { fields, .. } => fields
                .iter()
                .map(|f| {
                    reach(compared(f, &defs, &newtypes, &mut vec![]))?;
                    // A field is read by its name, which two applications
                    // of one newtype (`Tag<Int> * Tag<String>`) share.
                    match f {
                        TypeExpr::Named { name, generics, .. }
                            if generics.is_empty()
                                || newtypes.contains_key(name.as_str())
                                    && fields.iter().filter(|g| head(g) == Some(name)).count()
                                        == 1 =>
                        {
                            Some(name.as_str())
                        }
                        _ => None,
                    }
                })
                .collect::<Option<Vec<&str>>>()
                .map(|fields| {
                    fields.iter().rev().fold(String::new(), |rest, f| {
                        let compare = format!("{name}.1.{f} -> Eq({name}.2.{f})");
                        match rest.is_empty() {
                            true => compare,
                            false => format!(
                                "{compare} -> (\n* False {{ False() }}\n* True {{ {rest} }}\n)"
                            ),
                        }
                    })
                }),
            TypeExpr::Union { variants, .. } => variants
                .iter()
                .map(named)
                .collect::<Option<Vec<&str>>>()
                .and_then(|vs| {
                    vs.iter()
                        .map(|v| {
                            if payload_less(v) {
                                let arms = vs
                                    .iter()
                                    .map(|o| {
                                        format!(
                                            "* {o} {{ {}() }}\n",
                                            if o == v { "True" } else { "False" }
                                        )
                                    })
                                    .collect::<String>();
                                return Some(format!("* {v} {{ {name}.2 -> (\n{arms}) }}\n"));
                            }
                            reach(by_name(v, &defs, &newtypes, &mut vec![]))?;
                            let arms = vs
                                .iter()
                                .map(|o| match (o == v, payload_less(o)) {
                                    (true, _) => {
                                        format!("* {o} => Option<{v}> {{ {o} -> Some }}\n")
                                    }
                                    _ => format!("* {o} => Option<{v}> {{ None() }}\n"),
                                })
                                .collect::<String>();
                            Some(format!(
                                "* {v} {{ {v} -> Some -> Eq({name}.2 -> (\n{arms})) }}\n"
                            ))
                        })
                        .collect::<Option<String>>()
                })
                .map(|arms| format!("{name}.1 -> (\n{arms})")),
            _ => None,
        };
        queue.extend(reached.iter().copied());
        let source = body.map(|b| format!("{name}^2 => Eq {{\n{b}\n}}\n"));
        derived.insert(name, (source, reached));
    }
    // A shape compares only when every shape it reaches does.
    loop {
        let unequal: Vec<&str> = derived
            .iter()
            .filter(|(_, (source, reached))| {
                source.is_some()
                    && reached.iter().any(|r| {
                        !declared.contains(r) && derived.get(r).is_none_or(|(s, _)| s.is_none())
                    })
            })
            .map(|(name, _)| *name)
            .collect();
        if unequal.is_empty() {
            break;
        }
        for name in unequal {
            derived.get_mut(name).expect("derived").0 = None;
        }
    }
    derived
        .into_iter()
        .filter_map(|(name, (source, _))| {
            Some(Derived {
                type_index: defs[name].0,
                source: source?,
            })
        })
        .collect()
}
