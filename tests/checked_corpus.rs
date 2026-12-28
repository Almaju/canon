//! What `canonc` finds wrong in a loaded program is what `canon` does, at
//! the same places: the programs of `tests/`, and the same ones with a name
//! put for another, a declaration written twice or left out, a value given
//! in too many or given to another.
//!
//! A place is the number of the declaration and, behind each dot, the
//! number of the piece in the one it is in: `4.2` is the second input of
//! the fourth declaration, and `4.0` its answer.

use canon::ast::*;
use canon::bindgen::{generate_from_path, EmittedFile};
use canon::checker::{capabilities, check_with_entry};
use canon::codegen::vendored_resolve;
use canon::error::Span;
use canon::loader;
use canon::packed::packed;
use canon::settled::settled;
use canon::syntax::{self, spans::numbered};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use wit_parser::Resolve;

/// Each argument is a program, in six files: what it imports, what it
/// declares, the names of its capabilities, those of what is an operation,
/// where each binding is with the function it names, and the project's WIT.
const MAIN: &str = r#"Capabilities & Fault & Faults & Imported & Lexicon & Mooring & Moorings & Operations & Own & Place & Program & Shelf from checked
Items from canonc
Library & Lore & Shape & Texts & Unread from interfaces

Bindings = List(Text)

Bindings -> Moorings
  Moorings = List(Mooring(Address = Text & Place)) then Moorings(Bindings = Skipped(Bindings & 2))
    when At(Bindings & 1) = Place & At(Bindings & 2) = Text
  Moorings = List(Mooring)() when At(Bindings & 1) = Nothing
  Moorings = List(Mooring)() when At(Bindings & 1) = Place & At(Bindings & 2) = Nothing

Lore & Paths -> Told | IoError | Unread
  Program = Program(
    Capabilities = Split(Separator = " " & Text = Text(Read(File = "{Text}.capabilities")))
    & Imported = Items(Parsed(Source = Text(Read(File = "{Text}.imported"))))
    & Lexicon = Lines(Text(Read(File = "target/tmp/checked_corpus/lexicon")))
    & Lore = Library(Lore & Texts = Texts(Text(Read(File = "{Text}.interfaces"))))
    & Moorings = Moorings(Bindings = Split(Separator = " " & Text = Text(Read(File = "{Text}.bindings"))))
    & Operations = Split(Separator = " " & Text = Text(Read(File = "{Text}.operations")))
    & Own = Items(Parsed(Source = Text(Read(File = "{Text}.own"))))
    & Shelf = Lines(Text(Read(File = "src/canon_packages.txt")))
  )
  Told = "" when First(Paths) = Nothing
  Told = "{Told(Program)}\u0000{Told(Lore & Paths = Skipped(Paths & 1))}" when First(Paths) = Text

Lore & Texts -> Shore | IoError | Unread
  Shore = Lore when First(Texts) = Nothing
  Shore = Shore(
    Lore = Library(Lore & Texts = List(Text(Read(File = "packages/canon/wit/wasi/{Text}.wit"))))
    & Texts = Skipped(Texts & 1)
  )
    when First(Texts) = Text

Paths = List(Text)

Program -> Told
  Told = Folded(
    Faults(Program)
    & Told = ""
    & (Fault & Told -> Told = "{Told}{Place(Fault)} {Message(Fault)}\n")
  )

Run -> 0 | 1 ! Environment & Output
  ! new Output = old Output then Told(Lore = Shore & Paths = Args(Environment))
  Shore = Shore(
    Lore = Map(Text & Shape)()
    & Texts = ("cli" then "clocks" then "filesystem" then "http" then "random" then "sockets")
  )

Shore = Lore

Text -> Texts
  Texts = List(Text) when Text != ""
  Texts = List(Text)() when Text = ""

Told = Text
"#;

/// `f` as `canonc` has every passage: its inputs one by one, under the type
/// it constructs, or free for an entry.
fn unified(f: &mut FunctionDef) {
    if f.name.name != "Self" {
        if let Some(first) = f.receiver.take() {
            let param = Param {
                ty: named(&first.name, first.span),
                span: first.span,
            };
            f.params.insert(0, param);
        }
    }
    answering(f);
    let inputs = std::mem::take(&mut f.params).into_iter();
    f.params = inputs
        .flat_map(|p| match p.ty {
            TypeExpr::Product { fields, .. } => fields,
            ty => vec![ty],
        })
        .map(|ty| Param {
            span: ty.span(),
            ty,
        })
        .collect();
}

