//! `canon doc` — the generated API reference
//! (docs/src/getting-started/building-and-running.md, § Doc).
//!
//! Canon has no comments, so there is no prose to extract: a Canon API
//! reference is the *declaration surface* and nothing else. That sounds
//! thinner than it is. Because the language has no methods — a "method
//! on `Map`" is just a constructor whose first input is a `Map` — the
//! interesting page for a type is the set of constructors that accept
//! it. That list is what a reader actually wants ("what can I pipe this
//! into?") and it is the one thing a hand-written page cannot keep
//! honest.
//!
//! Cross-linking is total. Every name is a type name, resolution is
//! global, and both shadowing and ambiguity are hard errors, so every
//! identifier in every rendered signature is an unambiguous link — no
//! path disambiguation, and the search index is a flat list.
//!
//! The model is built from a **raw** parse, deliberately: the loader's
//! `resolve_new_syntax` rewrites constructors into their codegen shape
//! (receiver set, name `Self`, `Unit` params stripped), which is not
//! what the source says. Docs render what was written.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::ast::{Expr, FormatLitPart, HtmlLitPart, Item, JsonLitPart, MatchArm, TypeExpr};
use crate::error::CanonError;
use crate::formatter::emit_type_expr;
use crate::lexer::Scanner;
use crate::loader::PRELUDE;
use crate::parser::Parser;

// ── Model ───────────────────────────────────────────────────────────────────

/// One source file's worth of API: the unit of navigation, named by its
/// path under `src/` with the extension dropped (`time/date.can` →
/// `time/date`).
pub struct ModuleDoc {
    pub path: String,
    /// Types whose definition lives here, alphabetically.
    pub types: Vec<String>,
}

/// A type's definition — the `Name = body` half. Absent for a type that
/// only ever appears as a constructor's result.
struct TypeDoc {
    /// Canonical rendering of the body, or `None` for a definition-less
    /// type.
    body: Option<TypeExpr>,
    /// The type's parameters, rendered in its head (`Map<K, V> = …`).
    params: Vec<String>,
    /// Every module declaring this name. Usually one; a structurally
    /// identical duplicate across files is one type, not a clash
    /// (`Length = Int` in both map.can and set.can), so it can be more.
    modules: BTreeSet<String>,
}

/// One constructor declaration, as written.
struct DeclDoc {
    /// The constructed type — the declaration's name.
    name: String,
    /// Inputs, left to right. The first is what a call pipes in.
    inputs: Vec<TypeExpr>,
    return_ty: TypeExpr,
    /// The declaration's type parameters (`K`, `V`), which name no type.
    generics: Vec<String>,
    module: String,
    /// The body, as written, dedented: in a language without comments,
    /// the few lines that say what the constructor does.
    body: String,
}

/// One test, read as an example: Canon has no comments, so a package's
/// `*_test.can` files are the worked examples its reference can show.
/// A test is `Name = TestResult` plus `Unit => Name { … }`; the name
/// reads as a sentence (`StyledWrapsTextInEscapes`) and captions the
/// body, which appears on the page of every type it names.
struct ExampleDoc {
    name: String,
    caption: String,
    /// The constructor's body, as written, dedented, its assertion read
    /// as an equation (`example_source`).
    body: String,
    /// The type whose page shows the example — its subject — or, for a
    /// name that starts with no type, every type of this package it names.
    refs: BTreeSet<String>,
    /// Every type of this package the body names.
    mentions: BTreeSet<String>,
}

/// Everything `canon doc` renders for one package.
pub struct Api {
    pub package: String,
    pub modules: Vec<ModuleDoc>,
    types: BTreeMap<String, TypeDoc>,
    decls: Vec<DeclDoc>,
    examples: Vec<ExampleDoc>,
}

impl Api {
    /// Type names with a page, alphabetically — the package's whole
    /// reserved-name surface.
    pub fn type_names(&self) -> impl Iterator<Item = &String> {
        self.types.keys()
    }

    /// How many tests the package's reference shows as examples.
    pub fn example_count(&self) -> usize {
        self.examples.len()
    }
}

