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
//! Message` or `Message => Encoded` of its own, the loader makes that
//! constructor over the prelude's `Field`, `Elements`,
//! `Decoded`, `Number`, `Bool` and `Encoded`, and loads it beside the
//! type as if the type's file had declared it.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::ast::{
    any_within, constructed_type_expr, names_in_value, plain_name, substitute_type_params,
    type_expr_canonical, Expr, FunctionDef, Item, LitPart, MatchArm, TypeDef, TypeExpr,
};
use crate::made::{
    arm, arm_of, hole, int, make, named as declared_as, object, of, passage, phrase, raw, text,
    times, ty, var,
};
use crate::syntax::{written as written_name, NAMELESS};

/// One derived reader or writer: the index of the type's declaration
/// among `items`, and what is declared beside it.
pub struct Derived {
    pub type_index: usize,
    pub items: Vec<Item>,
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
                readers_declared.insert(built, left);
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
    let mut derived: BTreeMap<(&str, bool), Vec<Item>> = BTreeMap::new();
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
        let (made, reached) = match writes {
            true => shapes.writer(name),
            false => shapes.reader(name),
        };
        derived.insert((name, writes), made);
        queue.extend(reached.into_iter().map(|r| (r, writes)));
    }
    derived
        .into_iter()
        .map(|((name, _), items)| Derived {
            type_index: defs[name].0,
            items,
        })
        .collect()
}

/// How the value of a constructor that may refuse its input is taken out
/// of its result, the refusal leaving.
#[derive(Clone)]
enum Leaving {
    Refused,
    /// `None` of this type is given a reason first.
    Missing(String),
}

impl Leaving {
    fn out(&self, value: Expr) -> Expr {
        match self {
            Leaving::Refused => value.climbing(),
            Leaving::Missing(of) => {
                let why = text(format!("not a {}", plain_name(of)));
                value.with("Required", vec![why]).climbing()
            }
        }
    }
}