/// Names `f` after what it answers.
fn answering(f: &mut FunctionDef) {
    let Some(TypeExpr::Named { name, .. }) = constructed_type_expr(&f.return_ty) else {
        return;
    };
    let span = f.name.span;
    let ident = |name: &str| Ident {
        name: name.to_string(),
        span,
    };
    let entry = entry_world_of(&f.return_ty).filter(|_| f.extern_wasm.is_none());
    (f.receiver, f.name) = match entry {
        Some(EntryWorld::Cli) => (None, ident("main")),
        Some(EntryWorld::Http) => (None, ident("Response")),
        None => (Some(ident(name)), ident("Self")),
    };
    // A page and a key are looked for under what they are from.
    if let ("Html" | "JsonKey", [Param { ty, .. }]) = (&name[..], &f.params[..]) {
        if let TypeExpr::Named { name: from, .. } = ty {
            let from = Ident {
                name: from.clone(),
                span: ty.span(),
            };
            (f.receiver, f.name, f.params) = (Some(from), ident(name), Vec::new());
        }
    }
}

fn named(name: &str, span: Span) -> TypeExpr {
    TypeExpr::Named {
        name: name.to_string(),
        generics: Vec::new(),
        span,
    }
}

/// `f` as a source writes it, for the packer: what a binding waits for is
/// its answer, and it has no body.
fn written(mut f: FunctionDef) -> FunctionDef {
    let from = f.receiver.take().filter(|_| f.name.name != "Self");
    f.params.extend(from.map(|r| Param {
        ty: named(&r.name, r.span),
        span: r.span,
    }));
    f.anonymous = true;
    if f.extern_wasm.as_ref().is_some_and(|e| e.is_async) {
        f.return_ty = TypeExpr::Named {
            name: "Future".to_string(),
            generics: vec![f.return_ty.clone()],
            span: f.return_ty.span(),
        };
    }
    f
}

#[derive(Default)]
struct Places(HashMap<u32, String>);

/// Where the type an answer constructs is.
fn made(ty: &TypeExpr, place: &str) -> String {
    match ty {
        TypeExpr::Named { name, generics, .. }
            if matches!(&name[..], "Option" | "Result") && !generics.is_empty() =>
        {
            made(&generics[0], &format!("{place}.1"))
        }
        _ => place.to_string(),
    }
}

/// The inputs `of` a passage, those written together one by one.
fn inputs<'a>(of: impl Iterator<Item = &'a TypeExpr>) -> Vec<TypeExpr> {
    let each = of.flat_map(|ty| match ty {
        TypeExpr::Product { fields, .. } => &fields[..],
        ty => std::slice::from_ref(ty),
    });
    each.cloned().collect()
}

impl Places {
    fn see(&mut self, span: &Span, place: &str) {
        self.0.insert(span.piece, place.to_string());
    }

    fn item(&mut self, item: &Item, place: &str) {
        match item {
            Item::TypeDef(t) => {
                self.see(&t.span, place);
                self.see(&t.name.span, place);
                self.see(&t.body.span(), place);
                let letters = t.generic_params.iter();
                letters.for_each(|g| self.see(&g.span, place));
                match &t.body {
                    TypeExpr::Union { variants: of, .. } | TypeExpr::Product { fields: of, .. } => {
                        self.types(of, place)
                    }
                    TypeExpr::Function {
                        params, return_ty, ..
                    } => {
                        self.types(&inputs(params.iter()), place);
                        self.ty(return_ty, &format!("{place}.0"));
                    }
                    body => self.ty(body, &format!("{place}.1")),
                }
            }
            Item::Function(f) => {
                let answer = format!("{place}.0");
                self.see(&f.span, place);
                self.ty(&f.return_ty, &answer);
                self.see(&f.name.span, &answer);
                f.receiver.iter().for_each(|r| {
                    let at = match &f.name.name[..] {
                        "Self" => made(&f.return_ty, &answer),
                        _ => format!("{place}.1"),
                    };
                    self.see(&r.span, &at)
                });
                for (n, p) in f.params.iter().enumerate() {
                    self.see(&p.span, &format!("{place}.{}", n + 1));
                    self.ty(&p.ty, &format!("{place}.{}", n + 1));
                }
                // One with no input is packed with a lone `Unit`.
                self.body(&f.body, place, f.params.len().max(1));
            }
        }
    }

