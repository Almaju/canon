//! Commands take messages (docs/src/spec/functions.md): an arrow that gives
//! its input back is `T * M => T`, never `… T … => X` with `X = T`. The
//! checker cannot enforce the spelling — `Contents * Path => Written` is the
//! evidence a write returns, `Json * String => Field` looks a field up, and
//! json's `ParseStep * String => Result<Json, MalformedJson>` ends a parse: all
//! queries, all the same syntax as a command in disguise. So the corpus is
//! pinned instead. Every arrow under `packages/`, `examples/`, `docs/src/`,
//! and `canonc/` that returns a newtype of one of its own non-scalar inputs
//! is listed below with the reason it is a query; a new one is a review
//! question, answered by turning it into a command or adding it here.
//!
//! Scalar-rooted receivers (`Json = String`, `Seed = Int`, the markdown
//! cursor helpers on `Int * String`) are values, not state, and stay out
//! of the pin: `String => Uppercased` produces a new string, it does not
//! change one.

use canon::ast::{Item, TypeExpr};
use canon::lexer::Scanner;
use canon::parser::Parser;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

const PINNED: &[&str] = &[
    // canonc's code builders give back new bytes built from the code they
    // were handed (a value parked, a section framed, a vector counted),
    // its string pool and its name catalog thread their search trees through result
    // newtypes, its tail-call pass marks the last calls of a body, and its
    // pruning stubs the bodies the entry never calls, and a JSON literal
    // gives each hole an `-> Encoded` step (an HTML literal `-> Escaped`), a repetition input spreads into its copies, and an `Append` wraps its element in a one-element list. It compiles itself, so it spells commands the message way only once it
    // can compile them.
    "canonc/src/catalog.can: Gathered * Key * Roster => Filed",
    "canonc/src/catalog.can: Gathered * Rank * Roster * Variants => Enrolled",
    "canonc/src/compiled.can: Code * Named * Scope => Stored",
    "canonc/src/emitted.can: Code * Section => Framed",
    "canonc/src/emitted.can: Code => Counted",
    "canonc/src/pool.can: Address * Gathered * Pool * Shelf => Stocked",
    "canonc/src/pruned.can: Bodies * Gathered * Live => Stubbed",
    "canonc/src/spliced.can: Expr => Encoding",
    "canonc/src/marked.can: Expr => Escaping",
    "canonc/src/printing.can: Expr => Printing",
    "canonc/src/pool.can: Address * Literal * Shelf => Placed",
    "canonc/src/tailed.can: Body => Tailed",
    "canonc/src/tailed.can: Expr => Ending",
    "canonc/src/tailed.can: Step => Final",
    // canonc hands each input the argument that fits it: the bindings come
    // back in the order in which the inputs take them.
    "canonc/src/compiled.can: Bindings * Catalog * Items * Named * Types => Fitting",
    // What a command's call hands over is its message: the arguments build
    // it, or the `Unit` one the arm bound stands for itself.
    "canonc/src/compiled.can: Arguments * Scope * Type => Sent",
    // A Float's digits: a division gives the next digit of its quotient and
    // what is left to divide.
    "packages/canon/src/float/magnitude.can: DecimalDivided * LimbsDivisor * LimbsFloor => DecimalTaken",
    "packages/canon/src/float/magnitude.can: DecimalDivided * LimbsDivisor => DecimalStep",
    // canonc's generics: an instance is a new tree with formals replaced
    // (types, expressions, arms, a dispatch's patterns specialized), and
    // inference folds the arguments found so far into the next guess.
    "canonc/src/compiled.can: Actuals * Bindings * Type * Typedef * Types => Matching",
    "canonc/src/compiled.can: Arms * Variants => Specified",
    "canonc/src/compiled.can: Variant * Variants => Concrete",
    "canonc/src/actualized.can: Actuals * Arms => Actualized",
    "canonc/src/fleshed.can: Actuals * Gathered * Type => Actual",
    "canonc/src/fleshed.can: Actuals * Variant => Fleshed",
    "canonc/src/instance.can: Actuals * Arm * Formals * Items => Rearmed",
    "canonc/src/instance.can: Actuals * Expr * Formals * Items => Recast",
    "canonc/src/instance.can: Actuals * Formals * Items * Operand => Reworded",
    "canonc/src/instance.can: Actuals * Formals * Items * Step => Restepped",
    "canonc/src/instance.can: Actuals * Formals * Items * Type => Generalized",
    "canonc/src/instance.can: Actuals * Datum * Formals * Items => Recut",
    "canonc/src/instance.can: Actuals * Formals * Items * Pieces => Repieced",
    "canonc/src/spread.can: Inputs => Unrolled",
    "canonc/src/spread.can: Items => Spread",
    // A function becomes a type and its constructor, for the later phases.
    "canonc/src/typed.can: Items * Signature => Halved",
    "canonc/src/typed.can: Items => Parted",
    "canonc/src/typed.can: Items => Typed",
    "canonc/src/typed.can: Parameter => Bounded",
    "canonc/src/instantiable.can: Actuals * Arrow * Named => Completed",
    "canonc/src/mangled.can: Actuals * Expected * Formals * Given => Inferred",
    "canonc/src/mangled.can: Actuals * Expecting * Formals * Gathered * Giving => Unified",
    "canonc/src/mangled.can: Actuals * Formals * Types => Substituted",
    "canonc/src/mangled.can: Named * Typedef => Specialized",
    "canonc/src/retyped.can: Actuals * Formals * Type => Retyped",
    // canonc's stream fusion: an Unfolded followed by a Take takes the
    // bound as its own argument, so an infinite unfold stops.
    "canonc/src/compiled.can: Call * Steps => Fused",
    "canonc/src/compiled.can: Steps => Fused",
    // canonc's lambda hoisting: a lambda handed to a function-typed input
    // becomes a carrier type, and the tree is rewritten around it.
    "canonc/src/hoisted.can: Arm * Rewrite => Rearm",
    "canonc/src/hoisted.can: Body * Rewrite => Rebodied",
    "canonc/src/hoisted.can: Captures * Carrier * Items * Site => Spawned",
    "canonc/src/hoisted.can: Carrier * Inputs * Items => Swapping",
    "canonc/src/hoisted.can: Datum * Rewrite => Redrawn",
    "canonc/src/hoisted.can: Pieces * Rewrite => Respooled",
    "canonc/src/hoisted.can: Expr * Rewrite => Rewritten",
    "canonc/src/hoisted.can: Expr * Rewrite => Unveiled",
    "canonc/src/hoisted.can: Gathered * Items * Sites => Lifts",
    "canonc/src/hoisted.can: Items * Sites => Planted",
    "canonc/src/hoisted.can: Items => Hoisted",
    "canonc/src/hoisted.can: Rewrite * Step => Moved",
    // A WIT binding canonc implements itself gets its body rewritten.
    "canonc/src/wired.can: Items => Wired",
    // A program that calls an extern gets its function indices moved past
    // the extra imports: each body is rewritten with its calls renumbered.
    "canonc/src/relocated.can: Bodies * Externs => Relocated",
    "canonc/src/relocated.can: Caret * Code * Externs * Traced => Retraced",
    "canonc/src/relocated.can: Caret * Code * Stop * Traced => Transcribed",
    "canonc/src/relocated.can: Leb * Traced => Extended",
    "canonc/src/relocated.can: Code * Externs => Rebased",
    "canonc/src/relocated.can: Code * Externs => Rehomed",
    // A program that reads or writes files, serves HTTP, sends a request
    // or opens a socket gets those helpers' real bodies in place of their
    // stubs, and their externs imported.
    "canonc/src/relocated.can: Bodies => Connected",
    "canonc/src/relocated.can: Bodies => Dialed",
    "canonc/src/relocated.can: Bodies => Equipped",
    "canonc/src/relocated.can: Heard => Dialing",
    "canonc/src/relocated.can: Heard => Filing",
    "canonc/src/relocated.can: Bodies => Outfitted",
    "canonc/src/relocated.can: Heard => Hosted",
    "canonc/src/relocated.can: Heard => Reaching",
    // The JSON parser's continuation steps: the parse step after the
    // piece each one consumed, a position or a failure, never the step
    // it was handed changed.
    // canonc's formatter: canonical order and elided arm types make a new
    // tree, sorted and walked part by part.
    "canonc/src/tidied.can: Bar * Types => Earliest",
    "canonc/src/tidied.can: Bar * Types => Latest",
    "canonc/src/tidied.can: Shape => Aligned",
    "canonc/src/tidied.can: Type * Types => Wedged",
    "canonc/src/tidied.can: Types => Alphabetized",
    "canonc/src/tidied.can: Arm * Arms => Sequenced",
    "canonc/src/tidied.can: Arm * Returned => Trimmed",
    "canonc/src/tidied.can: Arms * Bar => Earlier",
    "canonc/src/tidied.can: Arms * Bar => Later",
    "canonc/src/tidied.can: Arms * Returned => Groomed",
    "canonc/src/tidied.can: Arms => Arranged",
    "canonc/src/tidied.can: Bar * Items => Above",
    "canonc/src/tidied.can: Bar * Items => Below",
    "canonc/src/tidied.can: Bar * Names => Aft",
    "canonc/src/tidied.can: Bar * Names => Fore",
    "canonc/src/tidied.can: Bar * Patterns => Heavier",
    "canonc/src/tidied.can: Bar * Patterns => Lighter",
    "canonc/src/tidied.can: Body * Returned => Swept",
    "canonc/src/tidied.can: Body * Returned => Voiced",
    "canonc/src/tidied.can: Body => Hushed",
    "canonc/src/tidied.can: Datum => Kneaded",
    "canonc/src/tidied.can: Defs * Funcs * Items => Refilled",
    "canonc/src/tidied.can: Expr * Returned => Pressed",
    "canonc/src/tidied.can: Item * Items => Seated",
    "canonc/src/tidied.can: Items * Path => Kin",
    "canonc/src/tidied.can: Items => Merged",
    "canonc/src/tidied.can: Items => Ordered",
    "canonc/src/tidied.can: Items => Tidied",
    "canonc/src/tidied.can: Names * Type => Shelved",
    "canonc/src/tidied.can: Names => Lettering",
    "canonc/src/tidied.can: Pattern * Patterns => Sieved",
    "canonc/src/tidied.can: Patterns => Sifted",
    "canonc/src/tidied.can: Pieces => Mended",
    "canonc/src/tidied.can: Returned * Step => Trodden",
    "canonc/src/tidied.can: Returned * Steps => Sounded",
    "canonc/src/tidied.can: Returned * Steps => Trod",
    "canonc/src/tidied.can: Steps => Quieted",
    // canonc's checker: the inputs or spellings a rule picks out are a new list.
    "canonc/src/verdict.can: Labels * Latter => Culled",
    "canonc/src/verdict.can: Links * Noticed => Closure",
    "canonc/src/verdict.can: Inputs * Made => Others",
    "canonc/src/verdict.can: Inputs * Made => Selves",
    "canonc/src/verdict.can: Noticed * Sources => Lit",
    "canonc/src/verdict.can: Noticed * Spelling => Spotted",
    // canonc's formatter: canonical call forms build a new tree too.
    "canonc/src/piped.can: Arguments * Bar => Behind",
    "canonc/src/piped.can: Arguments * Bar => Forward",
    "canonc/src/piped.can: Arguments * Expr => Wedging",
    "canonc/src/piped.can: Arguments => Shuffled",
    "canonc/src/piped.can: Body => Lathed",
    "canonc/src/piped.can: Datum => Kneading",
    "canonc/src/piped.can: Expr * Step => Appended",
    "canonc/src/piped.can: Expr => Lastly",
    "canonc/src/piped.can: Expr => Poured",
    "canonc/src/piped.can: Expr => Shorn",
    "canonc/src/piped.can: Expr => Trailer",
    "canonc/src/piped.can: Items => Piped",
    "canonc/src/piped.can: Pieces * Text => Prepended",
    "canonc/src/piped.can: Pieces => Knotted",
    "canonc/src/piped.can: Pieces => Rinsed",
    "canonc/src/piped.can: Pieces => Tied",
];

