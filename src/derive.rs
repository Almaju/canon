//! Reading a type from JSON, derived from its shape.
//!
//! A type's name is its JSON key, so a product, a list or a union of
//! payload-less variants already says how it reads: `Message = Content *
//! StopReason` is an object with `"content"` and `"stop_reason"`,
//! `Content = List<Block>` an array, `Type = Text + Thinking` the string
//! `"text"` or `"thinking"`. For every such type a program pipes into
//! (`json -> Message?`) and that declares no `Json => Message` of its
//! own, the loader writes that constructor in Canon over the prelude's
//! `Field`, `Elements`, `Decoded`, `Number` and `Bool` readers, and loads
//! it beside the type as if the type's file had declared it.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::ast::{Expr, FormatLitPart, HtmlLitPart, Item, JsonLitPart, TypeExpr};

/// One derived reader: the index of the type's declaration among
/// `items`, and the Canon source of its constructors.
pub struct Derived {
    pub type_index: usize,
    pub source: String,
}

/// The readers `items` need: one per type piped into without arguments
/// in a declaration `written` admits (the program's own, not the
/// toolchain's) whose shape reads from JSON, and per type such a shape
/// reaches.
pub fn json_readers(items: &[Item], written: impl Fn(usize) -> bool) -> Vec<Derived> {
    let defs: HashMap<&str, (usize, &TypeExpr)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| match item {
            Item::TypeDef(td) => Some((td.name.name.as_str(), (i, &td.body))),
            Item::Function(_) => None,
        })
        .collect();
    let declared: BTreeSet<&str> = items
        .iter()
        .filter_map(|item| match item {
            Item::Function(f) => match f.params.first().map(|p| &p.ty) {
                // An anonymous constructor is named `Self` on its type.
                Some(TypeExpr::Named { name, .. }) if name == "Json" => match &f.receiver {
                    Some(r) if f.name.name == "Self" => Some(r.name.as_str()),
                    _ => Some(f.name.name.as_str()),
                },
                _ => None,
            },
            Item::TypeDef(_) => None,
        })
        .collect();
    let shapes = Shapes { defs: &defs };
    let mut targets = BTreeSet::new();
    for (i, item) in items.iter().enumerate() {
        if let Item::Function(f) = item {
            if written(i) {
                for e in &f.body.exprs {
                    pipe_targets(e, &shapes, &mut targets);
                }
            }
        }
    }
    let mut readers: BTreeMap<&str, String> = BTreeMap::new();
    let mut queue: Vec<&str> = targets
        .iter()
        .map(String::as_str)
        .filter(|t| shapes.reads(t))
        .collect();
    while let Some(name) = queue.pop() {
        if declared.contains(name) || readers.contains_key(name) {
            continue;
        }
        let (source, reached) = shapes.reader(name);
        readers.insert(name, source);
        queue.extend(reached);
    }
    readers
        .into_iter()
        .map(|(name, source)| Derived {
            type_index: defs[name].0,
            source,
        })
        .collect()
}