    fn types(&mut self, types: &[TypeExpr], place: &str) {
        for (n, ty) in types.iter().enumerate() {
            self.ty(ty, &format!("{place}.{}", n + 1));
        }
    }

    fn ty(&mut self, ty: &TypeExpr, place: &str) {
        self.see(&ty.span(), place);
        match ty {
            TypeExpr::Named { generics, .. } => self.types(generics, place),
            TypeExpr::Repeat { ty, .. } => self.ty(ty, place),
            TypeExpr::Product { fields, .. } => self.types(fields, place),
            _ => {}
        }
    }

    fn body(&mut self, body: &Block, place: &str, before: usize) {
        self.see(&body.span, place);
        self.exprs(body.exprs.iter(), place, before);
    }

    fn exprs<'a>(&mut self, of: impl Iterator<Item = &'a Expr>, place: &str, before: usize) {
        for (n, e) in of.enumerate() {
            self.expr(e, &format!("{place}.{}", before + n + 1));
        }
    }

    /// Where what `place` holds goes on to: its last step.
    fn expr(&mut self, e: &Expr, place: &str) -> usize {
        let step = |n: usize| format!("{place}.{n}");
        match e {
            Expr::MethodCall {
                receiver,
                method,
                type_args,
                args,
                span,
                ..
            } => {
                let n = self.expr(receiver, place) + 1;
                self.see(span, &step(n));
                self.see(&method.span, &step(n));
                self.types(type_args, &step(n));
                self.given(args, &step(n));
                n
            }
            Expr::Match {
                scrutinee,
                arms,
                span,
            } => {
                let n = self.expr(scrutinee, place) + 1;
                self.see(span, &step(n));
                for (k, arm) in arms.iter().enumerate() {
                    let at = format!("{}.{}", step(n), k + 1);
                    self.see(&arm.span, &at);
                    self.ty(&arm.param_ty, &format!("{at}.0"));
                    self.ty(&arm.return_ty, &format!("{at}.1"));
                    self.body(&arm.body, &at, 1);
                }
                n
            }
            Expr::Try { inner, span, .. } => {
                let n = self.expr(inner, place) + 1;
                self.see(span, &step(n));
                n
            }
            Expr::FieldAccess {
                receiver,
                field,
                span,
            } => {
                let n = self.expr(receiver, place) + 1;
                self.see(span, &step(n));
                self.see(&field.span, &step(n));
                n
            }
            Expr::Await { inner, span } => {
                let n = self.expr(inner, place);
                self.see(span, &step(n));
                n
            }
            first => {
                self.see(&first.span(), &step(0));
                match first {
                    Expr::Constructor {
                        name,
                        type_args,
                        args,
                        ..
                    } => {
                        self.see(&name.span, &step(0));
                        self.types(type_args, &step(0));
                        self.given(args, &step(0));
                    }
                    Expr::Lambda {
                        params,
                        return_ty,
                        body,
                        ..
                    } => {
                        let inputs = inputs(params.iter().map(|p| &p.ty));
                        self.types(&inputs, &step(0));
                        self.ty(return_ty, &format!("{}.0", step(0)));
                        self.body(body, &step(0), inputs.len());
                    }
                    Expr::JsonLit { parts, .. }
                    | Expr::HtmlLit { parts, .. }
                    | Expr::FormatLit { parts, .. } => {
                        for (k, part) in parts.iter().enumerate() {
                            if let LitPart::Interp(e) = part {
                                self.expr(e, &format!("{}.{}", step(0), k + 1));
                            }
                        }
                    }
                    _ => {}
                }
                0
            }
        }
    }

    fn given(&mut self, args: &[Expr], place: &str) {
        match args {
            [Expr::ProductValue { fields, span }] => {
                self.see(span, place);
                self.exprs(fields.iter(), place, 0);
            }
            args => self.exprs(args.iter(), place, 0),
        }
    }
}

