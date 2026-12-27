//! What `canonc` finds wrong in a loaded program is what `canon` does, at
//! the same places: the programs of `tests/`, and the same ones with a name
//! put for another, a declaration written twice or left out, a value given
//! in too many or given to another.
//!
//! A place is the number of the declaration and, behind each dot, the
//! number of the piece in the one it is in: `4.2` is the second input of
//! the fourth declaration, and `4.0` its answer.

use canon::ast::*;
use canon::checker::{capabilities, check_with_entry};
use canon::error::Span;
use canon::packed::packed;
use canon::{loader, syntax::spans::numbered};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Each argument is a program, in four files: what it imports, what it
/// declares, the names of its capabilities, and those of what is an operation.
const MAIN: &str = r#"Capabilities & Fault & Faults & Imported & Operations & Own & Program from checked
Items from canonc

Paths = List(Text)

Paths -> Told | IoError
  Program = Program(
    Capabilities = Split(Separator = " " & Text = Text(Read(File = "{Text}.capabilities")))
    & Imported = Items(Parsed(Source = Text(Read(File = "{Text}.imported"))))
    & Operations = Split(Separator = " " & Text = Text(Read(File = "{Text}.operations")))
    & Own = Items(Parsed(Source = Text(Read(File = "{Text}.own"))))
  )
  Told = "" when First(Paths) = Nothing
  Told = "{Told(Program)}\u0000{Told(Paths = Skipped(Paths & 1))}" when First(Paths) = Text

Program -> Told
  Told = Folded(
    Faults(Program)
    & Told = ""
    & (Fault & Told -> Told = "{Told}{Place(Fault)} {Message(Fault)}\n")
  )

Run -> 0 | 1 ! Environment & Output
  ! new Output = old Output then Told(Paths = Args(Environment))

Told = Text
"#;

/// What is said of a program elsewhere than in `checked`, or not yet there.
const ELSEWHERE: &[&str] = &[
    "a component is one of them",
    "codegen-gaps.md",
    "is never used",
    "is not a function of any WIT",
    "nothing to run",
    "two passages give a `Response`: the server is one",
];

/// What `checked` says of a body so far.
const IN_BODIES: &[&str] = &[
    " is asked for here",
    " is not said: the header has",
    ", and the passage gives a",
    ", no ",
    "a dispatch outside return position",
    "a number is compared with a text",
    "a passage written here is given",
    "a text is compared with a number",
    "already is a",
    "applies only to repetition parameters",
    "arm must be the last arm",
    "carries no payload",
    "does not match the scrutinee",
    "duplicate dispatch arm",
    "gives each `",
    "has no cases",
    "has no field",
    "has no prefix form",
    "is a type here, not a value",
    "is a variant of",
    "is not a call form",
    "is not a case of",
    "is not known here",
    "is of no other type",
    "is touched here",
    "is written in JSON",
    "is written in a text",
    "it has no cases",
    "literal dispatch",
    "non-exhaustive dispatch",
    "not a product field",
    "repetition inputs",
    "takes 1 between",
    "there is no `",
    "unknown name",
    "variant order",
    "what this `",
];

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
    let ident = |name: &str| Ident {
        name: name.to_string(),
        span: f.name.span,
    };
    let entry = entry_world_of(&f.return_ty).filter(|_| f.extern_wasm.is_none());
    (f.receiver, f.name) = match entry {
        Some(EntryWorld::Cli) => (None, ident("main")),
        Some(EntryWorld::Http) => (None, ident("Response")),
        None => (Some(ident(name)), ident("Self")),
    };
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
    f.receiver = None;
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
                f.receiver
                    .iter()
                    .for_each(|r| self.see(&r.span, &made(&f.return_ty, &answer)));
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

/// Whether `place` is in a body: what is said there is not in `checked` yet.
fn is_in_a_body(module: &Module, place: &str) -> bool {
    let mut numbers = place.split('.').flat_map(str::parse::<usize>);
    let item = numbers.next().and_then(|n| module.items.get(n - 1));
    match (item, numbers.next()) {
        (Some(Item::Function(f)), Some(n)) => n > f.params.len(),
        _ => false,
    }
}

struct Program {
    name: String,
    module: Module,
    start: usize,
}

impl Program {
    fn read(path: &Path) -> Option<Program> {
        let loaded = loader::load_module(path).ok()?;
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
        })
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
        let kind = below(10);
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
            }
        }
        Program {
            name: format!("{} altered ({kind}, {at})", self.name),
            module,
            start,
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
        let mut places = Places::default();
        for (n, item) in module.items.iter().enumerate() {
            places.item(item, &(n + 1).to_string());
        }
        let errors = check_with_entry(&module, self.start).into_iter();
        let errors = errors.filter_map(|e| {
            let place = places.0.get(&e.span().piece).cloned().unwrap_or_default();
            let hints = [" — did you mean", " — the package"];
            let hint = hints.iter().find_map(|hint| e.message().find(hint));
            let hint = hint.unwrap_or(e.message().len());
            let is_told = !ELSEWHERE.iter().any(|m| e.message().contains(m))
                && (!is_in_a_body(&module, &place)
                    || IN_BODIES.iter().any(|m| e.message().contains(m)));
            is_told.then(|| format!("{place} {}", &e.message()[..hint]))
        });
        let mut errors: BTreeSet<String> = errors.collect();
        // What a name stands for is not known when it is declared twice.
        if errors.iter().any(|e| e.ends_with("is declared twice")) {
            errors.retain(|e| e.ends_with("is declared twice"));
        }
        Some((self.name, errors))
    }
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
    let canonc = built(&root, &scratch);
    let mut files = Vec::new();
    for tree in ["canon", "checker", "laws", "runtime"] {
        can_files(&root.join("tests").join(tree), &mut files);
    }
    files.sort();
    let numbered: Vec<_> = files.iter().enumerate().collect();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let (wrong, differing) = std::thread::scope(|scope| {
        let shares = (0..threads).map(|n| numbered.iter().skip(n).step_by(threads));
        let ran: Vec<_> = shares
            .map(|share| {
                scope.spawn(|| {
                    let programs = share.flat_map(|(n, path)| programs(*n, path, &scratch));
                    let programs: Vec<_> = programs.collect();
                    let chunks = programs.chunks(100).map(|chunk| compared(&canonc, chunk));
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

/// The `n`th program, at `path`, and the same one altered.
fn programs(n: usize, path: &Path, scratch: &Path) -> Vec<Told> {
    let Some(program) = Program::read(path) else {
        return Vec::new();
    };
    // Its own name: another program added beside it changes nothing here.
    let name = path.strip_prefix(env!("CARGO_MANIFEST_DIR")).unwrap();
    let mix = |seed: u64, byte: &u8| (seed ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
    let mut seed = (name.to_str().unwrap().as_bytes().iter()).fold(0xcbf2_9ce4_8422_2325, mix);
    let altered: Vec<_> = (0..ALTERED).map(|_| program.altered(&mut seed)).collect();
    let programs = std::iter::once(program).chain(altered).enumerate();
    let told = programs.filter_map(|(nth, program)| {
        let at = scratch.join(format!("programs/{}", n * (ALTERED + 1) + nth));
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

/// How many times each program is altered.
const ALTERED: usize = 4;
