//! What a library exports: the constructors declared at the top of its
//! `src/` as the functions of one WIT interface,
//! `canon:<package>/<package>` (docs/src/reference/packages.md § Using
//! a package without Canon).
//!
//! A constructor exports when its inputs and its result have a WIT
//! shape: a scalar, a string, a list, an option, a result, a product
//! (`record`), a union (`enum`, or `variant` where a variant carries a
//! payload) or a repetition (`tuple`); a newtype is its underlying type.
//! It is named after the type it constructs (`String * Style => Styled`
//! is `styled`), its inputs after their types; where that name is taken,
//! by a type of the interface or by another member of a constructor
//! family, after its inputs too (`styled-from-string-style`). One that
//! may block (it reaches a binding, or `Print`) is an
//! `async func`.
use crate::ast::{FunctionDef, Item, Module, TypeExpr};
use crate::loader::LoadResult;
use std::collections::{BTreeMap, HashMap, HashSet};

/// The interface of a library.
pub struct Library {
    /// The WIT path of each constructor it exports, by its piece: one that
    /// may block is lifted async.
    pub(crate) exports: Vec<(u32, String)>,
    /// Constructors left out, each with why.
    pub skipped: Vec<String>,
    pub(crate) wit: String,
}

/// A constructor the interface may list.
struct Candidate {
    piece: u32,
    constructed: String,
    /// The WIT name and type of each input.
    inputs: Vec<(String, String)>,
    result: Option<String>,
    blocking: bool,
}

impl Library {
    /// The library `loaded`, of the folder `package`. `Err` when that is no
    /// WIT name.
    pub fn new(loaded: &LoadResult, package: &str) -> Result<Library, String> {
        if !is_wit_id(package) {
            return Err(format!(
                "`{package}` is no WIT package name: a library's folder is named in kebab-case"
            ));
        }
        let module = &loaded.module;
        let type_defs = module
            .items
            .iter()
            .filter_map(|item| match item {
                Item::TypeDef(t) => Some((&t.name.name[..], &t.body)),
                Item::Function(_) => None,
            })
            .collect();
        let mut shapes = Shapes {
            type_defs,
            defs: BTreeMap::new(),
            owners: HashMap::new(),
            open: HashSet::new(),
        };
        let blocking_names = blocking_names(module);
        let mut skipped = Vec::new();
        let mut candidates = Vec::new();
        for item in &module.items[loaded.entry_items_start..] {
            let Item::Function(func) = item else { continue };
            if is_found(func) || is_made(&crate::checker::decl_key(func)) {
                continue;
            }
            match shapes.candidate(module, func, &blocking_names) {
                Some(Ok(c)) => candidates.push(c),
                Some(Err(why)) => skipped.push(why),
                None => {}
            }
        }
        let names = export_names(&candidates, &shapes.defs);
        let exports = candidates.iter().zip(&names).filter_map(|(c, name)| {
            let lifted = if c.blocking {
                "[async-lift]"
            } else {
                "[export]"
            };
            let path = format!("{lifted}canon:{package}/{package}#{}", name.as_ref()?);
            Some((c.piece, path))
        });
        Ok(Library {
            exports: exports.collect(),
            skipped,
            wit: interface(package, &shapes.defs, &candidates, &names),
        })
    }
}

/// What the laws of a file ask for stays inside.
fn is_found(f: &FunctionDef) -> bool {
    let inputs = f.params.iter().filter_map(|p| named_type_name(&p.ty));
    let names = inputs.chain(f.receiver.iter().map(|r| &r.name[..]));
    let mut names = names.chain([&f.name.name[..]]);
    names.any(|name| name.starts_with(crate::loader::FOUND))
}

fn named_type_name(ty: &TypeExpr) -> Option<&str> {
    match ty {
        TypeExpr::Named { name, .. } => Some(name),
        _ => None,
    }
}