#[derive(Clone)]
struct Program {
    name: String,
    module: Module,
    start: usize,
    /// The WIT of its project.
    interfaces: String,
}

impl Program {
    fn read(path: &Path) -> Option<Program> {
        let loaded = loader::load_module(path).ok()?;
        // Of a file that the solver refuses, the refusal alone is told.
        if loaded.refusal.is_some() {
            return None;
        }
        let start = loaded.entry_items_start;
        let mut module = canon::checker::prune_to_reachable(&loaded.module, start);
        let own = loaded.module.items.len() - start;
        let mut start = module.items.len() - own;
        let mut n = 0;
        module.items.retain(|item| {
            let is_kept = !matches!(item, Item::Function(f) if f.sides().is_some());
            start -= usize::from(!is_kept && n < start);
            n += 1;
            is_kept
        });
        for item in &mut module.items {
            if let Item::Function(f) = item {
                unified(f);
            }
        }
        (start < module.items.len()).then(|| Program {
            name: path.display().to_string(),
            module,
            start,
            interfaces: String::new(),
        })
    }

    /// One program for each interface of the WIT at `path`: its bindings, and
    /// the types they name.
    fn bound(path: &Path) -> Vec<Program> {
        let files = generate_from_path(path).unwrap();
        let folder = |file: &EmittedFile| {
            let folder = file.relative_path.trim_end_matches("/main.can");
            let names = folder
                .split('/')
                .map(|name| name.split('@').next().unwrap());
            names.collect::<Vec<_>>().join(".")
        };
        let read = |text: &str| settled(syntax::module(text, 0, &|_| vec![]).unwrap());
        let interfaces = match path.is_dir() {
            true => String::new(),
            false => std::fs::read_to_string(path).unwrap(),
        };
        let wit = (!interfaces.is_empty()).then(|| {
            let mut own = Resolve::default();
            own.push_file(path).unwrap();
            let mut wit = vendored_resolve().clone();
            wit.merge(own).unwrap();
            std::sync::Arc::new(wit)
        });
        let mut programs = Vec::new();
        for file in &files {
            let mut module = read(&file.content);
            if file.urn.starts_with("demo:corners") {
                let by_hand = read(BY_HAND);
                module.items.extend(by_hand.items);
            }
            loader::apply_bindings(&mut module.items, Some(&file.urn));
            let is_binding = |i: &Item| matches!(i, Item::Function(f) if f.extern_wasm.is_some());
            if !module.items.iter().any(is_binding) {
                continue;
            }
            let mut wanted: Vec<String> = module.imports.iter().map(|i| i.path.clone()).collect();
            wanted.extend(
                files
                    .iter()
                    .map(folder)
                    .filter(|f| f.starts_with(&folder(file))),
            );
            let mut seen = BTreeSet::from([folder(file)]);
            while let Some(path) = wanted.pop() {
                let Some(file) = files.iter().find(|f| folder(f) == path) else {
                    continue;
                };
                if seen.insert(path) {
                    let types = read(&file.content);
                    wanted.extend(types.imports.iter().map(|i| i.path.clone()));
                    let is_new = |item: &Item| {
                        matches!(item, Item::TypeDef(t) if !module.items.iter()
                        .any(|i| matches!(i, Item::TypeDef(own) if own.name.name == t.name.name)))
                    };
                    let types: Vec<Item> = types.items.into_iter().filter(is_new).collect();
                    module.items.extend(types);
                }
            }
            resolve_new_syntax(&mut module);
            module.imports.clear();
            module.wit = wit.clone();
            for item in &mut module.items {
                if let Item::Function(f) = item {
                    unified(f);
                }
            }
            programs.push(Program {
                name: file.urn.clone(),
                module,
                start: 0,
                interfaces: interfaces.clone(),
            });
        }
        programs
    }