/// `None` for a constructor that always builds its type.
fn leaving(f: &FunctionDef) -> Option<Leaving> {
    match &f.return_ty {
        TypeExpr::Named { name, generics, .. } if name == "Result" && generics.len() == 2 => {
            Some(Leaving::Refused)
        }
        TypeExpr::Named { name, generics, .. } if name == "Option" && generics.len() == 1 => {
            Some(Leaving::Missing(type_expr_canonical(&generics[0])))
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
    readers_declared: &'a HashMap<&'a str, Option<Leaving>>,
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

    /// The shape `name` is one more name of, or `name`: a name with a
    /// writer of its own is written by it.
    fn under<'b>(&self, mut name: &'b str) -> &'b str
    where
        'a: 'b,
    {
        // No further than there are names: some go round.
        for _ in 0..self.defs.len() {
            let Some((
                _,
                TypeExpr::Named {
                    name: under,
                    generics,
                    ..
                },
            )) = self.defs.get(name)
            else {
                break;
            };
            let is_last = !generics.is_empty() || !self.defs.contains_key(under.as_str());
            if is_last || self.writers_declared.contains(name) {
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
        if !writing && self.checked(ty, var("Json")).is_some() {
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

    /// Whether the constructor of `name`, a list or an option, from the
    /// value it is a newtype of may refuse it.
    fn is_refused(&self, name: &str) -> bool {
        self.check_of(name).is_some()
    }

    fn check_of(&self, name: &str) -> Option<&'a [TypeExpr]> {
        let key = (name, type_expr_canonical(self.defs[name].1));
        match &self.checks.get(&key)?.return_ty {
            TypeExpr::Named { generics, .. } => Some(generics),
            _ => None,
        }
    }

    /// The end of a reader of `name`, a list or an option, `value` being
    /// what it is a newtype of: it is read, or what a constructor from it
    /// that may refuse answers.
    fn ended(&self, name: &str, value: Expr) -> Expr {
        let Some(answers) = self.check_of(name) else {
            return value.to("Ok");
        };
        let (left, why, held) = match answers.get(1).map(type_expr_canonical) {
            None => {
                let why = text(format!("not a {}", plain_name(name)));
                (ty("None"), why, "Some")
            }
            Some(error) => (
                of("Err", vec![ty(&error)]),
                phrase(vec![hole(var(&error))]),
                "Ok",
            ),
        };
        value.to(name).told(vec![
            arm(left, make("MalformedJson", vec![why]).to("Err")),
            arm(of(held, vec![ty(name)]), var(name).to("Ok")),
        ])
    }

    /// `json` read as a newtype of a primitive, when one of the steps is a
    /// constructor the program declares and that may refuse: a `Json => T`,
    /// or one from a type it is a newtype of.
    fn checked(&self, ty: &TypeExpr, json: Expr) -> Option<Expr> {
        let TypeExpr::Named { name, generics, .. } = ty else {
            return None;
        };
        if let [given] = generics.as_slice() {
            let given = self.checked(given, json)?;
            let is_wrapper = self.wrappers.contains(name.as_str());
            return is_wrapper.then(|| given.to(name));
        }
        if matches!(name.as_str(), "Bool" | "Int" | "Json" | "String") {
            return None;
        }
        let taken = |left: &Option<Leaving>, value: Expr| match left {
            Some(left) => left.out(value),
            None => value,
        };
        if let Some(left) = self.readers_declared.get(name.as_str()) {
            return Some(taken(left, json.to(name)));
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
        for from in &below {
            let key = (name.as_str(), type_expr_canonical(from));
            if let Some(left) = self.checks.get(&key).and_then(|f| leaving(f)) {
                let value = self.checked(from, json.clone());
                let value = value.or_else(|| unquoted(self.part(from)?, json))?;
                return Some(left.out(value.to(name)));
            }
        }
        Some(self.checked(below.first()?, json)?.to(name))
    }

    /// The reader of `name`, and the shapes it reaches.
    fn reader(&self, name: &'a str) -> (Vec<Item>, Vec<&'a str>) {
        let mut reached = Vec::new();
        let mut naming = BTreeSet::new();
        let mut read = |ty: &'a TypeExpr, from: Expr| -> Expr {
            if let Some(read) = self.checked(ty, from.clone()) {
                return read;
            }
            let ty_name = name_of(ty);
            match self.part(ty).expect("a reading shape's parts read") {
                Part::Raw if self.texts_declared.contains(ty_name) => {
                    naming.insert(ty_name);
                    make(NAMELESS, vec![int(0)]).with(ty_name, vec![from])
                }
                Part::Shape(shape) => {
                    reached.push(shape);
                    from.to(shape).climbing()
                }
                Part::Optional(shape) => {
                    reached.push(shape);
                    var("Json").to(shape).climbing()
                }
                part => unquoted(part, from).expect("a primitive").to(ty_name),
            }
        };
        let field = |key: &str| var("Json").with("Field", vec![text(self.key(key))]);
        let malformed = || of("Err", vec![ty("MalformedJson")]);
        let answer = |name: &str| of("Result", vec![ty(name), ty("MalformedJson")]);
        let reads = |body: Expr| passage(vec![ty("Json")], answer(name), body);
        let mut items = match self.defs[name].1 {
            TypeExpr::Product { fields, .. } => {
                let parts = fields.iter().map(|f| read(f, field(name_of(f)).climbing()));
                vec![reads(make(name, parts).to("Ok"))]
            }
            TypeExpr::Named {
                name: option,
                generics,
                ..
            } if option == "Option" => {
                let value = read(&generics[0], var("Field")).to("Some");
                let none = || self.ended(name, make("None", vec![]));
                let is_null = var("Field").with("Eq", vec![text("null")]).told(vec![
                    arm(ty("False"), self.ended(name, value)),
                    arm(ty("True"), none()),
                ]);
                vec![reads(field(name).told(vec![
                    arm(malformed(), none()),
                    arm(of("Ok", vec![ty("Field")]), is_null),
                ]))]
            }
            body @ TypeExpr::Named { generics, .. } if generics.is_empty() => {
                let value = read(body, var("Json"));
                let value = match self.check_of(name) {
                    Some(_) => value,
                    None => value.to(name),
                };
                vec![reads(self.ended(name, value))]
            }
            TypeExpr::Named { generics, .. } => {
                let element = read(&generics[0], var("Json"));
                let mut items = Vec::new();
                let elements = var("Json").to("Elements").climbing();
                let elements = elements.to("Reverse").to("Elements");
                // A constructor that may refuse the list is given the whole
                // of it, gathered as a list of a name of its own.
                let mut each = name.to_string();
                let whole = match self.is_refused(name) {
                    false => elements.to(&each),
                    true => {
                        each = format!("{}Elements", plain_name(name));
                        while self.defs.contains_key(each.as_str()) {
                            each.push('s');
                        }
                        items.push(declared_as(&each, self.defs[name].1.clone()));
                        self.ended(name, elements.to(&each).climbing())
                    }
                };
                items.push(reads(whole));
                let rest = var("Elements").with("Skip", vec![int(1)]);
                let rest = rest.to("Elements").to(&each).climbing();
                let body = var("Elements").to("First").told(vec![
                    arm(ty("None"), make("List", vec![]).to(&each).to("Ok")),
                    arm(
                        of("Some", vec![ty("Json")]),
                        rest.with("Append", vec![element]).to(&each).to("Ok"),
                    ),
                ]);
                items.push(passage(vec![ty("Elements")], answer(&each), body));
                items
            }
            TypeExpr::Union { variants, .. } => {
                let empty = variants
                    .iter()
                    .filter(|v| matches!(self.variant(v), Some(None)))
                    .map(name_of);
                // A variant carrying a value is an object of one key: each
                // is tried in turn, and a value that is none of them is the
                // string of a variant carrying nothing.
                let none = || {
                    let why = format!("no {} is ", plain_name(name));
                    let why = phrase(vec![raw(&why), hole(var("Json"))]);
                    make("MalformedJson", vec![why]).to("Err")
                };
                let mut arms: Vec<MatchArm> = empty
                    .map(|v| arm_of(&self.key(v), make(v, vec![]).to(name).to("Ok")))
                    .collect();
                let unread = match arms.is_empty() {
                    true => none(),
                    false => {
                        arms.push(arm(ty("String"), none()));
                        var("Json").to("Decoded").told(vec![
                            arm(malformed(), none()),
                            arm(of("Ok", vec![ty("Decoded")]), var("Decoded").told(arms)),
                        ])
                    }
                };
                let body = variants
                    .iter()
                    .filter(|v| !matches!(self.variant(v), Some(None)))
                    .rev()
                    .fold(unread, |rest, v| {
                        let value = read(v, var("Field"));
                        field(name_of(v)).told(vec![
                            arm(malformed(), rest),
                            arm(of("Ok", vec![ty("Field")]), value.to(name).to("Ok")),
                        ])
                    });
                vec![reads(body)]
            }
            _ => unreachable!("only reading shapes get a reader"),
        };
        for name in naming {
            items.push(declared_as(NAMELESS, ty("Int")));
            items.push(passage(
                vec![ty(NAMELESS), ty("Json")],
                ty(name),
                var("Json"),
            ));
        }
        (items, reached)
    }
}

fn name_of(ty: &TypeExpr) -> &str {
    match ty {
        TypeExpr::Named { name, .. } => name,
        _ => unreachable!("parts are named"),
    }
}

/// The primitive that `part` reads from `json`.
fn unquoted(part: Part, json: Expr) -> Option<Expr> {
    match part {
        Part::Raw => Some(json),
        Part::Text => Some(json.to("Decoded").climbing()),
        Part::Number => Some(json.to("Number").climbing()),
        Part::Truth => Some(json.to("Bool").climbing()),
        Part::Shape(_) | Part::Optional(_) => None,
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

    /// The writer of `name`, and the shapes it reaches.
    fn writer(&self, name: &'a str) -> (Vec<Item>, Vec<&'a str>) {
        let mut reached = Vec::new();
        let mut reach = |ty: &'a TypeExpr| {
            if let Some(Part::Shape(shape) | Part::Optional(shape)) = self.part(ty) {
                reached.push(self.under(shape));
            }
        };
        let body = match self.defs[name].1 {
            TypeExpr::Product { fields, .. } => {
                let member = |f| {
                    reach(f);
                    (self.key(name_of(f)), var(name).part(name_of(f)))
                };
                object(fields.iter().map(member).collect())
            }
            TypeExpr::Named {
                name: option,
                generics,
                ..
            } if option == "Option" => {
                reach(&generics[0]);
                let value = name_of(&generics[0]);
                var(name).told(vec![
                    arm(ty("None"), text("null")),
                    arm(of("Some", vec![ty(value)]), var(value).to("Encoded")),
                ])
            }
            TypeExpr::Named { generics, .. } => {
                reach(&generics[0]);
                var(name).to("Json")
            }
            TypeExpr::Union { variants, .. } => {
                let case = |v| {
                    let key = self.key(name_of(v));
                    let written = match self.variant(v) {
                        Some(None) => text(crate::settled::json_encode_string(&key)),
                        _ => {
                            reach(v);
                            object(vec![(key, var(name_of(v)))])
                        }
                    };
                    arm(ty(name_of(v)), written)
                };
                var(name).told(variants.iter().map(case).collect())
            }
            _ => unreachable!("only writing shapes get a writer"),
        };
        (vec![passage(vec![ty(name)], ty("Encoded"), body)], reached)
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
            Expr::Try { inner, .. } => self.collect(inner, shapes),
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
    let called = |name: &str, parts: Vec<LitPart>| {
        let mut out = vec![raw(&format!("{}(", written_name(plain_name(name))))];
        out.extend(parts);
        out.push(raw(")"));
        out
    };
    let quoted = |value: Expr| vec![raw("\""), hole(value), raw("\"")];
    let written_as = |name: &str, value: Expr| -> Option<Vec<LitPart>> {
        Some(match part(name)? {
            Shown::Quoted if name == "String" => quoted(value),
            Shown::Quoted => called(name, quoted(value)),
            Shown::Bare if !matches!(name, "Int" | "Float") => called(name, vec![hole(value)]),
            Shown::Bare | Shown::Shape(_) => vec![hole(value)],
        })
    };
    fn named(t: &TypeExpr) -> Option<&str> {
        match t {
            TypeExpr::Named { name, generics, .. } if generics.is_empty() => Some(name),
            _ => None,
        }
    }
    let mut derived: BTreeMap<&'a str, (Option<Expr>, Vec<&'a str>)> = BTreeMap::new();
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
            let mut parts = Vec::new();
            for f in fields {
                let f = named(f)?;
                if let Some(Shown::Shape(s)) = part(f) {
                    reached.push(s);
                }
                if !parts.is_empty() {
                    parts.push(raw(" & "));
                }
                let value = var(product).part(f);
                // Among others, a part is told by its name.
                let label = raw(&format!("{} = ", written_name(plain_name(f))));
                match part(f)? {
                    Shown::Quoted if f != "String" => {
                        parts.push(label);
                        parts.extend(quoted(value));
                    }
                    Shown::Bare if !matches!(f, "Int" | "Float") => {
                        parts.push(label);
                        parts.push(hole(value));
                    }
                    _ => parts.extend(written_as(f, value)?),
                }
            }
            Some(called(product, parts))
        };
        let body = match body {
            TypeExpr::Union { variants, .. } => variants
                .iter()
                .map(|v| {
                    let v = named(v)?;
                    let bare = || vec![raw(written_name(plain_name(v)))];
                    // A case of several refusals is the refusal itself: it
                    // shows as that refusal would alone (`AOrB2` of a text).
                    let refusal = v.strip_prefix(*name).filter(|i| i.parse::<i64>().is_ok());
                    let parts = match defs.get(v).map(|(_, b)| *b) {
                        Some(TypeExpr::Named { name: one, .. })
                            if refusal.is_some()
                                && matches!(part(one), Some(Shown::Quoted | Shown::Bare)) =>
                        {
                            vec![hole(var(v))]
                        }
                        None => bare(),
                        Some(TypeExpr::Named { name: unit, .. }) if unit == "Unit" => bare(),
                        Some(TypeExpr::Product { fields, .. }) => built(v, fields, &mut reached)?,
                        Some(_) => {
                            if let Some(Shown::Shape(s)) = part(v) {
                                reached.push(s);
                            }
                            written_as(v, var(v))?
                        }
                    };
                    Some(arm(ty(v), phrase(parts)))
                })
                .collect::<Option<Vec<_>>>()
                .map(|arms| var(name).told(arms)),
            TypeExpr::Product { fields, .. } => built(name, fields, &mut reached).map(phrase),
            _ => None,
        };
        if body.is_some() {
            queue.extend(reached.iter().copied());
        }
        derived.insert(name, (body, reached));
    }
    // A shape shows only when every shape it reaches does.
    loop {
        let unshown: Vec<&str> = derived
            .iter()
            .filter(|(_, (body, reached))| {
                body.is_some()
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
        .filter_map(|(name, (body, _))| {
            Some(Derived {
                type_index: defs[name].0,
                items: vec![passage(vec![ty(name)], ty("String"), body?)],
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
    // A passage of any type may compare its values (`Contains` those of a
    // `List(T)`), or ask one that does: what it is given is compared.
    let mut comparing: BTreeSet<&str> = BTreeSet::new();
    let mut asking = Vec::new();
    for item in items {
        let Item::Function(f) = item else { continue };
        if f.generic_params.is_empty() {
            continue;
        }
        let name = f.receiver.as_ref().filter(|_| f.name.name == "Self");
        let name = name.unwrap_or(&f.name).name.as_str();
        let mut own = Targets::default();
        f.body.exprs.iter().for_each(|e| own.collect(e, &shapes));
        let is_any = |of: &String| {
            newtypes.contains_key(of.as_str())
                || f.generic_params.iter().any(|g| g.name.name == *of)
        };
        if own.compared.iter().any(is_any) {
            comparing.insert(name);
        } else {
            asking.push((name, f));
        }
    }
    let asks = |f: &FunctionDef, comparing: &BTreeSet<&str>| {
        let mut asks = |e: &Expr| comparing.contains(e.built_by());
        f.body.exprs.iter().any(|e| any_within(e, &mut asks))
    };
    while let Some(at) = asking.iter().position(|(_, f)| asks(f, &comparing)) {
        comparing.insert(asking.swap_remove(at).0);
    }
    for (i, item) in items.iter().enumerate() {
        if let (Item::Function(f), true) = (item, written(i)) {
            for e in &f.body.exprs {
                any_within(e, &mut |e| {
                    if comparing.contains(e.built_by()) {
                        targets.compared.extend(names_in_value(e));
                    }
                    false
                });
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
    // Nothing, or a name for a type that holds nothing.
    let payload_less = |v: &str| {
        let mut of = v;
        for _ in 0..defs.len() {
            match defs.get(of) {
                None => return of == v || of == "Unit",
                Some((_, body)) => match body.simple_name() {
                    Some(name) => of = name,
                    None => return false,
                },
            }
        }
        false
    };
    let mut derived: BTreeMap<&str, (Option<Expr>, Vec<&str>)> = BTreeMap::new();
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
        let side = |n: &str| var(name).part(n);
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
                .and_then(|fields| {
                    fields.iter().rev().fold(None, |rest, f| {
                        let same = side("1").part(f).with("Eq", vec![side("2").part(f)]);
                        Some(match rest {
                            None => same,
                            Some(rest) => same.told(vec![
                                arm(ty("False"), make("False", vec![])),
                                arm(ty("True"), rest),
                            ]),
                        })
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
                                let is = |o: &&str| {
                                    let same = if o == v { "True" } else { "False" };
                                    arm(ty(o), make(same, vec![]))
                                };
                                let arms = vs.iter().map(is).collect();
                                return Some(arm(ty(v), side("2").told(arms)));
                            }
                            reach(by_name(v, &defs, &newtypes, &mut vec![]))?;
                            let held = |o: &&str| MatchArm {
                                return_ty: of("Option", vec![ty(v)]),
                                ..arm(
                                    ty(o),
                                    match o == v {
                                        true => var(o).to("Some"),
                                        false => make("None", vec![]),
                                    },
                                )
                            };
                            let other = side("2").told(vs.iter().map(held).collect());
                            Some(arm(ty(v), var(v).to("Some").with("Eq", vec![other])))
                        })
                        .collect::<Option<Vec<_>>>()
                })
                .map(|arms| side("1").told(arms)),
            _ => None,
        };
        if body.is_some() {
            queue.extend(reached.iter().copied());
        }
        derived.insert(name, (body, reached));
    }
    // A shape compares only when every shape it reaches does.
    loop {
        let unequal: Vec<&str> = derived
            .iter()
            .filter(|(_, (body, reached))| {
                body.is_some()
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
        .filter_map(|(name, (body, _))| {
            Some(Derived {
                type_index: defs[name].0,
                items: vec![passage(vec![times(ty(name), 2)], ty("Eq"), body?)],
            })
        })
        .collect()
}