/// `StyledWrapsTextInEscapes` → `Styled wraps text in escapes`: a word
/// starts at each uppercase letter that follows a lowercase letter or
/// digit, and every word but the first is lowercased.
fn caption(name: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    let chars: Vec<char> = name.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let starts_word = i == 0
            || (c.is_ascii_uppercase() && chars[i - 1].is_ascii_lowercase())
            || (c.is_ascii_uppercase() && chars[i - 1].is_ascii_digit());
        if starts_word {
            words.push(String::new());
        }
        words.last_mut().expect("a word is open").push(c);
    }
    words
        .iter()
        .enumerate()
        .map(|(i, w)| {
            if i == 0 {
                w.clone()
            } else {
                w.to_ascii_lowercase()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The type names an expression mentions: constructors, piped
/// constructors and methods, and bare identifiers — which in Canon
/// name a value by its type.
fn expr_names(expr: &Expr, out: &mut BTreeSet<String>) {
    match expr {
        Expr::Ident(id) => {
            out.insert(id.name.clone());
        }
        Expr::Constructor { name, args, .. } => {
            out.insert(name.name.clone());
            args.iter().for_each(|a| expr_names(a, out));
        }
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } => {
            out.insert(method.name.clone());
            expr_names(receiver, out);
            args.iter().for_each(|a| expr_names(a, out));
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            expr_names(scrutinee, out);
            for MatchArm { param_ty, body, .. } in arms {
                collect_type_names(param_ty, out);
                body.exprs.iter().for_each(|e| expr_names(e, out));
            }
        }
        Expr::Try { inner, .. } | Expr::Await { inner, .. } => expr_names(inner, out),
        Expr::Lambda { params, body, .. } => {
            params.iter().for_each(|p| collect_type_names(&p.ty, out));
            body.exprs.iter().for_each(|e| expr_names(e, out));
        }
        Expr::ProductValue { fields, .. } => fields.iter().for_each(|f| expr_names(f, out)),
        Expr::FieldAccess { receiver, .. } => expr_names(receiver, out),
        Expr::JsonLit { parts, .. } => {
            for p in parts {
                if let JsonLitPart::Interp(e) = p {
                    expr_names(e, out);
                }
            }
        }
        Expr::HtmlLit { parts, .. } => {
            for p in parts {
                if let HtmlLitPart::Interp(e) = p {
                    expr_names(e, out);
                }
            }
        }
        Expr::FormatLit { parts, .. } => {
            for p in parts {
                if let FormatLitPart::Interp(e) = p {
                    expr_names(e, out);
                }
            }
        }
        Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {}
    }
}

fn collect_type_names(ty: &TypeExpr, out: &mut BTreeSet<String>) {
    match ty {
        TypeExpr::Named { name, generics, .. } => {
            out.insert(name.clone());
            generics.iter().for_each(|g| collect_type_names(g, out));
        }
        TypeExpr::Union { variants, .. } => {
            variants.iter().for_each(|v| collect_type_names(v, out))
        }
        TypeExpr::Product { fields, .. } => fields.iter().for_each(|f| collect_type_names(f, out)),
        TypeExpr::Repeat { ty, .. } => collect_type_names(ty, out),
        TypeExpr::Function {
            params, return_ty, ..
        } => {
            params.iter().for_each(|p| collect_type_names(p, out));
            collect_type_names(return_ty, out);
        }
    }
}

/// A constructor body's source, the braces and one level of indentation
/// dropped.
fn body_source(source: &str, func: &crate::ast::FunctionDef) -> String {
    let raw = &source[func.body.span.start..func.body.span.end];
    let inner = raw
        .trim()
        .strip_prefix('{')
        .and_then(|r| r.strip_suffix('}'))
        .unwrap_or(raw);
    dedent(inner)
}

fn dedent(text: &str) -> String {
    text.trim_matches('\n')
        .lines()
        .map(|l| l.strip_prefix("    ").unwrap_or(l))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A test's body read as an example: the trailing `-> TestResult` is the
/// test's plumbing, not the example, so it goes; an `-> Eq(expected)`
/// before it becomes `= expected`, on the line its pipe held. What
/// remains is the expression and what it evaluates to.
fn example_source(source: &str, func: &crate::ast::FunctionDef) -> String {
    let Some(Expr::MethodCall {
        receiver: asserted,
        method,
        args,
        ..
    }) = func.body.exprs.last()
    else {
        return body_source(source, func);
    };
    if method.name != "TestResult" || !args.is_empty() {
        return body_source(source, func);
    }
    let open = source[func.body.span.start..]
        .find('{')
        .map_or(func.body.span.start, |i| func.body.span.start + i + 1);
    let text = match &**asserted {
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } if method.name == "Eq" && args.len() == 1 => {
            let line_start = source[..method.span.start].rfind('\n').map_or(0, |i| i + 1);
            let lead = &source[line_start..method.span.start];
            let expected = &source[args[0].span().start..args[0].span().end];
            let pipe_opens_line = lead.trim() == "->";
            let joint = if pipe_opens_line {
                format!("\n{}= ", &lead[..lead.len() - lead.trim_start().len()])
            } else {
                " = ".to_string()
            };
            format!("{}{joint}{expected}", &source[open..receiver.span().end])
        }
        _ => source[open..asserted.span().end].to_string(),
    };
    dedent(&text)
}

/// The examples in one test file: every `Unit => Name` whose `Name`
/// the file declares as a `TestResult` newtype.
fn examples_of(source: &str, items: &[Item]) -> Vec<ExampleDoc> {
    let tests: BTreeSet<&str> = items
        .iter()
        .filter_map(|item| match item {
            Item::TypeDef(td) if td.body.simple_name() == Some("TestResult") => {
                Some(td.name.name.as_str())
            }
            _ => None,
        })
        .collect();
    items
        .iter()
        .filter_map(|item| match item {
            Item::Function(f) if tests.contains(f.name.name.as_str()) => {
                let mut refs = BTreeSet::new();
                f.body.exprs.iter().for_each(|e| expr_names(e, &mut refs));
                refs.remove(f.name.name.as_str());
                Some(ExampleDoc {
                    name: f.name.name.clone(),
                    caption: caption(&f.name.name),
                    body: example_source(source, f),
                    mentions: refs.clone(),
                    refs,
                })
            }
            _ => None,
        })
        .collect()
}

/// PascalCase is the type namespace; camelCase names are binding-file
/// FFI aliases (the language spec, § Types-Only Canon) and declare no
/// type, so they carry no documentation.
fn is_type_name(name: &str) -> bool {
    crate::ast::is_type_name(name)
}

/// A constructor's inputs as the source wrote them. A multi-input
/// constructor parses its input product as a single `Product` param, so
/// flatten that one case back into a field per input.
fn decl_inputs(params: &[crate::ast::Param], receiver: Option<&str>) -> Vec<TypeExpr> {
    let mut inputs: Vec<TypeExpr> = Vec::new();
    if let Some(recv) = receiver {
        inputs.push(TypeExpr::Named {
            name: recv.to_string(),
            generics: Vec::new(),
            span: Default::default(),
        });
    }
    match params {
        [only] => match &only.ty {
            TypeExpr::Product { fields, .. } => inputs.extend(fields.iter().cloned()),
            ty => inputs.push(ty.clone()),
        },
        many => inputs.extend(many.iter().map(|p| p.ty.clone())),
    }
    inputs
}

/// Build the API model for a package: every `.can` file under `root`,
/// parsed independently and merged. A library has no entry, so
/// reference-following (`loader::load_module`) is the wrong tool — the
/// walk is the whole package by definition.
///
/// Only `src/` is walked. `bindgen/` is derived and shadowed by `src/`,
/// the same rule the loader applies. A `*_test.can` file is not a
/// module: its tests are the package's examples.
pub fn build(package: &str, root: &Path) -> Result<Api, (PathBuf, CanonError)> {
    let mut paths = Vec::new();
    collect_can_files(root, &mut paths);
    paths.sort();

    let mut types: BTreeMap<String, TypeDoc> = BTreeMap::new();
    let mut decls: Vec<DeclDoc> = Vec::new();
    let mut module_types: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    // A union's variants are types too, and a tag-only variant
    // (`Map = Empty + Node`, no `Empty = …` anywhere) is declared
    // nowhere else. Collected here and filed after the walk, so a
    // variant that *is* declared elsewhere keeps its own module.
    let mut variants: Vec<(String, String)> = Vec::new();
    let mut examples: Vec<ExampleDoc> = Vec::new();

    for path in &paths {
        let module = module_path(root, path);
        let source = fs::read_to_string(path).map_err(|e| {
            (
                path.clone(),
                CanonError::CheckError {
                    message: format!("could not read: {}", e),
                    span: Default::default(),
                },
            )
        })?;
        let items = (|| -> Result<Vec<Item>, CanonError> {
            let tokens = Scanner::new(&source).scan_tokens()?;
            Ok(Parser::new(tokens).parse()?.items)
        })()
        .map_err(|err| (path.clone(), err))?;

        if module.ends_with("_test") {
            examples.extend(examples_of(&source, &items));
            continue;
        }
        module_types.entry(module.clone()).or_default();
        for item in items {
            match item {
                Item::TypeDef(td) if is_type_name(&td.name.name) => {
                    if let TypeExpr::Union { variants: vs, .. } = &td.body {
                        for v in vs {
                            if let Some(n) = v.simple_name().filter(|n| is_type_name(n)) {
                                variants.push((n.to_string(), module.clone()));
                            }
                        }
                    }
                    let entry = types.entry(td.name.name.clone()).or_insert(TypeDoc {
                        body: None,
                        params: Vec::new(),
                        modules: BTreeSet::new(),
                    });
                    if entry.body.is_none() {
                        entry.params = td
                            .generic_params
                            .iter()
                            .map(|g| g.name.name.clone())
                            .collect();
                    }
                    entry.body.get_or_insert(td.body);
                    entry.modules.insert(module.clone());
                    module_types
                        .entry(module.clone())
                        .or_default()
                        .insert(td.name.name);
                }
                Item::Function(f) if is_type_name(&f.name.name) => {
                    types.entry(f.name.name.clone()).or_insert(TypeDoc {
                        body: None,
                        params: Vec::new(),
                        modules: BTreeSet::new(),
                    });
                    decls.push(DeclDoc {
                        body: body_source(&source, &f),
                        generics: f
                            .generic_params
                            .iter()
                            .map(|g| g.name.name.clone())
                            .collect(),
                        inputs: decl_inputs(&f.params, f.receiver.as_ref().map(|r| &*r.name)),
                        name: f.name.name,
                        return_ty: f.return_ty,
                        module: module.clone(),
                    });
                }
                _ => {}
            }
        }
    }

    for (name, module) in variants {
        if !types.contains_key(&name) {
            types.insert(
                name.clone(),
                TypeDoc {
                    body: None,
                    params: Vec::new(),
                    modules: BTreeSet::from([module.clone()]),
                },
            );
            module_types.entry(module).or_default().insert(name);
        }
    }

    // A type with no definition of its own still needs a home: file it
    // under the module that constructs it.
    for decl in &decls {
        if let Some(t) = types.get_mut(&decl.name) {
            if t.modules.is_empty() {
                t.modules.insert(decl.module.clone());
                module_types
                    .entry(decl.module.clone())
                    .or_default()
                    .insert(decl.name.clone());
            }
        }
    }

    let modules = module_types
        .into_iter()
        .map(|(path, types)| ModuleDoc {
            path,
            types: types.into_iter().collect(),
        })
        .collect();

    // An example belongs to the type its name starts with — a test is
    // named for what it asserts (`MapKeysSorted` is about `Map`), and
    // that reading keeps a test that merely pipes through `Json` off
    // the `Json` page. A name that starts with no type of the package
    // falls back to every type it mentions, the prelude's `Eq` and
    // `TestResult` excluded.
    for e in &mut examples {
        e.mentions.retain(|n| types.contains_key(n));
        let subject = types
            .keys()
            .filter(|t| {
                e.name
                    .strip_prefix(t.as_str())
                    .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase()))
            })
            .max_by_key(|t| t.len())
            .cloned();
        match subject {
            Some(t) => e.refs = BTreeSet::from([t]),
            None => e.refs.retain(|n| types.contains_key(n)),
        }
    }
    examples.sort_by(|a, b| a.caption.cmp(&b.caption));

    Ok(Api {
        package: package.to_string(),
        modules,
        types,
        decls,
        examples,
    })
}