struct Shapes<'a> {
    defs: &'a HashMap<&'a str, (usize, &'a TypeExpr)>,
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
        self.reads_within(name, &mut Vec::new())
    }

    fn reads_within(&self, name: &str, seen: &mut Vec<String>) -> bool {
        if seen.iter().any(|s| s == name) {
            return true;
        }
        seen.push(name.to_string());
        match self.defs.get(name).map(|(_, body)| *body) {
            Some(TypeExpr::Product { fields, .. }) => {
                fields.iter().all(|f| self.part_reads(f, seen))
            }
            Some(TypeExpr::Named {
                name: list,
                generics,
                ..
            }) if list == "List" && generics.len() == 1 => {
                !matches!(self.part(&generics[0]), Some(Part::Optional(_)))
                    && self.part_reads(&generics[0], seen)
            }
            Some(TypeExpr::Named {
                name: option,
                generics,
                ..
            }) if option == "Option" && generics.len() == 1 => {
                !matches!(self.part(&generics[0]), Some(Part::Optional(_)))
                    && self.part_reads(&generics[0], seen)
            }
            Some(TypeExpr::Union { variants, .. }) => self.unit_variants(variants).is_some(),
            _ => false,
        }
    }

    fn part_reads(&self, ty: &TypeExpr, seen: &mut Vec<String>) -> bool {
        match self.part(ty) {
            Some(Part::Shape(name) | Part::Optional(name)) => self.reads_within(name, seen),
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
        if !generics.is_empty() {
            return None;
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

    /// The variants of a union whose every variant carries nothing —
    /// declared `= Unit`, or not declared at all.
    fn unit_variants(&self, variants: &'a [TypeExpr]) -> Option<Vec<&'a str>> {
        variants
            .iter()
            .map(|v| match v {
                TypeExpr::Named { name, generics, .. } if generics.is_empty() => {
                    match self.defs.get(name.as_str()).map(|(_, body)| *body) {
                        None => Some(name.as_str()),
                        Some(TypeExpr::Named { name: unit, .. }) if unit == "Unit" => {
                            Some(name.as_str())
                        }
                        Some(_) => None,
                    }
                }
                _ => None,
            })
            .collect()
    }

    /// The Canon source of `name`'s reader, and the shapes it reaches.
    fn reader(&self, name: &'a str) -> (String, Vec<&'a str>) {
        let mut reached = Vec::new();
        let mut read = |ty: &'a TypeExpr, from: String| -> String {
            let part = self.part(ty).expect("a reading shape's parts read");
            let TypeExpr::Named { name: ty_name, .. } = ty else {
                unreachable!("parts are named")
            };
            match part {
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
                        read(f, format!("Json -> Field(\"{}\")?", json_key(key)))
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
                format!(
                    "Json => Result<{name}, MalformedJson> {{\n    \
                     Json -> Field(\"{}\") -> (\n        \
                     * Err<MalformedJson> {{ None() -> Ok }}\n        \
                     * Ok<Field> {{\n            Field -> Eq(\"null\") -> (\n                \
                     * False {{ {value} -> Some -> Ok }}\n                \
                     * True {{ None() -> Ok }}\n            )\n        }}\n    )\n}}\n",
                    json_key(name)
                )
            }
            TypeExpr::Named { generics, .. } => {
                let element = read(&generics[0], "Json".to_string());
                format!(
                    "Json => Result<{name}, MalformedJson> {{\n    \
                     Json -> Elements? -> Reversed -> Elements -> {name}\n}}\n\n\
                     Elements => Result<{name}, MalformedJson> {{\n    \
                     Elements -> First -> (\n        \
                     * None {{ List() -> {name} -> Ok }}\n        \
                     * Some<Json> {{ Elements -> Skipped(1) -> Elements -> {name}? \
                     -> Appended({element}) -> {name} -> Ok }}\n    )\n}}\n"
                )
            }
            TypeExpr::Union { variants, .. } => {
                let arms: String = self
                    .unit_variants(variants)
                    .expect("a reading union's variants carry nothing")
                    .iter()
                    .map(|v| {
                        format!(
                            "        * \"{}\" {{ {v}() -> {name} -> Ok }}\n",
                            json_key(v)
                        )
                    })
                    .collect();
                format!(
                    "Json => Result<{name}, MalformedJson> {{\n    Json -> Decoded? -> (\n{arms}        \
                     * String {{ MalformedJson(`no {name} is \\`{{String}}\\``) -> Err }}\n    )\n}}\n"
                )
            }
            _ => unreachable!("only reading shapes get a reader"),
        };
        (source, reached)
    }
}

/// A type's JSON key: its name in snake case (`StopReason` →
/// `stop_reason`).
pub fn json_key(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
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

impl Shapes<'_> {
    /// Whether `expr` is written as JSON: a JSON literal, or a value
    /// whose type, as its spelling names it, is `Json` or a newtype of it
    /// (`Field`, `MessageBody`).
    fn is_json(&self, expr: &Expr) -> bool {
        let mut current = match expr {
            Expr::JsonLit { .. } => return true,
            Expr::Try { inner, .. } => return self.is_json(inner),
            Expr::Ident(id) => id.name.as_str(),
            Expr::Constructor { name, .. } => name.name.as_str(),
            Expr::MethodCall { method, .. } => method.name.as_str(),
            _ => return false,
        };
        for _ in 0..32 {
            if current == "Json" {
                return true;
            }
            match self.defs.get(current).map(|(_, body)| *body) {
                Some(TypeExpr::Named { name, generics, .. }) if generics.is_empty() => {
                    current = name
                }
                _ => return false,
            }
        }
        false
    }
}

/// Every type JSON is piped into without arguments (`json -> Message`,
/// `-> Json? -> Message?`).
fn pipe_targets(expr: &Expr, shapes: &Shapes, out: &mut BTreeSet<String>) {
    let mut recurse = |e: &Expr| pipe_targets(e, shapes, out);
    match expr {
        Expr::MethodCall {
            receiver,
            method,
            args,
            piped,
            ..
        } => {
            if *piped && args.is_empty() && shapes.is_json(receiver) {
                out.insert(method.name.clone());
            }
            pipe_targets(receiver, shapes, out);
            args.iter().for_each(|a| pipe_targets(a, shapes, out));
        }
        Expr::Constructor { args, .. } => args.iter().for_each(&mut recurse),
        Expr::Match {
            scrutinee, arms, ..
        } => {
            recurse(scrutinee);
            for arm in arms {
                arm.body.exprs.iter().for_each(&mut recurse);
            }
        }
        Expr::Try { inner, .. } | Expr::Await { inner, .. } => recurse(inner),
        Expr::Lambda { body, .. } => body.exprs.iter().for_each(&mut recurse),
        Expr::ProductValue { fields, .. } => fields.iter().for_each(&mut recurse),
        Expr::FieldAccess { receiver, .. } => recurse(receiver),
        Expr::JsonLit { parts, .. } => parts.iter().for_each(|p| {
            if let JsonLitPart::Interp(e) = p {
                recurse(e)
            }
        }),
        Expr::HtmlLit { parts, .. } => parts.iter().for_each(|p| {
            if let HtmlLitPart::Interp(e) = p {
                recurse(e)
            }
        }),
        Expr::FormatLit { parts, .. } => parts.iter().for_each(|p| {
            if let FormatLitPart::Interp(e) = p {
                recurse(e)
            }
        }),
        Expr::Ident(_) | Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {}
    }
}