const SCALARS: &[&str] = &["Bool", "Float", "Int", "String", "Unit"];

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if path.is_dir() {
            if !name.contains('@') && name != "bindgen" && name != "build" && name != "target" {
                collect(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "can") {
            out.push(path);
        }
    }
}

fn component_names(ty: &TypeExpr, out: &mut Vec<String>) {
    match ty {
        TypeExpr::Named { name, .. } => out.push(name.clone()),
        TypeExpr::Product { fields, .. } => fields.iter().for_each(|f| component_names(f, out)),
        TypeExpr::Repeat { ty, .. } => component_names(ty, out),
        _ => {}
    }
}

fn constructed(ty: &TypeExpr) -> Option<&str> {
    match ty {
        TypeExpr::Named { name, generics, .. }
            if matches!(name.as_str(), "Result" | "Option" | "Future") =>
        {
            constructed(generics.first()?)
        }
        TypeExpr::Named { name, .. } => Some(name),
        _ => None,
    }
}

fn spell(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Named { name, generics, .. } if generics.is_empty() => name.clone(),
        TypeExpr::Named { name, generics, .. } => format!(
            "{name}<{}>",
            generics.iter().map(spell).collect::<Vec<_>>().join(", ")
        ),
        TypeExpr::Product { fields, .. } => {
            fields.iter().map(spell).collect::<Vec<_>>().join(" * ")
        }
        TypeExpr::Repeat { ty, count, .. } => format!("{}^{count}", spell(ty)),
        _ => "…".to_string(),
    }
}

