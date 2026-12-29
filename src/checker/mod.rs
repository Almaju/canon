use crate::ast::*;
use crate::error::{CanonError, Span};
use crate::written::format_error;
use std::collections::{BTreeSet, HashMap, HashSet};

pub(crate) mod ruled;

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
            .filter_map(TypeExpr::simple_name)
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
                arm.return_ty
                    .iter()
                    .for_each(|ty| collect_type_names(ty, out));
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
                collect_type_names(p, out);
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
            Item::Function(f) => !f.params.iter().any(
                |p| matches!(p, TypeExpr::Named { name, .. } if functions.contains(name.as_str())),
            ),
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
            Item::Function(f) => items.push(Item::Function(ruled::written(f))),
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
    let path = f.extern_wasm.as_ref().map_or("", |external| &external.path);
    if path.starts_with("wasi:http/types@") && crate::loader::is_library(f.span.file) {
        return Item::TypeDef(TypeDef {
            name: f.name,
            generic_params: Vec::new(),
            body: TypeExpr::Function {
                generic_params: Vec::new(),
                params: f.params,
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
            for p in &func.params {
                collect_type_names(p, &mut out);
            }
            collect_type_names(&func.return_ty, &mut out);
            for e in &func.body.exprs {
                collect_expr_names(e, &mut out);
            }
            (func.name.name.clone(), out)
        }
        Item::TypeDef(td) => {
            let mut out = HashSet::new();
            collect_type_names(&td.body, &mut out);
            (td.name.name.clone(), out)
        }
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