/// The names a reach into which may block: every binding's, and the
/// builtin that waits.
fn blocking_names(ast: &Module) -> HashSet<String> {
    let mut names = HashSet::from(["Print".to_string()]);
    for item in &ast.items {
        if let Item::Function(f) = item {
            if f.extern_wasm.is_some() {
                names.insert(crate::checker::decl_key(f));
            }
        }
    }
    names
}

/// The WIT name of a Canon name: its kebab-case, past any module
/// qualifier.
fn wit_name(name: &str) -> Option<String> {
    let plain = crate::names::written(name.rsplit('.').next().unwrap_or(name));
    let mut kebab = String::new();
    let mut prev: Option<char> = None;
    for c in plain.chars() {
        if c.is_ascii_uppercase()
            && prev.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit())
        {
            kebab.push('-');
        }
        kebab.push(c.to_ascii_lowercase());
        prev = Some(c);
    }
    (is_wit_id(&kebab) && crate::bindgen::naming::kebab_to_pascal(&kebab) == plain).then_some(kebab)
}

/// A WIT identifier: lowercase words of letters and digits, each
/// starting with a letter, joined by `-`.
fn is_wit_id(s: &str) -> bool {
    s.split('-').all(|w| {
        w.chars().next().is_some_and(|c| c.is_ascii_lowercase())
            && w.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    })
}

/// Each candidate's WIT function name, `None` where two would share one.
fn export_names(candidates: &[Candidate], defs: &BTreeMap<String, String>) -> Vec<Option<String>> {
    let base: Vec<String> = candidates
        .iter()
        .map(|c| wit_name(&c.constructed).expect("a candidate's type has a WIT name"))
        .collect();
    let named: Vec<String> = candidates
        .iter()
        .zip(&base)
        .map(|(c, b)| {
            if base.iter().filter(|n| *n == b).count() == 1 && !defs.contains_key(b) {
                return b.clone();
            }
            let inputs: Vec<&str> = c.inputs.iter().map(|(n, _)| n.as_str()).collect();
            match inputs.is_empty() {
                true => format!("{b}-from-unit"),
                false => format!("{b}-from-{}", inputs.join("-")),
            }
        })
        .collect();
    named
        .iter()
        .map(|n| {
            (named.iter().filter(|m| *m == n).count() == 1 && !defs.contains_key(n))
                .then(|| n.clone())
        })
        .collect()
}

/// The library's WIT.
fn interface(
    package: &str,
    defs: &BTreeMap<String, String>,
    candidates: &[Candidate],
    names: &[Option<String>],
) -> String {
    let mut out = format!("package canon:{package};\n\ninterface {package} {{\n");
    for def in defs.values() {
        out.push_str(&format!("    {def}\n"));
    }
    for (c, name) in candidates.iter().zip(names) {
        let Some(name) = name else { continue };
        let params: Vec<String> = c.inputs.iter().map(|(n, t)| format!("%{n}: {t}")).collect();
        let result = c.result.iter().map(|t| format!(" -> {t}"));
        let kind = if c.blocking { "async func" } else { "func" };
        out.push_str(&format!(
            "    %{name}: {kind}({}){};\n",
            params.join(", "),
            result.collect::<String>()
        ));
    }
    out.push_str("}\n");
    out
}

/// Canon types spelled as WIT, the interface's types declared as met.
struct Shapes<'a> {
    type_defs: HashMap<&'a str, &'a TypeExpr>,
    /// Each declared type's definition, by its WIT name.
    defs: BTreeMap<String, String>,
    /// The Canon type each WIT name declares.
    owners: HashMap<String, String>,
    /// Types being declared, so a recursive one is refused.
    open: HashSet<String>,
}