fn collect_can_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_can_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "can") {
            out.push(path);
        }
    }
}

/// `<root>/time/date.can` → `time/date`.
fn module_path(root: &Path, file: &Path) -> String {
    let rel = file.strip_prefix(root).unwrap_or(file);
    let s = rel.to_string_lossy().replace('\\', "/");
    s.strip_suffix(".can").unwrap_or(&s).to_string()
}

// ── Signature rendering ─────────────────────────────────────────────────────

/// Whether a call site needs the `?` that unwraps the result.
fn is_fallible(ty: &TypeExpr) -> bool {
    matches!(ty, TypeExpr::Named { name, .. } if name == "Result")
}

/// The declaration form, as the source writes it: `Map * Key =>
/// Contains`, or `Unit => Now` for a nullary constructor.
fn declaration_form(decl: &DeclDoc) -> String {
    let inputs = if decl.inputs.is_empty() {
        "Unit".to_string()
    } else {
        decl.inputs
            .iter()
            .map(emit_type_expr)
            .collect::<Vec<_>>()
            .join(" * ")
    };
    format!("{} => {}", inputs, emit_type_expr(&decl.return_ty))
}

/// A type's name with its parameters (`Map<K, V>`).
fn type_head(name: &str, params: &[String]) -> String {
    if params.is_empty() {
        name.to_string()
    } else {
        format!("{name}<{}>", params.join(", "))
    }
}

/// A type expression's head name, its arguments aside (`Map` of
/// `Map<K, V>`).
fn head(ty: &TypeExpr) -> Option<&str> {
    match ty {
        TypeExpr::Named { name, .. } => Some(name),
        _ => None,
    }
}

/// A command's message: the one input beside the type the declaration
/// gives back (`Map * Insert => Map` → `Insert`). The language spec,
/// § Functions: a command is applied by piping the value into it.
fn command_message(decl: &DeclDoc) -> Option<&TypeExpr> {
    let [a, b] = decl.inputs.as_slice() else {
        return None;
    };
    match (head(a) == Some(&decl.name), head(b) == Some(&decl.name)) {
        (true, false) => Some(b),
        (false, true) => Some(a),
        _ => None,
    }
}

/// The call form, as a user writes it: values flow through the pipe and
/// the remaining inputs sit in the parens (CLAUDE.md, § canonical call
/// form). A fallible result takes the `?` that unwraps it. A command
/// pipes into its message, the parens holding the message value.
fn call_form(decl: &DeclDoc) -> String {
    let fallible = if is_fallible(&decl.return_ty) {
        "?"
    } else {
        ""
    };
    if let Some(message) = command_message(decl) {
        let message = emit_type_expr(message);
        return format!("{} -> {message}({message}){fallible}", decl.name);
    }
    match decl.inputs.split_first() {
        None => format!("{}(){}", decl.name, fallible),
        Some((first, [])) => format!("{} -> {}{}", emit_type_expr(first), decl.name, fallible),
        Some((first, rest)) => format!(
            "{} -> {}({}){}",
            emit_type_expr(first),
            decl.name,
            rest.iter()
                .map(emit_type_expr)
                .collect::<Vec<_>>()
                .join(" * "),
            fallible
        ),
    }
}

// ── HTML ────────────────────────────────────────────────────────────────────

fn escape_into(c: char, out: &mut String) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        _ => out.push(c),
    }
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        escape_into(c, &mut out);
    }
    out
}

/// Escape `sig` for HTML, linking every identifier run that names a
/// documented type. Total by construction: names are global and
/// unambiguous, so an identifier either is a type in this package or is
/// a primitive with no page.
fn linkify(sig: &str, api: &Api, root: &str) -> String {
    let mut out = String::with_capacity(sig.len());
    let mut ident = String::new();
    let flush = |ident: &mut String, out: &mut String| {
        if ident.is_empty() {
            return;
        }
        if api.types.contains_key(ident.as_str()) {
            out.push_str(&format!(
                "<a href=\"{}type/{}.html\">{}</a>",
                root, ident, ident
            ));
        } else {
            out.push_str(&escape(ident));
        }
        ident.clear();
    };
    for c in sig.chars() {
        if c.is_ascii_alphanumeric() {
            ident.push(c);
        } else {
            flush(&mut ident, &mut out);
            escape_into(c, &mut out);
        }
    }
    flush(&mut ident, &mut out);
    out
}

/// The page shell every page shares: the sidebar (module tree) and the
/// search box the flat index feeds. `site` is the path from the page to
/// the site index when the package is rendered as part of one.
fn page(api: &Api, root: &str, site: Option<&str>, title: &str, body: &str) -> String {
    let up = site
        .map(|s| format!("<a class=\"up\" href=\"{s}index.html\">&#8592; all packages</a>\n"))
        .unwrap_or_default();
    let mut nav = String::new();
    for m in &api.modules {
        nav.push_str(&format!(
            "<li><a href=\"{}module/{}.html\">{}</a></li>",
            root,
            m.path,
            escape(&m.path)
        ));
    }
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{doctitle}</title>\n\
         <link rel=\"stylesheet\" href=\"{root}style.css\">\n</head>\n<body>\n\
         <aside class=\"side\">\n{up}\
         <a class=\"brand\" href=\"{root}index.html\"><b>&#10033;</b> {pkg}</a>\n\
         <input class=\"search\" type=\"search\" placeholder=\"Search types…\" \
         aria-label=\"Search types\" autocomplete=\"off\">\n\
         <ul class=\"results\" hidden></ul>\n\
         <div class=\"sec\">Modules</div>\n<ul class=\"tree\">{nav}</ul>\n\
         </aside>\n<main class=\"main\">{body}</main>\n\
         <script src=\"{root}search.js\"></script>\n</body>\n</html>\n",
        doctitle = if title == api.package {
            escape(title)
        } else {
            format!("{} — {}", escape(title), escape(&api.package))
        },
        pkg = escape(&api.package),
        root = root,
        up = up,
        nav = nav,
        body = body,
    )
}