    /// The program with one thing changed.
    fn altered(&self, seed: &mut u64) -> Program {
        let mut below = |n: usize| {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            (*seed % n.max(1) as u64) as usize
        };
        let (mut module, mut start) = (self.module.clone(), self.start);
        let items = &mut module.items;
        // Mostly what the program itself declares.
        let from = if below(3) == 0 { 0 } else { start };
        let at = from + below(items.len() - from);
        let kind = below(11);
        match kind {
            0 => {
                items.insert(at, items[at].clone());
                start += usize::from(at < start);
            }
            1 => {
                items.remove(at);
                start -= usize::from(at < start);
            }
            2 => {
                if let Item::Function(f) = &mut items[at] {
                    let n = below(f.params.len() + 1);
                    match f.params.get(n).cloned() {
                        Some(input) if below(2) == 0 => f.params.insert(n, input),
                        Some(_) => drop(f.params.remove(n)),
                        None => {}
                    }
                }
            }
            3 => {
                if let Item::TypeDef(t) = &mut items[at] {
                    let letter = t.generic_params.first().cloned();
                    match (&mut t.body, letter) {
                        (_, Some(letter)) if below(2) == 0 => t.generic_params.push(letter),
                        (TypeExpr::Union { variants, .. }, _) => variants.push(variants[0].clone()),
                        _ => {}
                    }
                }
            }
            4 => {
                let wit = self.module.wit.as_deref();
                let functions = functions(wit.unwrap_or_else(|| vendored_resolve()));
                if let Item::Function(f) = &mut items[at] {
                    if let Some(binding) = &mut f.extern_wasm {
                        match below(4) {
                            0 => binding.path.pop().map(drop).unwrap(),
                            1 => binding.is_async ^= true,
                            _ => binding.path = functions[below(functions.len())].clone(),
                        }
                    }
                }
            }
            5 => {
                let letters = match &items[at] {
                    Item::Function(f) => &f.generic_params,
                    Item::TypeDef(t) => &t.generic_params,
                };
                if let Some(letter) = letters.first().map(|l| l.name.name.clone()) {
                    let mut count = 0;
                    each_name(&mut items[at].clone(), &mut |_, _| count += 1);
                    // Not what the item declares.
                    let which = 2 + below(count);
                    let mut n = 0;
                    each_name(&mut items[at], &mut |name, _| {
                        if n == which && is_type_name(name) {
                            *name = letter.clone();
                        }
                        n += 1;
                    });
                }
            }
            _ => {
                let mut names = Vec::new();
                for item in items.iter() {
                    each_name(&mut item.clone(), &mut |name, _| names.push(name.clone()));
                }
                let mut count = 0;
                each_name(&mut items[at].clone(), &mut |_, _| count += 1);
                let (which, other) = (below(count), names[below(names.len())].clone());
                let mut n = 0;
                each_name(&mut items[at], &mut |name, _| {
                    let kind = |n: &str| (is_type_name(n), n.len() == 1, n.contains('<'));
                    let is_alike = kind(name) == kind(&other);
                    if n == which && is_alike && ![&name[..], &other].contains(&"Self") {
                        *name = other.clone();
                    }
                    n += 1;
                });
            }
        }
        for item in items.iter_mut() {
            if let Item::Function(f) = item {
                answering(f);
                // Which is how one with no input is packed.
                let is_nothing =
                    |ty: &TypeExpr| matches!(ty, TypeExpr::Named { name, .. } if name == "Unit");
                if matches!(&f.params[..], [p] if is_nothing(&p.ty)) {
                    f.params.clear();
                }
            }
        }
        Program {
            name: format!("{} altered ({kind}, {at})", self.name),
            module,
            start,
            interfaces: self.interfaces.clone(),
        }
    }