#[test]
fn every_result_newtype_of_a_state_input_is_pinned() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for dir in ["packages", "examples", "docs/src", "canonc/src"] {
        collect(&root.join(dir), &mut files);
    }
    // Names resolve the way the loader resolves them: a package's own
    // files first (`Body = Parsed` in canonc, `Body = String` in the
    // prelude), then the prelude. A package is the parent of a `src/`.
    let prelude = Path::new("packages/canon");
    let mut modules = Vec::new();
    let mut aliases: HashMap<PathBuf, HashMap<String, TypeExpr>> = HashMap::new();
    // Include the arrows of a module of equations under its virtual .can
    // path, except the helpers that synthesis named: nobody wrote those.
    let src = root.join("packages/canon/src");
    let generated: std::collections::BTreeMap<_, _> = canon::loader::bundled_package("canon")
        .unwrap()
        .files
        .iter()
        .filter(|file| file.equations.is_some())
        .map(|file| (src.join(file.path), (file.source, file.equations.unwrap())))
        .collect();
    for path in files.iter().chain(generated.keys()) {
        let source = match generated.get(path) {
            Some((source, _)) => source.to_string(),
            None => std::fs::read_to_string(path).unwrap(),
        };
        let tokens = Scanner::new(&source).scan_tokens().unwrap();
        let mut module = Parser::new(tokens).parse().unwrap();
        if let Some((_, equations)) = generated.get(path) {
            let written = |ty: &str| equations.contains(&format!("{ty} = "));
            module.items.retain(|item| match item {
                Item::Function(f) => constructed(&f.return_ty).is_none_or(written),
                _ => true,
            });
        }
        let path = path.strip_prefix(root).unwrap().to_path_buf();
        let package = path
            .ancestors()
            .find(|a| a.file_name().is_some_and(|n| n == "src"))
            .and_then(Path::parent)
            .unwrap_or(&path)
            .to_path_buf();
        let scope = aliases.entry(package.clone()).or_default();
        for item in &module.items {
            if let Item::TypeDef(td) = item {
                scope.insert(td.name.name.clone(), td.body.clone());
            }
        }
        modules.push((path, package, module));
    }
    let lookup = |package: &Path, name: &str| -> Option<&TypeExpr> {
        aliases
            .get(package)
            .and_then(|scope| scope.get(name))
            .or_else(|| aliases.get(prelude).and_then(|scope| scope.get(name)))
    };
    // The newtype chain from `name`, `name` itself excluded.
    let chain = |package: &Path, name: &str| -> Vec<String> {
        let mut out = Vec::new();
        let mut current = name.to_string();
        for _ in 0..20 {
            match lookup(package, &current) {
                Some(TypeExpr::Named { name, generics, .. }) if generics.is_empty() => {
                    current = name.clone();
                    out.push(current.clone());
                }
                _ => break,
            }
        }
        out
    };
    let scalar_rooted = |package: &Path, name: &str| -> bool {
        let root = chain(package, name)
            .pop()
            .unwrap_or_else(|| name.to_string());
        SCALARS.contains(&root.as_str())
    };

    let mut found = BTreeSet::new();
    for (path, package, module) in &modules {
        for item in &module.items {
            let Item::Function(f) = item else { continue };
            let Some(constructed) = constructed(&f.return_ty) else {
                continue;
            };
            let mut inputs = Vec::new();
            f.params
                .iter()
                .for_each(|p| component_names(&p.ty, &mut inputs));
            let hit = chain(package, constructed)
                .iter()
                .any(|base| inputs.contains(base) && !scalar_rooted(package, base));
            if hit {
                let inputs = f.params.iter().map(|p| spell(&p.ty)).collect::<Vec<_>>();
                found.insert(format!(
                    "{}: {} => {}",
                    path.display(),
                    inputs.join(" * "),
                    spell(&f.return_ty)
                ));
            }
        }
    }
    let pinned: BTreeSet<String> = PINNED.iter().map(|s| s.to_string()).collect();
    let unpinned: Vec<_> = found.difference(&pinned).collect();
    let stale: Vec<_> = pinned.difference(&found).collect();
    assert!(
        unpinned.is_empty() && stale.is_empty(),
        "result newtypes of a state input:\n  not pinned (a command in disguise? spell it \
         `T * M => T`, or pin it with its reason):\n    {}\n  pinned but gone (drop the pin):\n    {}",
        unpinned.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n    "),
        stale.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n    ")
    );
}