impl Shapes<'_> {
    /// `func` as a candidate export: `None` when it is no constructor
    /// the interface lists (a command, a binding, a generic, a JSON
    /// key), `Err` when its inputs or result have no WIT shape.
    fn candidate(
        &mut self,
        ast: &Module,
        func: &FunctionDef,
        blocking_names: &HashSet<String>,
    ) -> Option<Result<Candidate, String>> {
        if !func.anonymous
            || func.extern_wasm.is_some()
            || !func.generic_params.is_empty()
            || crate::ast::message_shape(func).is_some()
        {
            return None;
        }
        let self_ctor = func.name.name == "Self" && func.receiver.is_some();
        let constructed = if self_ctor {
            func.receiver.as_ref()?.name.clone()
        } else {
            func.name.name.clone()
        };
        if !crate::ast::is_type_name(&constructed) || constructed == "JsonKey" {
            return None;
        }
        let surface = crate::checker::decl_key(func);
        let why = |what: String| Some(Err(format!("{surface}: {what}")));
        if wit_name(&constructed).is_none() {
            return why("its name has no WIT spelling".to_string());
        }
        let mut input_types: Vec<TypeExpr> = Vec::new();
        if !self_ctor {
            if let Some(r) = &func.receiver {
                input_types.push(named(&r.name));
            }
        }
        input_types.extend(func.params.iter().map(|p| p.ty.clone()));
        let mut inputs = Vec::new();
        // A capability carries nothing: the host fulfils the interface
        // it names, so the export takes no input for it.
        input_types.retain(|ty| !self.is_unit(ty));
        for ty in input_types {
            let Some(name) = named_type_name(&ty).and_then(wit_name) else {
                return why("an input is no named type".to_string());
            };
            if inputs.iter().any(|(n, _)| *n == name) {
                return why(format!("two inputs are named `{name}`"));
            }
            match self.wit(&ty) {
                Ok(t) => inputs.push((name, t)),
                Err(e) => return why(e),
            }
        }
        let result = if self.is_unit(&func.return_ty) {
            None
        } else {
            match self.wit(&func.return_ty) {
                Ok(t) => Some(t),
                Err(e) => return why(e),
            }
        };
        let item = Item::Function(func.clone());
        let blocking = crate::checker::reached_from(ast, &item)
            .iter()
            .any(|n| blocking_names.contains(n));
        Some(Ok(Candidate {
            piece: func.span.piece,
            constructed,
            inputs,
            result,
            blocking,
        }))
    }

    /// The name a chain of newtypes ends at.
    fn terminal<'t>(&'t self, ty: &'t TypeExpr) -> Option<&'t str> {
        let mut name = named_type_name(ty)?;
        while let Some(TypeExpr::Named {
            name: inner,
            generics,
            ..
        }) = self.type_defs.get(name)
        {
            if !generics.is_empty() {
                break;
            }
            name = inner;
        }
        Some(name)
    }

    fn is_unit(&self, ty: &TypeExpr) -> bool {
        self.terminal(ty) == Some("Unit")
    }

    /// `ty` spelled as WIT.
    fn wit(&mut self, ty: &TypeExpr) -> Result<String, String> {
        let scalar = match self.terminal(ty) {
            Some("Bool") => Some("bool"),
            Some("Byte" | "Int") => Some("s64"),
            Some("Float") => Some("f64"),
            Some("Html" | "Json" | "String") => Some("string"),
            _ => None,
        };
        if let Some(scalar) = scalar {
            return Ok(scalar.to_string());
        }
        let shown = crate::ast::type_expr_canonical(ty);
        let TypeExpr::Named { name, generics, .. } = ty else {
            return Err(format!("`{shown}` has no WIT shape"));
        };
        let arm = |s: &mut Self, t: &TypeExpr| -> Result<Option<String>, String> {
            match s.is_unit(t) {
                true => Ok(None),
                false => s.wit(t).map(Some),
            }
        };
        match (name.as_str(), generics.as_slice()) {
            ("List", [t]) => Ok(format!("list<{}>", self.wit(t)?)),
            ("Option", [t]) => Ok(format!("option<{}>", self.wit(t)?)),
            ("Result", [ok, err]) => Ok(match (arm(self, ok)?, arm(self, err)?) {
                (None, None) => "result".to_string(),
                (Some(o), None) => format!("result<{o}>"),
                (None, Some(e)) => format!("result<_, {e}>"),
                (Some(o), Some(e)) => format!("result<{o}, {e}>"),
            }),
            (_, []) => match self.type_defs.get(&name[..]).copied().cloned() {
                Some(alias @ TypeExpr::Named { .. }) => self.wit(&alias),
                Some(TypeExpr::Repeat { ty, count, .. }) => {
                    let part = self.wit(&ty)?;
                    Ok(format!("tuple<{}>", vec![part; count as usize].join(", ")))
                }
                Some(TypeExpr::Product { fields, .. }) => self.declare(name, |s| {
                    let mut parts = Vec::new();
                    for field in &fields {
                        let field_name = named_type_name(field)
                            .and_then(wit_name)
                            .ok_or_else(|| format!("a part of `{name}` has no WIT name"))?;
                        parts.push(format!("%{field_name}: {}", s.wit(field)?));
                    }
                    Ok(("record", parts))
                }),
                Some(TypeExpr::Union { variants, .. }) => self.declare(name, |s| {
                    let mut cases = Vec::new();
                    let mut payloads = false;
                    let mut names: Vec<String> = variants
                        .iter()
                        .filter_map(named_type_name)
                        .map(str::to_string)
                        .collect();
                    names.sort();
                    for v in names {
                        let case = wit_name(&v)
                            .ok_or_else(|| format!("a variant of `{name}` has no WIT name"))?;
                        let payload = match s.type_defs.get(&v[..]) {
                            Some(_) if !s.is_unit(&named(&v)) => Some(s.wit(&named(&v))?),
                            _ => None,
                        };
                        payloads |= payload.is_some();
                        cases.push(match payload {
                            Some(p) => format!("%{case}({p})"),
                            None => format!("%{case}"),
                        });
                    }
                    Ok((if payloads { "variant" } else { "enum" }, cases))
                }),
                _ => Err(format!("`{shown}` has no WIT shape")),
            },
            _ => Err(format!("`{shown}` has no WIT shape")),
        }
    }

    /// Declares Canon type `name` as the WIT type `body` builds (its
    /// keyword and parts), once, and names it.
    fn declare(
        &mut self,
        name: &str,
        body: impl FnOnce(&mut Self) -> Result<(&'static str, Vec<String>), String>,
    ) -> Result<String, String> {
        let wit = wit_name(name).ok_or_else(|| format!("`{name}` has no WIT name"))?;
        match self.owners.get(&wit) {
            Some(owner) if owner != name => {
                return Err(format!("`{name}` and `{owner}` share the WIT name `{wit}`"))
            }
            Some(_) if self.defs.contains_key(&wit) => return Ok(format!("%{wit}")),
            _ => {}
        }
        if !self.open.insert(name.to_string()) {
            return Err(format!("`{name}` is recursive, which WIT is not"));
        }
        self.owners.insert(wit.clone(), name.to_string());
        let built = body(self);
        self.open.remove(name);
        let (keyword, parts) = built?;
        self.defs.insert(
            wit.clone(),
            format!("{keyword} %{wit} {{ {} }}", parts.join(", ")),
        );
        Ok(format!("%{wit}"))
    }
}

fn named(name: &str) -> TypeExpr {
    TypeExpr::Named {
        name: name.to_string(),
        generics: vec![],
        span: Default::default(),
    }
}

/// Whether the compiler made `name`: no source writes a `0` before a capital.
fn is_made(name: &str) -> bool {
    let letters = name.as_bytes().windows(3);
    { letters }.any(|w| w[1] == b'0' && w[0].is_ascii_lowercase() && w[2].is_ascii_uppercase())
}