    /// Writes the program where `canonc` reads it, and says what the Rust
    /// finds wrong in it; nothing when no source could write it.
    fn told(mut self, at: &Path) -> Option<(String, BTreeSet<String>)> {
        for item in &mut self.module.items {
            if let Item::Function(f) = item {
                f.body.exprs.iter_mut().for_each(in_order);
            }
        }
        let module = numbered(self.module, 1);
        let pack = |items: &[Item]| {
            let items = items.iter().cloned().map(|item| match item {
                Item::Function(f) => Item::Function(written(f)),
                item => item,
            });
            packed(&Module {
                items: items.collect(),
                ..module.clone()
            })
        };
        let capabilities = capabilities(&module.items).into_iter().collect::<Vec<_>>();
        let write = |to: &str, text: String| std::fs::write(at.with_extension(to), text).unwrap();
        write("imported", pack(&module.items[..self.start])?);
        write("own", pack(&module.items[self.start..])?);
        write("capabilities", capabilities.join(" "));
        let operations = module.items.iter().filter_map(|item| match item {
            Item::TypeDef(t) if t.function => Some(&t.name.name[..]),
            _ => None,
        });
        write("operations", operations.collect::<Vec<_>>().join(" "));
        write("interfaces", self.interfaces);
        let bindings = module
            .items
            .iter()
            .enumerate()
            .filter_map(|(n, item)| match item {
                Item::Function(f) => Some(format!("{} {}", n + 1, f.extern_wasm.as_ref()?.path)),
                Item::TypeDef(_) => None,
            });
        write("bindings", bindings.collect::<Vec<_>>().join(" "));
        let mut places = Places::default();
        for (n, item) in module.items.iter().enumerate() {
            places.item(item, &(n + 1).to_string());
        }
        let climbs = canon::checker::try_plan::plan(&mut module.clone());
        let errors = check_with_entry(&module, self.start).into_iter();
        let errors = errors.chain(climbs);
        let errors = errors.map(|e| {
            let place = places.0.get(&e.span().piece).cloned().unwrap_or_default();
            format!("{place} {}", e.message().replace("(Unit) ->", "() ->"))
        });
        let mut errors: BTreeSet<String> = errors.collect();
        // What a name stands for is not known when it is declared twice.
        if errors.iter().any(|e| e.ends_with("is declared twice")) {
            errors.retain(|e| e.ends_with("is declared twice"));
        }
        Some((self.name, errors))
    }
}

/// The functions of `wit`, as a binding names them.
fn functions(wit: &Resolve) -> Vec<String> {
    let interfaces = wit.interfaces.iter();
    let named = interfaces.filter_map(|(id, i)| Some((wit.id_of(id)?, i)));
    let each = named.flat_map(|(home, i)| i.functions.keys().map(move |f| format!("{home}#{f}")));
    each.collect()
}

/// Puts the arms of each dispatch in the order they are packed in.
fn in_order(e: &mut Expr) {
    if let Expr::Match { arms, .. } = e {
        arms.sort_by_key(|arm| arm.rank());
    }
    within(e).into_iter().for_each(in_order);
}

fn can_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("a directory").flatten() {
        let path = entry.path();
        if path.is_dir() {
            can_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "can") {
            out.push(path);
        }
    }
}

/// `canonc` with an entry that says what is wrong in each program given.
fn built(root: &Path, scratch: &Path) -> PathBuf {
    let package = scratch.join("canonc");
    let from = root.join("canonc/src");
    let mut files = Vec::new();
    can_files(&from, &mut files);
    files.retain(|path| !path.to_string_lossy().ends_with("_test.can"));
    for path in files {
        let to = package.join("src").join(path.strip_prefix(&from).unwrap());
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(&path, to).unwrap();
    }
    std::fs::write(package.join("src/main.can"), MAIN).unwrap();
    let mut canon = Command::new(env!("CARGO_BIN_EXE_canon"));
    let built = canon.arg("build").arg(&package).output().unwrap();
    let said = String::from_utf8_lossy(&built.stderr);
    assert!(built.status.success(), "{said}");
    package.join("build/canonc.wasm")
}