/// How a declaration list spells each entry.
#[derive(Clone, Copy, PartialEq)]
enum Form {
    /// `Map -> Insert(Key * Value)` — how a user reaches it.
    Call,
    /// `Insert<K, V> * Map<K, V> => Map<K, V>` — how it is declared.
    Declaration,
    /// The declaration with its body: the code is the explanation.
    Definition,
}

/// One list of declarations, rendered as signatures with the defining
/// module alongside.
fn decl_list(api: &Api, root: &str, heading: &str, decls: &[&DeclDoc], form: Form) -> String {
    if decls.is_empty() {
        return String::new();
    }
    // Wherever ordering is discretionary, Canon sorts (CLAUDE.md,
    // § Key conventions). A reader looking a constructor up should not
    // have to know which file it lives in.
    let mut decls = decls.to_vec();
    decls.sort_by(|a, b| (&a.name, &a.module).cmp(&(&b.name, &b.module)));

    let mut out = format!("<h2>{}</h2>\n<ul class=\"decls\">", escape(heading));
    for d in &decls {
        // In call form the constructor's name already spells the plain
        // result, so only a wrapped or generic one (`Result<File,
        // IoError>`, `Option<Value>`) is worth repeating.
        let ret = &emit_type_expr(&d.return_ty);
        let sig = if form == Form::Call {
            let mut s = call_form(d);
            if ret != &d.name {
                s.push_str(" → ");
                s.push_str(ret);
            }
            s
        } else {
            declaration_form(d)
        };
        let sig = if form == Form::Definition {
            format!("{sig} {{\n{}\n}}", indent(&d.body))
        } else {
            sig
        };
        out.push_str(&format!(
            "<li><code class=\"sig\">{}</code>\
             <span class=\"meta\"><a href=\"{}module/{}.html\">{}</a></span></li>",
            linkify(&sig, api, root),
            root,
            d.module,
            escape(&d.module)
        ));
    }
    out.push_str("</ul>\n");
    out
}