#[test]
fn canonc_finds_the_same_wrong() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join("checked_corpus");
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(scratch.join("programs")).unwrap();
    let lexicon: Vec<_> = loader::prelude_names().collect();
    std::fs::write(scratch.join("lexicon"), lexicon.join("\n")).unwrap();
    let canonc = built(&root, &scratch);
    let mut files = Vec::new();
    for tree in ["canon", "canonc/web", "checker", "laws", "runtime"] {
        can_files(&root.join("tests").join(tree), &mut files);
    }
    files.sort();
    let wit = |path: &str| Program::bound(&root.join(path));
    let bound = [
        "packages/canon/wit/wasi",
        "packages/canon/sandbox/wit/sandbox.wit",
        "tests/fixtures/packages/sqlite/wit/sqlite.wit",
        "tests/fixtures/wit/corners.wit",
        "tests/fixtures/wit/payloads.wit",
        "tests/fixtures/wit/resources.wit",
        "tests/fixtures/wit/widget.wit",
    ];
    let bound: Vec<_> = bound.into_iter().flat_map(wit).collect();
    let programs = files.iter().filter_map(|path| Program::read(path));
    let programs: Vec<_> = programs.chain(bound).enumerate().collect();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let (wrong, differing) = std::thread::scope(|scope| {
        let shares = (0..threads).map(|n| programs.iter().skip(n).step_by(threads));
        let ran: Vec<_> = shares
            .map(|share| {
                scope.spawn(|| {
                    let programs = share.flat_map(|(n, program)| altered(*n, program, &scratch));
                    let programs: Vec<_> = programs.collect();
                    let chunks = programs.chunks(25).map(|chunk| compared(&canonc, chunk));
                    chunks.fold((0, String::new()), |a, b| (a.0 + b.0, a.1 + &b.1))
                })
            })
            .collect();
        let ran = ran.into_iter().map(|thread| thread.join().unwrap());
        ran.fold((0, String::new()), |a, b| (a.0 + b.0, a.1 + &b.1))
    });
    assert!(wrong > 100, "only {wrong} programs are wrong");
    assert!(differing.is_empty(), "{differing}");
}

/// A program, where it is written for `canonc`, and what the Rust says of it.
type Told = (String, PathBuf, BTreeSet<String>);

/// The `n`th program, and the same one altered.
fn altered(n: usize, program: &Program, scratch: &Path) -> Vec<Told> {
    // Its own name: another program added beside it changes nothing here.
    let name = program.name.trim_start_matches(env!("CARGO_MANIFEST_DIR"));
    let mix = |seed: u64, byte: &u8| (seed ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
    let mut seed = name.as_bytes().iter().fold(0xcbf2_9ce4_8422_2325, mix);
    // Nothing but alterations tells the bindings of an interface wrong.
    let times = if program.start == 0 {
        10 * ALTERED
    } else {
        ALTERED
    };
    let altered: Vec<_> = (0..times).map(|_| program.altered(&mut seed)).collect();
    let programs = std::iter::once(program.clone()).chain(altered).enumerate();
    let told = programs.filter_map(|(nth, program)| {
        let at = scratch.join(format!("programs/{n}-{nth}"));
        let (name, told) = program.told(&at)?;
        Some((name, at, told))
    });
    told.collect()
}

/// How many of `programs` are wrong, and where `canonc` says another thing.
fn compared(canonc: &Path, programs: &[Told]) -> (usize, String) {
    let mut canon = Command::new(env!("CARGO_BIN_EXE_canon"));
    let paths = programs.iter().map(|(_, at, _)| at);
    let ran = canon.arg("run").arg(canonc).args(paths).output().unwrap();
    let failed = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{failed}");
    let said = String::from_utf8(ran.stdout).expect("utf-8");
    let said: Vec<&str> = said.split('\0').collect();
    assert_eq!(
        said.len(),
        programs.len() + 1,
        "one answer for each program"
    );
    let (mut wrong, mut differing) = (0, String::new());
    for ((name, at, told), said) in programs.iter().zip(said) {
        let said: BTreeSet<String> = said.lines().map(str::to_string).collect();
        wrong += usize::from(!told.is_empty());
        if said != *told {
            let only = |mark: &str, of: &BTreeSet<String>, than: &BTreeSet<String>| {
                let lines = of.difference(than).map(|line| format!("  {mark} {line}\n"));
                lines.collect::<String>()
            };
            differing += &format!("{name}: {}\n", at.display());
            differing += &only("canon ", told, &said);
            differing += &only("canonc", &said, told);
        }
    }
    (wrong, differing)
}

/// Bindings of `corners.wit` that `canon install` does not write yet.
const BY_HAND: &str = r#"Bool & Door & Int & Text -> Future(Push)
  "[method]door.push"

Calls = Twice

List(Text) & Name & Text -> Future(Calls)
  "calls"

Push = Bool
"#;

/// How many times each program is altered.
const ALTERED: usize = 4;