fn indent(text: &str) -> String {
    text.lines()
        .map(|l| {
            if l.is_empty() {
                String::new()
            } else {
                format!("    {l}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The package's unions that list `name` among their variants.
fn unions_of<'a>(api: &'a Api, name: &str) -> Vec<(&'a String, &'a TypeDoc)> {
    api.types
        .iter()
        .filter(|(_, t)| match &t.body {
            Some(TypeExpr::Union { variants, .. }) => {
                variants.iter().any(|v| v.simple_name() == Some(name))
            }
            _ => false,
        })
        .collect()
}

/// A union variant with no definition and no constructor of its own
/// (`Red` of `Style`): a tag, whose whole story is its union's.
fn is_tag(api: &Api, name: &str) -> bool {
    api.types.get(name).is_some_and(|t| t.body.is_none())
        && !api.decls.iter().any(|d| d.name == name)
        && !unions_of(api, name).is_empty()
}

/// `Name = body`, linkified.
fn definition(api: &Api, root: &str, name: &str, doc: &TypeDoc) -> Option<String> {
    doc.body.as_ref().map(|ty| {
        format!(
            "{} = {}",
            escape(&type_head(name, &doc.params)),
            linkify(&emit_type_expr(ty), api, root)
        )
    })
}

fn type_page(api: &Api, site: Option<&str>, name: &str, doc: &TypeDoc) -> String {
    let root = "../";
    let site = site.map(|s| format!("{root}{s}"));
    let mut body = format!(
        "<h1><span class=\"kind\">type</span> {}</h1>\n",
        escape(name)
    );

    let modules: Vec<String> = doc
        .modules
        .iter()
        .map(|m| format!("<a href=\"{}module/{}.html\">{}</a>", root, m, escape(m)))
        .collect();
    if !modules.is_empty() {
        body.push_str(&format!(
            "<p class=\"meta\">declared in {}</p>\n",
            modules.join(", ")
        ));
    }

    for (union, udoc) in unions_of(api, name) {
        body.push_str(&format!(
            "<p class=\"meta\">a variant of <a href=\"{root}type/{union}.html\">{union}</a></p>\n\
             <pre class=\"def\"><code>{}</code></pre>\n",
            definition(api, root, union, udoc).unwrap_or_default()
        ));
    }

    if let Some(ty) = &doc.body {
        body.push_str(&format!(
            "<pre class=\"def\"><code>{}</code></pre>\n",
            definition(api, root, name, doc).unwrap_or_default()
        ));
        let parts = match ty {
            TypeExpr::Union { variants, .. } => Some(("Variants", variants)),
            TypeExpr::Product { fields, .. } => Some(("Fields", fields)),
            _ => None,
        };
        if let Some((heading, parts)) = parts {
            body.push_str(&format!("<h2>{}</h2>\n<ul class=\"decls\">", heading));
            for p in parts {
                body.push_str(&format!(
                    "<li><code class=\"sig\">{}</code></li>",
                    linkify(&emit_type_expr(p), api, root)
                ));
            }
            body.push_str("</ul>\n");
        }
    }

    // Constructors produce this type; the pipe menu consumes it. The
    // second is the list with no hand-written equivalent.
    // A command constructs its own receiver, so it belongs to the pipe
    // menu, not the constructor list.
    let pipes_in = |d: &DeclDoc| d.inputs.first().and_then(head) == Some(name);
    let is_command = |d: &DeclDoc| d.name == name && command_message(d).is_some();
    let constructors: Vec<&DeclDoc> = api
        .decls
        .iter()
        .filter(|d| d.name == name && !is_command(d))
        .collect();
    let piped: Vec<&DeclDoc> = api
        .decls
        .iter()
        .filter(|d| (d.name != name && pipes_in(d)) || is_command(d))
        .collect();
    let used: Vec<&DeclDoc> = api
        .decls
        .iter()
        .filter(|d| d.name != name && !pipes_in(d) && d.inputs.iter().any(|i| references(i, name)))
        .collect();

    body.push_str(&decl_list(
        api,
        root,
        "Constructors",
        &constructors,
        Form::Definition,
    ));
    body.push_str(&decl_list(api, root, "Pipes into", &piped, Form::Call));
    // A newtype passes wherever the type it names is taken: `Div = Html`
    // pipes into what an `Html` does.
    for alias in aliases(api, name) {
        let via: Vec<&DeclDoc> = api
            .decls
            .iter()
            .filter(|d| d.name != name && d.inputs.first().and_then(head) == Some(&alias))
            .collect();
        body.push_str(&decl_list(
            api,
            root,
            &format!("Pipes into, as {alias}"),
            &via,
            Form::Call,
        ));
    }
    body.push_str(&decl_list(
        api,
        root,
        "Also accepted by",
        &used,
        Form::Declaration,
    ));

    // The package's tests that name this type, each captioned by its
    // name: the worked examples a comment-free language still has.
    let examples: Vec<&ExampleDoc> = api
        .examples
        .iter()
        .filter(|e| e.refs.contains(name))
        .collect();
    if !examples.is_empty() {
        body.push_str("<h2>Examples</h2>\n");
        for e in examples {
            body.push_str(&format!(
                "<h3 class=\"ex\" id=\"{}\">{}</h3>\n<pre class=\"def\"><code>{}</code></pre>\n",
                e.name,
                escape(&e.caption),
                linkify(&e.body, api, root)
            ));
        }
    }

    // A tag has nothing else to show: point at the examples it appears in.
    if is_tag(api, name) {
        body.push_str(&example_links(api, root, "Appears in", |e| {
            e.mentions.contains(name)
        }));
    }
    page(api, root, site.as_deref(), name, &body)
}

/// Whether `name` appears anywhere inside `ty`, generics included.
fn references(ty: &TypeExpr, name: &str) -> bool {
    match ty {
        TypeExpr::Named {
            name: n, generics, ..
        } => n == name || generics.iter().any(|g| references(g, name)),
        TypeExpr::Union { variants, .. } => variants.iter().any(|v| references(v, name)),
        TypeExpr::Product { fields, .. } => fields.iter().any(|f| references(f, name)),
        TypeExpr::Repeat { ty, .. } => references(ty, name),
        TypeExpr::Function {
            params, return_ty, ..
        } => params.iter().any(|p| references(p, name)) || references(return_ty, name),
    }
}

// ── Paths ───────────────────────────────────────────────────────────────────

/// A map larger than this many types is a wall, not a picture: the
/// prelude's index goes without one.
const MAP_LIMIT: usize = 60;

/// One arrow of the map: a constructor taking `from` to build `to`, or,
/// `alias`, a newtype `from = to` passing wherever a `to` is taken.
struct Edge {
    from: String,
    to: String,
    alias: bool,
    /// How the arrow is written, shown on hover.
    titles: BTreeSet<String>,
}

/// The type a result names, its `Result`/`Option`/`Future` peeled.
fn peeled(ty: &TypeExpr) -> Option<&str> {
    match ty {
        TypeExpr::Named { name, generics, .. }
            if matches!(name.as_str(), "Future" | "Option" | "Result") =>
        {
            generics.first().and_then(peeled)
        }
        TypeExpr::Named { name, .. } => Some(name),
        _ => None,
    }
}

/// The newtypes `name` stands for, nearest first: `Div = Html` passes
/// wherever an `Html` is taken. The chain stops at a primitive, which
/// every scalar type erases to and which would say nothing.
fn aliases(api: &Api, name: &str) -> Vec<String> {
    let mut chain: Vec<String> = Vec::new();
    let mut cur = name;
    while let Some(next) = api
        .types
        .get(cur)
        .and_then(|t| t.body.as_ref())
        .and_then(|b| b.simple_name())
        .filter(|n| {
            !crate::checker::is_primitive_type_name(n)
                && *n != name
                && !chain.iter().any(|c| c == n)
        })
    {
        chain.push(next.to_string());
        cur = next;
    }
    chain
}

/// The package's paths, as columns of type names left to right and the
/// arrows between them: where a program starts (a primitive, `Unit`, a
/// type of another package, a newtype built from a literal), what the
/// package's constructors build from it, and where it arrives (a type
/// nothing in the package consumes). When the package has tests, a type
/// built from the package's own types that no test names is plumbing
/// (`TagEnd`, built from `Html` to place a class) and stays off the map:
/// the tests are the package's public face.
fn paths(api: &Api) -> Option<(Vec<Vec<String>>, Vec<Edge>)> {
    let outside = |ty: &TypeExpr| peeled(ty).is_none_or(|n| !api.types.contains_key(n));
    let built_from_outside = |t: &str| {
        let made: Vec<&DeclDoc> = api
            .decls
            .iter()
            .filter(|d| d.name == t && command_message(d).is_none())
            .collect();
        match api.types.get(t).and_then(|d| d.body.as_ref()) {
            _ if !made.is_empty() => made.iter().all(|d| d.inputs.iter().all(outside)),
            Some(TypeExpr::Product { fields, .. }) => fields.iter().all(outside),
            Some(body) => outside(body),
            None => false,
        }
    };
    let mut shown: BTreeSet<String> = api
        .types
        .keys()
        .filter(|t| {
            api.examples.is_empty()
                || built_from_outside(t)
                || api.examples.iter().any(|e| e.mentions.contains(*t))
        })
        .cloned()
        .collect();
    shown.retain(|t| !is_tag(api, t));
    for t in shown.clone() {
        shown.extend(aliases(api, &t));
    }

    let mut edges: BTreeMap<(String, String, bool), BTreeSet<String>> = BTreeMap::new();
    let mut arrow = |from: &str, to: &str, alias: bool, title: String| {
        if from != to {
            edges
                .entry((from.to_string(), to.to_string(), alias))
                .or_default()
                .insert(title);
        }
    };
    // A source the package does not declare (a primitive, another
    // package's type) is drawn; one of its own types the map leaves out
    // is plumbing, and so is the arrow from it.
    let drawn = |t: &str| shown.contains(t) || !api.types.contains_key(t);
    for d in &api.decls {
        let Some(to) = peeled(&d.return_ty).filter(|t| shown.contains(*t)) else {
            continue;
        };
        let call = call_form(d);
        let inputs: Vec<&TypeExpr> = match command_message(d) {
            Some(message) => vec![message],
            None => d.inputs.iter().collect(),
        };
        if inputs.is_empty() {
            arrow("Unit", to, false, call.clone());
        }
        for from in inputs.into_iter().filter_map(peeled) {
            if drawn(from) && !d.generics.iter().any(|g| g == from) {
                arrow(from, to, false, call.clone());
            }
        }
    }
    for t in &shown {
        if let Some(to) = aliases(api, t).first() {
            arrow(t, to, true, format!("{t} = {to}"));
        }
        // A product with no constructor of its own is built from its
        // fields.
        if let Some(TypeExpr::Product { fields, .. }) =
            api.types.get(t).and_then(|d| d.body.as_ref())
        {
            if !api.decls.iter().any(|d| &d.name == t) {
                for f in fields.iter().filter_map(peeled).filter(|f| drawn(f)) {
                    arrow(
                        f,
                        t,
                        false,
                        emit_type_expr(api.types[t].body.as_ref().unwrap()),
                    );
                }
            }
        }
    }

    // A type no arrow reaches or leaves has no path to show.
    let mut nodes: BTreeSet<String> = BTreeSet::new();
    for (from, to, _) in edges.keys() {
        nodes.insert(from.clone());
        nodes.insert(to.clone());
    }
    if nodes.len() > MAP_LIMIT || edges.is_empty() {
        return None;
    }

    // A cycle's closing arrow is left out, so the map reads left to
    // right: a depth-first walk from the sources drops each arrow back
    // into the path it is on.
    let outgoing = |n: &str| -> Vec<&String> {
        edges
            .keys()
            .filter(|(f, _, _)| f == n)
            .map(|(_, t, _)| t)
            .collect()
    };
    let has_incoming = |n: &str| edges.keys().any(|(_, t, _)| t == n);
    let mut kept: BTreeSet<(String, String)> = BTreeSet::new();
    let mut done: BTreeSet<String> = BTreeSet::new();
    let roots: Vec<&String> = nodes
        .iter()
        .filter(|n| !has_incoming(n))
        .chain(nodes.iter().filter(|n| has_incoming(n)))
        .collect();
    for root in roots {
        let mut stack: Vec<(String, usize)> = Vec::new();
        if done.insert(root.clone()) {
            stack.push((root.clone(), 0));
        }
        while let Some((n, i)) = stack.pop() {
            let next = outgoing(&n);
            if let Some(&to) = next.get(i) {
                stack.push((n.clone(), i + 1));
                if !stack.iter().any(|(s, _)| s == to) {
                    kept.insert((n.clone(), to.clone()));
                    if done.insert(to.clone()) {
                        stack.push((to.clone(), 0));
                    }
                }
            }
        }
    }

    // Each type sits one column right of its furthest source; a type
    // nothing consumes is an arrival, drawn in the last column.
    let mut layer: BTreeMap<&String, usize> = nodes.iter().map(|n| (n, 0)).collect();
    for _ in 0..nodes.len() {
        for (from, to) in &kept {
            let l = layer[from] + 1;
            if layer[to] < l {
                layer.insert(nodes.get(to).expect("a node"), l);
            }
        }
    }
    let last = layer.values().copied().max().unwrap_or(0);
    let mut columns: Vec<Vec<String>> = vec![Vec::new(); last + 1];
    for n in &nodes {
        let sink = has_incoming(n) && !kept.iter().any(|(f, _)| f == n);
        columns[if sink { last } else { layer[n] }].push(n.clone());
    }
    let edges = edges
        .into_iter()
        .filter(|((f, t, _), _)| kept.contains(&(f.clone(), t.clone())))
        .map(|((from, to, alias), titles)| Edge {
            from,
            to,
            alias,
            titles,
        })
        .collect();
    Some((columns, edges))
}

/// The paths as an SVG: one box per type, a link to its page when the
/// package documents it, columns left to right, a constructor an arrow
/// and a newtype a dashed one. Static: no script, the arrow's call form
/// in its `<title>`.
fn paths_svg(api: &Api, root: &str) -> String {
    let Some((columns, edges)) = paths(api) else {
        return String::new();
    };
    const ROW: usize = 30;
    const BOX: usize = 22;
    const GAP: usize = 96;
    const TOP: usize = 28;
    let width_of = |col: &Vec<String>| col.iter().map(|n| n.len()).max().unwrap_or(0) * 8 + 20;
    let rows = columns.iter().map(Vec::len).max().unwrap_or(0);
    let mut at: BTreeMap<&str, (usize, usize, usize)> = BTreeMap::new();
    let mut x = 1;
    for col in &columns {
        let w = width_of(col);
        let y0 = TOP + (rows - col.len()) * ROW / 2;
        for (i, n) in col.iter().enumerate() {
            at.insert(n, (x, y0 + i * ROW, w));
        }
        x += w + GAP;
    }
    let width = x - GAP + 1;
    let height = TOP + rows * ROW;

    let mut svg = format!(
        "<div class=\"map\"><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" \
         height=\"{height}\" viewBox=\"0 0 {width} {height}\" role=\"img\" \
         aria-label=\"Paths between the types of {pkg}\">\n\
         <defs><marker id=\"tip\" viewBox=\"0 0 8 8\" refX=\"8\" refY=\"4\" markerWidth=\"7\" \
         markerHeight=\"7\" orient=\"auto\"><path d=\"M0,0 L8,4 L0,8 z\"/></marker></defs>\n\
         <text class=\"head\" x=\"1\" y=\"14\">start from</text>\
         <text class=\"head\" x=\"{right}\" y=\"14\" text-anchor=\"end\">arrive at</text>\n",
        pkg = escape(&api.package),
        right = width - 1,
    );
    for e in &edges {
        let (fx, fy, fw) = at[e.from.as_str()];
        let (tx, ty, _) = at[e.to.as_str()];
        let (x1, y1, x2, y2) = (fx + fw, fy + BOX / 2, tx - 2, ty + BOX / 2);
        let mid = (x1 + x2) / 2;
        svg.push_str(&format!(
            "<path class=\"{}\" d=\"M{x1},{y1} C{mid},{y1} {mid},{y2} {x2},{y2}\" \
             marker-end=\"url(#tip)\"><title>{}</title></path>\n",
            if e.alias { "edge alias" } else { "edge" },
            escape(&e.titles.iter().cloned().collect::<Vec<_>>().join("\n"))
        ));
    }
    for (n, &(x, y, w)) in &at {
        let shape = format!(
            "<rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{BOX}\" rx=\"5\"/>\
             <text x=\"{}\" y=\"{}\" text-anchor=\"middle\">{}</text>",
            x + w / 2,
            y + 15,
            escape(n)
        );
        if api.types.contains_key(*n) {
            svg.push_str(&format!(
                "<a class=\"node\" href=\"{root}type/{n}.html\">{shape}</a>\n"
            ));
        } else {
            svg.push_str(&format!("<g class=\"node ext\">{shape}</g>\n"));
        }
    }
    svg.push_str("</svg></div>\n");
    format!(
        "<h2>Paths</h2>\n<p class=\"meta\">Where a program starts, what the package builds \
         from it, and where it arrives. An arrow is a constructor; a dashed one, a newtype \
         that passes where the type it names is taken.</p>\n{svg}"
    )
}

fn module_page(api: &Api, site: Option<&str>, module: &ModuleDoc) -> String {
    let depth = module.path.matches('/').count() + 1;
    let root = "../".repeat(depth);
    let site = site.map(|s| format!("{root}{s}"));
    let mut body = format!(
        "<h1><span class=\"kind\">module</span> {}</h1>\n",
        escape(&module.path)
    );
    if module.types.is_empty() {
        body.push_str("<p class=\"meta\">No types.</p>\n");
    } else {
        body.push_str("<h2>Types</h2>\n<ul class=\"index\">");
        for name in module.types.iter().filter(|n| !is_tag(api, n)) {
            body.push_str(&format!(
                "<li><a href=\"{}type/{}.html\">{}</a>{}</li>",
                root,
                name,
                escape(&type_head(
                    name,
                    api.types.get(name).map_or(&[][..], |t| &t.params)
                )),
                api.types
                    .get(name)
                    .and_then(|t| t.body.as_ref())
                    .map(|b| format!(
                        " <code class=\"sig\">= {}</code>",
                        linkify(&emit_type_expr(b), api, &root)
                    ))
                    .unwrap_or_default()
            ));
        }
        body.push_str("</ul>\n");
    }
    // The module's declarations with their bodies — what a file offers
    // and how, each name linking to the constructed type's page — then
    // the examples of its types.
    let declared: Vec<&DeclDoc> = api
        .decls
        .iter()
        .filter(|d| d.module == module.path)
        .collect();
    body.push_str(&decl_list(
        api,
        &root,
        "Declarations",
        &declared,
        Form::Definition,
    ));
    body.push_str(&example_links(api, &root, "Examples", |e| {
        e.refs.iter().any(|t| module.types.contains(t))
    }));
    page(api, &root, site.as_deref(), &module.path, &body)
}

/// A list of examples by caption, each linking to where it is shown.
fn example_links(
    api: &Api,
    root: &str,
    heading: &str,
    keep: impl Fn(&ExampleDoc) -> bool,
) -> String {
    let links: Vec<String> = api
        .examples
        .iter()
        .filter(|e| keep(e))
        .filter_map(|e| {
            e.refs.first().map(|owner| {
                format!(
                    "<li><a href=\"{root}type/{owner}.html#{}\">{}</a></li>",
                    e.name,
                    escape(&e.caption)
                )
            })
        })
        .collect();
    if links.is_empty() {
        return String::new();
    }
    format!(
        "<h2>{}</h2>\n<ul class=\"examples\">{}</ul>\n",
        escape(heading),
        links.concat()
    )
}

/// The package at a glance: each type with its definition and the
/// sentences its own tests assert, a tag folded into its union's line.
fn index_page(api: &Api, site: Option<&str>) -> String {
    let root = "";
    let mut body = format!(
        "<h1><span class=\"kind\">package</span> {}</h1>\n\
         <p class=\"meta\">{} types across {} modules, with {} examples from the \
         package's tests. Canon has no comments: each type is shown with its \
         definition and what its tests assert.</p>\n<p>{}</p>\n",
        escape(&api.package),
        api.types.len(),
        api.modules.len(),
        api.examples.len(),
        install(&api.package)
    );
    body.push_str(&paths_svg(api, root));

    body.push_str("<h2>Types</h2>\n<ul class=\"types\">");
    for (name, doc) in &api.types {
        if is_tag(api, name) {
            continue;
        }
        let link = format!(
            "<a href=\"type/{name}.html\">{}</a>",
            escape(&type_head(name, &doc.params))
        );
        let line = match &doc.body {
            Some(ty) => format!(
                "<code class=\"sig\">{link} = {}</code>",
                linkify(&emit_type_expr(ty), api, root)
            ),
            None => link,
        };
        // How a program reaches the type, in call form: its
        // constructors, or, for a message, the command it is piped as.
        let mut calls: Vec<String> = api
            .decls
            .iter()
            .filter(|d| match command_message(d) {
                Some(message) => head(message) == Some(name),
                None => &d.name == name,
            })
            .map(call_form)
            .collect();
        calls.sort();
        calls.dedup();
        let line = if calls.is_empty() {
            line
        } else {
            format!(
                "{line}<code class=\"sig calls\">{}</code>",
                linkify(&calls.join("\n"), api, root)
            )
        };
        let says: Vec<String> = api
            .examples
            .iter()
            .filter(|e| {
                e.refs.len() == 1 && e.refs.contains(name) && e.name.starts_with(name.as_str())
            })
            .map(|e| {
                format!(
                    "<li><a href=\"type/{name}.html#{}\">{}</a></li>",
                    e.name,
                    escape(&e.caption)
                )
            })
            .collect();
        body.push_str(&format!(
            "<li>{line}{}</li>",
            if says.is_empty() {
                String::new()
            } else {
                format!("<ul class=\"examples\">{}</ul>", says.concat())
            }
        ));
    }
    body.push_str("</ul>\n");
    page(api, root, site, &api.package, &body)
}

/// Dark-first, in the docs site's palette — the generated `canon`
/// reference is served under the docs deploy, so it has to look native
/// there. The light override keeps a standalone `canon doc` readable.
const STYLE_CSS: &str = r#"/* generated by `canon doc`; do not edit */
:root {
  --bg: #0a0a0a; --panel: #0e0e0f; --fg: #ededed; --body: #c9c9cf;
  --dim: #63636b; --line: #1e1e21; --line-hi: #2c2c31; --accent: #e8a24b;
  --sans: -apple-system, BlinkMacSystemFont, "Segoe UI", Inter, Roboto, Helvetica, Arial, sans-serif;
  --mono: ui-monospace, "SF Mono", "JetBrains Mono", Menlo, Consolas, monospace;
}
@media (prefers-color-scheme: light) {
  :root {
    --bg: #fdfdfc; --panel: #f5f5f2; --fg: #16161a; --body: #33333a;
    --dim: #77777f; --line: #e4e4e0; --line-hi: #d4d4cf; --accent: #9a6a10;
  }
}
* { box-sizing: border-box; }
body {
  margin: 0; background: var(--bg); color: var(--body);
  font: 15px/1.7 var(--sans); -webkit-font-smoothing: antialiased;
  display: grid; grid-template-columns: 17rem minmax(0, 1fr);
}
a { color: var(--accent); text-decoration: none; }
a:hover { text-decoration: underline; }
code, .sig, pre { font-family: var(--mono); }

.side {
  border-right: 1px solid var(--line); padding: 22px 14px 40px;
  height: 100vh; position: sticky; top: 0; overflow-y: auto; scrollbar-width: thin;
}
.brand {
  display: block; font-family: var(--mono); font-size: 15px; font-weight: 600;
  letter-spacing: .04em; color: var(--fg); padding: 4px 10px 16px;
}
.brand b { color: var(--accent); margin-right: .4em; }
.up { display: block; padding: 0 10px 8px; font-size: 12.5px; color: var(--dim); }
.search {
  width: 100%; background: var(--panel); color: var(--fg); border: 1px solid var(--line);
  border-radius: 7px; padding: 7px 10px; font: 13px/1.4 var(--sans); outline: none;
}
.search::placeholder { color: var(--dim); }
.search:focus { border-color: var(--accent); }
.sec {
  font-family: var(--mono); font-size: 11px; font-weight: 500; letter-spacing: .14em;
  text-transform: uppercase; color: var(--accent); margin: 18px 0 5px; padding: 0 10px;
}
.tree, .results { list-style: none; margin: 0; padding: 0; }
.tree li, .results li { margin: 1px 0; }
.tree a, .results a {
  display: block; border-radius: 6px; padding: 5px 10px;
  color: var(--dim); font-size: 13.5px; word-break: break-all;
}
.tree a:hover, .results a:hover {
  color: var(--fg); background: rgba(127, 127, 127, .12); text-decoration: none;
}
.results { margin-top: 8px; max-height: 60vh; overflow-y: auto; }

.main { padding: 56px 40px 96px; max-width: 62rem; min-width: 0; }
h1 { font-size: 30px; font-weight: 700; letter-spacing: -.03em; margin: 0 0 .4em; color: var(--fg); }
h2 {
  font-family: var(--mono); font-size: 11px; font-weight: 500; letter-spacing: .14em;
  text-transform: uppercase; color: var(--accent); margin: 2.4em 0 .6em;
}
.kind { color: var(--dim); font-weight: 400; }
h3.ex { font-size: 14px; font-weight: 600; color: var(--fg); margin: 1.6em 0 0; }
h3.ex + .def { margin-top: .5em; }
.meta { color: var(--dim); font-size: 13px; }

.def {
  margin: 1.4em 0; padding: 16px 20px; border: 1px solid var(--line-hi); border-radius: 12px;
  background: var(--panel); overflow-x: auto;
}
.def code { color: var(--fg); font-size: 13.5px; }
.decls, .index { list-style: none; margin: 0; padding: 0; }
.decls li, .index li {
  padding: 9px 2px; border-top: 1px solid var(--line);
  display: flex; gap: 1.5rem; justify-content: space-between; align-items: baseline;
}
.decls li:first-child, .index li:first-child { border-top: 0; }
.sig { color: var(--fg); font-size: 13.5px; white-space: pre-wrap; }
.types { list-style: none; margin: 0; padding: 0; }
.types > li { padding: 10px 2px; border-top: 1px solid var(--line); }
.types > li:first-child { border-top: 0; }
.calls { display: block; color: var(--dim); margin: 2px 0 0 1.2rem; }
.calls a { color: var(--body); }
.examples { list-style: none; margin: 4px 0 0; padding: 0 0 0 1.2rem; font-size: 13.5px; }
.examples li::before { content: "\2713  "; color: var(--dim); }
.map { overflow-x: auto; margin: .8em 0 0; }
.map svg { display: block; font: 12.5px var(--mono); }
.map .head { fill: var(--dim); font: 11px var(--mono); letter-spacing: .1em; text-transform: uppercase; }
.map rect { fill: var(--panel); stroke: var(--line-hi); }
.map .node text { fill: var(--fg); }
.map a.node:hover rect { stroke: var(--accent); }
.map .ext rect { fill: none; stroke-dasharray: 3 3; }
.map .ext text { fill: var(--dim); }
.map .edge { fill: none; stroke: var(--dim); stroke-opacity: .55; }
.map .edge:hover { stroke: var(--accent); stroke-opacity: 1; }
.map .alias { stroke-dasharray: 4 3; }
.map marker path { fill: var(--dim); }

@media (max-width: 52rem) {
  body { grid-template-columns: 1fr; }
  .side {
    height: auto; position: static; border-right: 0;
    border-bottom: 1px solid var(--line); padding: 14px 12px;
  }
  .main { padding: 32px 22px 72px; }
  h1 { font-size: 26px; }
  .decls li, .index li { flex-direction: column; gap: 2px; }
}
"#;

/// The search index plus the ~30 lines that filter it. Names are
/// globally unique, so the index is a flat array and matching is a
/// substring test — no scoring, no disambiguation.
fn search_js(api: &Api) -> String {
    let names: Vec<String> = api.types.keys().map(|n| format!("\"{}\"", n)).collect();
    format!(
        r#""use strict";
// generated by `canon doc`; do not edit
(function () {{
  const NAMES = [{names}];
  const root = document.currentScript.src.replace(/search\.js$/, "");
  const box = document.querySelector(".search");
  const out = document.querySelector(".results");
  if (!box || !out) return;
  box.addEventListener("input", function () {{
    const q = box.value.trim().toLowerCase();
    if (!q) {{ out.hidden = true; out.innerHTML = ""; return; }}
    const hits = NAMES.filter((n) => n.toLowerCase().includes(q)).slice(0, 40);
    out.innerHTML = hits
      .map((n) => `<li><a href="${{root}}type/${{n}}.html">${{n}}</a></li>`)
      .join("");
    out.hidden = hits.length === 0;
  }});
}})();
"#,
        names = names.join(", ")
    )
}

/// How a program gets `package`: the prelude is always there, any
/// other package is one `canon add` away.
fn install(package: &str) -> String {
    if package == PRELUDE {
        "<span class=\"meta\">the prelude — every program has it</span>".to_string()
    } else {
        format!("<code class=\"sig\">canon add {}</code>", escape(package))
    }
}

/// Render `api` into `out_dir`, returning the number of pages written.
pub fn render(api: &Api, out_dir: &Path) -> std::io::Result<usize> {
    // A stale page for a since-deleted type would linger and stay
    // reachable by URL, so the tree is rebuilt from empty.
    if out_dir.exists() {
        fs::remove_dir_all(out_dir)?;
    }
    render_into(api, out_dir, None)
}

fn render_into(api: &Api, out_dir: &Path, site: Option<&str>) -> std::io::Result<usize> {
    fs::create_dir_all(out_dir.join("type"))?;

    fs::write(out_dir.join("style.css"), STYLE_CSS)?;
    fs::write(out_dir.join("search.js"), search_js(api))?;
    fs::write(out_dir.join("index.html"), index_page(api, site))?;
    let mut pages = 1;

    for (name, doc) in &api.types {
        fs::write(
            out_dir.join("type").join(format!("{}.html", name)),
            type_page(api, site, name, doc),
        )?;
        pages += 1;
    }
    for module in &api.modules {
        let path = out_dir.join("module").join(format!("{}.html", module.path));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, module_page(api, site, module))?;
        pages += 1;
    }
    Ok(pages)
}

/// Render several packages as one site: each under `<out_dir>/<name>/`
/// with a link back up, and an index listing them. Returns the number
/// of pages written.
pub fn render_site(apis: &[Api], out_dir: &Path) -> std::io::Result<usize> {
    if out_dir.exists() {
        fs::remove_dir_all(out_dir)?;
    }
    fs::create_dir_all(out_dir)?;
    let mut pages = 1;
    for api in apis {
        let up = "../".repeat(api.package.matches('/').count() + 1);
        pages += render_into(api, &out_dir.join(&api.package), Some(&up))?;
    }
    fs::write(out_dir.join("style.css"), STYLE_CSS)?;
    fs::write(out_dir.join("search.js"), site_search_js(apis))?;
    fs::write(out_dir.join("index.html"), site_index_page(apis))?;
    Ok(pages)
}

/// The site index: every package with its size, and the search over
/// all of their types.
fn site_index_page(apis: &[Api]) -> String {
    let mut list = String::new();
    for api in apis {
        list.push_str(&format!(
            "<li><a href=\"{p}/index.html\">{p}</a> <span class=\"meta\">{t} type{ts}, {m} module{ms}</span> {i}</li>",
            p = escape(&api.package),
            i = install(&api.package),
            t = api.types.len(),
            ts = if api.types.len() == 1 { "" } else { "s" },
            m = api.modules.len(),
            ms = if api.modules.len() == 1 { "" } else { "s" },
        ));
    }
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>canon packages</title>\n\
         <link rel=\"stylesheet\" href=\"style.css\">\n</head>\n<body>\n\
         <aside class=\"side\">\n\
         <a class=\"brand\" href=\"index.html\"><b>&#10033;</b> packages</a>\n\
         <input class=\"search\" type=\"search\" placeholder=\"Search types…\" \
         aria-label=\"Search types\" autocomplete=\"off\">\n\
         <ul class=\"results\" hidden></ul>\n\
         <div class=\"sec\">Packages</div>\n<ul class=\"tree\">{tree}</ul>\n\
         </aside>\n<main class=\"main\">\
         <h1><span class=\"kind\">packages</span> canon</h1>\n\
         <p class=\"meta\">The prelude and the packages that ship beside it. Canon has no \
         comments, so each reference is the declaration surface: every type, what constructs \
         it, and what it pipes into.</p>\n\
         <h2>Packages</h2>\n<ul class=\"index\">{list}</ul>\n\
         </main>\n<script src=\"search.js\"></script>\n</body>\n</html>\n",
        tree = apis
            .iter()
            .map(|a| format!(
                "<li><a href=\"{p}/index.html\">{p}</a></li>",
                p = escape(&a.package)
            ))
            .collect::<String>(),
        list = list,
    )
}

/// The site-wide search index: `[package, type]` pairs, matched on the
/// type name and shown with the package they belong to.
fn site_search_js(apis: &[Api]) -> String {
    let entries: Vec<String> = apis
        .iter()
        .flat_map(|a| {
            a.types
                .keys()
                .map(move |n| format!("[\"{}\", \"{}\"]", a.package, n))
        })
        .collect();
    format!(
        r#""use strict";
// generated by `canon doc`; do not edit
(function () {{
  const ENTRIES = [{entries}];
  const root = document.currentScript.src.replace(/search\.js$/, "");
  const box = document.querySelector(".search");
  const out = document.querySelector(".results");
  if (!box || !out) return;
  box.addEventListener("input", function () {{
    const q = box.value.trim().toLowerCase();
    if (!q) {{ out.hidden = true; out.innerHTML = ""; return; }}
    const hits = ENTRIES.filter(([, n]) => n.toLowerCase().includes(q)).slice(0, 40);
    out.innerHTML = hits
      .map(([p, n]) => `<li><a href="${{root}}${{p}}/type/${{n}}.html">${{n}} <span class="meta">${{p}}</span></a></li>`)
      .join("");
    out.hidden = hits.length === 0;
  }});
}})();
"#,
        entries = entries.join(", ")
    )
}
