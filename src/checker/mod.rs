use crate::ast::*;
use crate::error::{CanonError, Span};
use std::collections::{BTreeSet, HashMap, HashSet};

pub mod auto_await;
pub mod try_plan;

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
const BUILTIN_GENERIC_TYPES: &[(&str, usize)] = &[
    ("Future", 1),
    ("List", 1),
    ("Option", 1),
    ("Result", 2),
    ("Stream", 1),
];

fn is_builtin_generic(name: &str) -> bool {
    BUILTIN_GENERIC_TYPES.iter().any(|(n, _)| *n == name)
}

/// Zero-data builtin types that may be constructed with empty parens: `Unit()`.
/// `True()` and `False()` are covered by `is_variant` (variants of `Bool`).
/// `List()` is the empty list — the type's zero value, and the base case
/// recursive std collections (`canon/Map`'s `keys`, `canon/Set`'s
/// `List`) build up from via `concat`.
const ZERO_DATA_BUILTINS: &[&str] = &["False", "List", "True", "Unit"];

/// Concurrency combinators recognised by the codegen as built-in
/// `compile_parallel` / `compile_race` paths — pure compiler builtins
/// with no bindings declaration anywhere (the multi-subtask wait
/// sequence is emitted inline, no host implementation exists). The
/// checker types them directly: the receiver's static type is a
/// `Future<T>` produced by an async call, which ordinary method lookup
/// can't see. See `compile_parallel` in `src/codegen/wasm/mod.rs`.
const CONCURRENT_COMBINATORS: &[&str] = &["parallel", "race", "Parallel", "Race"];

pub struct SymbolTable {
    pub types: HashSet<String>,
    /// Generic type names → declared parameter names (`Map<K, V>` →
    /// `["K", "V"]`; arity is the length). Builtins are pre-seeded with
    /// placeholder names; user entries come from parameterized
    /// `TypeDef`s.
    pub generic_types: HashMap<String, Vec<String>>,
    /// A variant's first union — the one a bare `Variant(x)` builds.
    pub variant_of: HashMap<String, String>,
    /// Each union's variants. A type may be a variant of several unions
    /// (`Missing` in `Report` and `Shape`); membership asks this.
    pub union_members: HashMap<String, Vec<String>>,
    pub methods: HashMap<(String, String), MethodSig>,
    /// Every arity a member of `(input, name)` takes, where `methods`
    /// keeps one member per key.
    pub member_arities: HashMap<(String, String), HashSet<usize>>,
    /// For each product TypeDef `T = A * B * ...`, the names of its
    /// component types (in declaration order). Used to validate
    /// `value.Field` access.
    pub product_fields: HashMap<String, Vec<String>>,
    /// For a type constructed by exactly one multi-input constructor
    /// whose input binds *by type*, that constructor's declared
    /// component names. A repeated input (`T^N`) is deliberately absent:
    /// its components bind positionally, so written order is their
    /// identity and the ambiguity check below must not fire on them.
    /// A type with two such constructors is absent too — the call site
    /// alone doesn't say which member it selects.
    pub ctor_components: HashMap<String, Vec<String>>,
    /// Type names that have an explicit `TypeDef` in this module.
    /// Used to distinguish user-defined types (which resolve to themselves
    /// in method lookup) from bare variant tags (which widen to the parent).
    pub standalone_types: HashSet<String>,
    /// The WASI interfaces' capabilities (`SystemClock`, `Stdout`): the
    /// zero-data type a binding file names after its interface. Only the entry
    /// receives one: its name is a value only where a parameter binds it.
    pub capabilities: HashSet<String>,
    /// Free functions — functions declared *without* a receiver, like
    /// `Now = () -> Now` or `randomInt = () -> Int`. The user invokes them
    /// with constructor syntax (`Now()`, `randomInt()`), which the parser
    /// uniformly produces as `Expr::Constructor`. The checker consults this
    /// map to accept those calls even when the name isn't a type.
    pub free_funcs: HashMap<String, MethodSig>,
    /// The bindings that give a `Future`, by what they construct, to how
    /// many inputs they take: `Duration * MonotonicClock => Future<Slept>`
    /// records `Slept -> 2`. Their calls are what `parallel` and `race` run.
    pub futures: HashMap<String, usize>,
    /// One-level type aliases: each entry `A -> B` records that the user
    /// wrote `A = B`. The checker walks this chain (via `resolve_alias`)
    /// when looking up methods on a value so that methods declared on the
    /// underlying type are accessible on the alias — e.g. `"hello".print`
    /// on `Path` (which is `Path = String`) resolves through to `String`'s
    /// `print` method without anyone having to redeclare it for `Path`.
    pub aliases: HashMap<String, String>,
    /// The types that stand for what a function gives: `Take` for
    /// `take<T> = Int * List<T> => List<T>`.
    pub given: HashSet<String>,
    /// `Todos = List<Todo>` records `Todos -> Todo`: the element type a
    /// named list carries, so the list builtins can check what they are
    /// handed against it.
    pub elem_of: HashMap<String, String>,
    /// `MaybeValue = Option<Int>` records `MaybeValue -> Int`, and
    /// `Parsed = Result<Node, Fail>` records `Parsed -> Node`: the
    /// payload `?` extracts from a value of the named type.
    pub payload_of: HashMap<String, String>,
    /// `Rgb = Channel^3` records `Rgb -> (Channel, 3)`: a fixed-size
    /// positional product, built from N values and read as `.1` … `.N`.
    pub repetitions: HashMap<String, (String, u64)>,
    /// Members with a repetition among their inputs, keyed like
    /// `methods`, to their slots with the repetition spelled out:
    /// `Steps * Limbs^2 => Halves` records `["Steps", "Limbs", "Limbs"]`.
    /// A repetition binds positionally, so the by-type construction check
    /// skips it; these slots are what the handed values must fill.
    pub repeated_inputs: HashMap<(String, String), Vec<String>>,
    /// Commands, keyed `(receiver, message)`: `Map * Insert => Map`
    /// registers `("Map", "Insert")`. A value pipes into its message
    /// (`map -> Insert(…)`) to apply it.
    pub messages: HashMap<(String, String), MethodSig>,
    /// Every type name a TypeDef's body mentions, one level deep
    /// (`Node = Key * Rest * Value` → `Key`, `Rest`, `Value`; a generic
    /// application contributes its arguments). `parts_of` closes over
    /// it — a message may not be a part of the value it applies to.
    pub type_parts: HashMap<String, Vec<String>>,
    /// Function types, `Each<T, U> = (T) => U` (monomorphized), by name:
    /// their only values are lambdas, and a value piped into one
    /// (`T -> Each`) applies it, typed as the function's return.
    pub functions: HashMap<String, MethodSig>,
    /// Each function type's inputs, in order.
    pub function_inputs: HashMap<String, Vec<String>>,
}

pub struct MethodSig {
    pub arity: usize,
    pub return_ty: String,
    /// When the method's return type is `Result<X, Y>` (or `Option<X>`),
    /// the type name `X`. Used by `?` to compute the type of the extracted
    /// payload — e.g. `path.File()?` is typed as `File` rather than
    /// `<unknown>` so subsequent method dispatch on the payload works.
    pub result_ok_ty: Option<String>,
    /// The declared return type in full, one `Future<…>` peeled — what
    /// `try_plan` reads a `?`'s union (and its payloads) from.
    pub returns: TypeExpr,
}

impl SymbolTable {
    /// The transitive closure of `type_parts` from `name`: every type
    /// that a value of `name` is made of.
    pub fn parts_of(&self, name: &str) -> HashSet<String> {
        let mut out: HashSet<String> = HashSet::new();
        let mut stack = vec![name.to_string()];
        while let Some(current) = stack.pop() {
            for part in self.type_parts.get(&current).into_iter().flatten() {
                if out.insert(part.clone()) {
                    stack.push(part.clone());
                }
            }
        }
        out
    }

    /// `name` and every type on its newtype chain, nearest first.
    pub fn alias_chain(&self, name: &str) -> Vec<String> {
        let mut out = vec![name.to_string()];
        let mut current = name;
        for _ in 0..20 {
            match self.aliases.get(current) {
                Some(next) => {
                    current = next;
                    out.push(next.clone());
                }
                None => break,
            }
        }
        out
    }

    /// The command `message` applies to a value of type `receiver`, found
    /// on the receiver itself or along its alias chain.
    pub fn message_sig(&self, receiver: &str, message: &str) -> Option<&MethodSig> {
        self.alias_chain(receiver)
            .into_iter()
            .find_map(|t| self.messages.get(&(t, message.to_string())))
    }

    /// Walks the alias chain starting at `name` and returns the underlying
    /// type name. Falls back to `name` itself when there's no alias entry,
    /// and is bounded against cycles by a depth cap.
    pub fn resolve_alias<'a>(&'a self, name: &'a str) -> &'a str {
        let mut current = name;
        let mut depth = 0;
        while depth < 20 {
            match self.aliases.get(current) {
                Some(next) => {
                    current = next.as_str();
                    depth += 1;
                }
                None => break,
            }
        }
        current
    }

    /// The type `name` stands for, if it is what a function gives:
    /// `List` for `sort`.
    pub fn given_by<'a>(&'a self, name: &'a str) -> &'a str {
        match self.aliases.get(name) {
            Some(built) if self.given.contains(name) => built,
            _ => name,
        }
    }

    pub fn knows_type(&self, name: &str) -> bool {
        self.types.contains(name) || self.generic_types.contains_key(name)
    }
}

pub fn check(module: &Module) -> Vec<CanonError> {
    check_with_entry(module, 0)
}

/// The compiler's front-door check: the format phase fused with the
/// semantic checker, over a loaded target. Formatting is part of the
/// language, so each user-authored source that has drifted from
/// canonical form contributes a `FormatError` (spanning its first
/// divergence) to the same error list as sort-order and type errors —
/// one run reports both. Skips `.md` assets (their `LoadedSource`
/// carries synthesized Canon the author never edits) and sources that
/// don't parse (the parse diagnostic is better located); bundled
/// packages never appear in `local_sources`. `check_with_entry` stays
/// the AST-only layer for callers without source text (fixtures,
/// synthetic-module tests).
pub fn check_loaded(loaded: &crate::loader::LoadResult) -> Vec<CanonError> {
    let mut errors: Vec<CanonError> = loaded
        .local_sources
        .iter()
        .filter(|src| src.path.extension().and_then(|e| e.to_str()) != Some("md"))
        .filter_map(|src| {
            let file = crate::loader::file_id_of(&src.path);
            import_error(src, file).or_else(|| crate::formatter::format_error(&src.source, file))
        })
        .collect();
    errors.extend(check_semantics(loaded));
    errors
}

/// A function written as a type (`-> Sort`), or a type as a function
/// (`-> percent`).
fn case_errors(loaded: &crate::loader::LoadResult) -> Vec<CanonError> {
    let mut functions: HashSet<&str> = crate::ast::builtin_pipe_vocabulary().collect();
    let mut types: HashSet<&str> = HashSet::new();
    for item in &loaded.module.items {
        if let Item::TypeDef(td) = item {
            let name = td.name.name.as_str();
            if td.function {
                functions.insert(name.split('<').next().unwrap_or(name));
            } else {
                types.insert(name);
            }
        }
    }
    let mut errors = Vec::new();
    for src in &loaded.local_sources {
        // A dependency is published as it stands.
        let dependency = src.path.iter().any(|s| s.to_string_lossy().contains('@'));
        if dependency || src.path.extension().is_some_and(|e| e == "md") {
            continue;
        }
        let file = crate::loader::file_id_of(&src.path);
        let Ok(tokens) = crate::lexer::Scanner::in_file(&src.source, file).scan_tokens() else {
            continue;
        };
        let mut parser = crate::parser::Parser::surface(tokens.clone());
        if parser.parse().is_err() {
            continue;
        }
        // What the file means by a name several modules declare.
        let spellings = loaded.spellings.get(&file);
        let is = |kind: &HashSet<&str>, name: &str| {
            let spelled = spellings.and_then(|names| names.get(name));
            kind.contains(spelled.map_or(name, String::as_str))
        };
        let wrong = tokens
            .iter()
            .filter(|t| is(&functions, &t.lexeme) && !is(&types, &t.lexeme))
            .filter(|t| t.kind == crate::lexer::TokenKind::Ident)
            .map(|t| (t.lexeme.as_str(), "a function", t.span));
        let wrong = wrong.chain(parser.functions().0.iter().filter_map(|f| {
            let name = f.name.as_str();
            (is(&types, name) && !is(&functions, name)).then_some((name, "a type", f.span))
        }));
        errors.extend(wrong.map(|(name, what, span)| {
            let lower = crate::ast::lowercased(name);
            let (written, right) = match what {
                "a type" => (lower.as_str(), name),
                _ => (name, lower.as_str()),
            };
            CanonError::CheckError {
                message: format!("`{written}` is {what}: write `{right}`"),
                span,
            }
        }));
    }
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
    let entry = check_entry(&stated, loaded.entry_items_start, loaded.library);
    // A type argument failing a bound (`Sort` of a `Person` without
    // `Ord`) is reported at the program's call; what it then breaks
    // inside the bundled schemas says nothing more.
    let unsatisfied = loaded
        .expand_errors
        .iter()
        .any(|e| e.message().contains(crate::monomorph::UNSATISFIED));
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
    // A law is checked over several choices of its types.
    let mut seen = HashSet::new();
    let laws: HashSet<u32> = loaded.laws.iter().map(|law| law.span.file).collect();
    errors.retain(|e| {
        let at = (e.span().start, e.span().file);
        !laws.contains(&at.1) || seen.insert(at)
    });
    if let Some(refusal) = &loaded.refusal {
        errors.retain(|e| laws.contains(&e.span().file));
        if errors.is_empty() {
            errors.push(refusal.clone());
        }
    }
    let declared = loaded.module.items.iter().filter_map(|item| match item {
        Item::TypeDef(td) if td.function => Some(crate::ast::plain_name(&td.name.name)),
        _ => None,
    });
    let mut functions: HashSet<&str> = crate::ast::builtin_pipe_vocabulary().collect();
    functions.extend(declared.map(|name| name.split('<').next().unwrap_or(name)));
    let mut errors: Vec<CanonError> = errors
        .into_iter()
        .map(|e| e.reworded(|message| crate::ast::in_lowercase(message, &functions)))
        .collect();
    errors.extend(case_errors(loaded));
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
             prelude, and nothing else; run `canon check --fix`",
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

/// Variant of `check` that limits per-file ordering rules (free-function
/// and type-definition alphabetical order) to items at or after
/// `entry_items_start`. Items before that index originated from `use`
/// imports and follow their own ordering — they are not the entry file's
/// concern.
pub fn check_with_entry(module: &Module, entry_items_start: usize) -> Vec<CanonError> {
    check_entry(module, entry_items_start, false)
}

/// `check_with_entry`, for a library too: one with no entry, whose
/// declarations are all entry items.
fn check_entry(module: &Module, entry_items_start: usize, library: bool) -> Vec<CanonError> {
    let mut errors = Vec::new();
    let symbols = collect_symbols(module, &mut errors);

    // A type the program declares is out of sight of the code it imports:
    // the prelude's `Map<K, V>` doesn't see a program's `K`.
    let declared = |items: &[Item]| -> HashSet<String> {
        items
            .iter()
            .filter_map(|item| match item {
                Item::TypeDef(td) => Some(td.name.name.clone()),
                Item::Function(_) => None,
            })
            .collect()
    };
    let start = entry_items_start.min(module.items.len());
    let imported = declared(&module.items[..start]);
    let unseen: HashSet<String> = declared(&module.items[start..])
        .into_iter()
        .filter(|name| !imported.contains(name))
        .collect();
    let mut main_found = false;
    for (i, item) in module.items.iter().enumerate() {
        match item {
            Item::Function(func) => check_function(func, &symbols, &mut errors, &mut main_found),
            Item::TypeDef(td) => {
                let unseen = if i < start { Some(&unseen) } else { None };
                check_type_def(td, &symbols, unseen, &mut errors)
            }
        }
    }

    // Detect HTTP entries (free functions returning `Response` or
    // `Result<Response, _>`). See the entry-point rule in the language
    // spec (docs/src/spec/functions.md).
    let http_entries: Vec<&FunctionDef> = module.items[entry_items_start..]
        .iter()
        .filter_map(|item| match item {
            Item::Function(func)
                if func.receiver.is_none()
                    && entry_world_of(&func.return_ty) == Some(EntryWorld::Http) =>
            {
                Some(func)
            }
            _ => None,
        })
        .collect();

    let http_entry_name = http_entries.first().map(|f| f.name.name.as_str());

    check_ordering(module, entry_items_start, http_entry_name, &mut errors);

    // Detect the web-app entry triple (view / init / update, see
    // docs/src/reference/web-target.md). Scanned over the whole module —
    // the marker newtypes (`Init` / `Update`) alias-resolve to the model
    // through type definitions that may live in sibling files, and the
    // detection is uniqueness-guarded so imports can't create a false
    // positive. Codegen resolves it the same way.
    let web_entry = crate::ast::find_web_entry(&module.items);

    // A test file's entry is its tests: `canon test` synthesises the
    // `main` that runs them, so the file is entry-shaped without
    // declaring one. Scoped to the entry file's own items — an imported
    // `TestResult` newtype must not stand in for a missing entry.
    let test_entry = crate::ast::has_test_entry(
        &module.items[entry_items_start..],
        &capabilities(&module.items),
    );

    // `canon test` runs the equations of the file it is given, when nothing
    // else is its entry. One that no law reads would say nothing anywhere
    // else, true or false.
    let tested = test_entry && !main_found && http_entries.is_empty() && web_entry.is_none();
    for (i, item) in module.items.iter().enumerate() {
        match item {
            Item::Function(f)
                if f.name.name == crate::ast::EQUATION
                    && !f.is_law()
                    && !(tested && i >= entry_items_start) =>
            {
                let said = crate::formatter::emit_item(item);
                errors.push(CanonError::CheckError {
                    message: format!(
                        "nothing runs `{}`: it is an example, not a law, so it goes in \
                         a `*_test.can` file, where `canon test` checks it",
                        said.trim()
                    ),
                    span: f.span,
                });
            }
            _ => {}
        }
    }

    match (main_found, http_entries.len(), web_entry.is_some()) {
        // CLI program: `main` exists, no other entry. Existing behaviour.
        (true, 0, false) => {}
        // Test file: the tests are the entry.
        (false, 0, false) if test_entry => {}
        // A library: its declarations are the entry.
        (false, 0, false) if library => {}
        // Malformed: no entry shape is present.
        (false, 0, false) => {
            errors.push(CanonError::CheckError {
                message: "no entry point defined: expected a CLI entry (`Stdout => Run`), an \
                          HTTP handler (`Request => Response`), or a web-app triple (a \
                          `Model => Html` view with its `Unit => Init` and `Model * Msg => Model` \
                          constructors)."
                    .to_string(),
                span: module.span,
            });
            // Migration: the retired `Args => Exit` entry shape. Teach
            // the rewrite at the declaration that used it.
            for item in &module.items[entry_items_start..] {
                if let Item::Function(func) = item {
                    if is_retired_args_entry(func) {
                        errors.push(CanonError::CheckError {
                            message: "`Args => Exit` is no longer an entry: write \
                                      `Environment => Run` and read the argument vector with \
                                      `Environment -> Args`. An exact exit code is \
                                      `Exit -> Exited(n)`; a failure \
                                      is the `Err` the body returns."
                                .to_string(),
                            span: func.span,
                        });
                    }
                }
            }
        }
        // Mixed worlds: a component exports exactly one world.
        (true, n, _) if n > 0 => errors.push(CanonError::CheckError {
            message: format!(
                "mixed worlds: this module defines a CLI entry (`Stdout => Run`) and also `{}` \
                  returning `Response` (HTTP entry). A component exports exactly one world. \
                  Remove one.",
                http_entries[0].name.name
            ),
            span: http_entries[0].span,
        }),
        (true, 0, true) => errors.push(CanonError::CheckError {
            message: "mixed worlds: this module defines a CLI entry (`Stdout => Run`) and also \
                      the `init`/`update`/`view` triple (web app). A component exports \
                      exactly one world. Remove one."
                .to_string(),
            span: module.span,
        }),
        (false, n, true) if n > 0 => errors.push(CanonError::CheckError {
            message: format!(
                "mixed worlds: this module defines `{}` returning `Response` (HTTP entry) \
                  and also the `init`/`update`/`view` triple (web app). A component exports \
                  exactly one world. Remove one.",
                http_entries[0].name.name
            ),
            span: http_entries[0].span,
        }),
        // Ambiguous HTTP entry.
        (false, n, false) if n > 1 => errors.push(CanonError::CheckError {
            message: format!(
                "ambiguous HTTP entry: `{}` and `{}` both return `Response`. Exactly one \
                  free function may be the entry. Refactor helpers to return a non-world type.",
                http_entries[0].name.name, http_entries[1].name.name
            ),
            span: http_entries[1].span,
        }),
        // Exactly one HTTP entry: a well-formed `wasi:http/service`
        // program. Codegen routes it through `compile_http`.
        (false, 1, false) => {}
        // Web app: the triple is present and no other world competes.
        // Codegen routes it through `compile_web`.
        (false, 0, true) => {}
        _ => unreachable!(),
    }

    // Dead code is an error, not a warning: unreachable declarations are
    // not allowed to accumulate. (Empty for library modules — see
    // `lint_dead_code`.)
    errors.extend(lint_dead_code(module, entry_items_start));

    // Features the code generator doesn't implement yet are errors too, so
    // the accepted language and the implemented language stay the same set.
    let http_entry = match http_entries.as_slice() {
        [entry] if !main_found && web_entry.is_none() => Some(*entry),
        _ => None,
    };
    errors.extend(codegen_gap_errors(module, entry_items_start, http_entry));
    errors.extend(unknown_extern_errors(module, entry_items_start));

    errors
}

/// The WIT a module's bindings resolve against: its project's, else the
/// vendored WASI.
fn wit(module: &Module) -> &wit_parser::Resolve {
    module
        .wit
        .as_deref()
        .unwrap_or_else(|| crate::codegen::vendored_resolve())
}

/// A reachable binding imports a function some WIT declares — the
/// project's `wit/` or the vendored WASI — unless codegen lowers it
/// itself.
fn unknown_extern_errors(module: &Module, entry_items_start: usize) -> Vec<CanonError> {
    let reachable = reachable_decl_names(module, entry_items_start);
    module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Function(func) if reachable.contains(&decl_key(func)) => {
                Some((func, func.extern_wasm.as_ref()?))
            }
            _ => None,
        })
        .filter(|(_, ext)| {
            !crate::codegen::extern_is_fused(&ext.path)
                && crate::codegen::wit_func(wit(module), &ext.path).is_none()
        })
        .map(|(func, ext)| CanonError::CheckError {
            message: format!(
                "`{}` is not a function of any WIT the project declares (`wit/`)",
                ext.path
            ),
            span: func.name.span,
        })
        .collect()
}

/// The retired arg-reading entry shape `Args => Exit`: a lone `Args`
/// input (post-resolve it sits as the extracted receiver; pre-extraction
/// it is still a parameter) returning `Exit`, bare or `Result`-wrapped.
/// Recognized only to teach the rewrite in the missing-entry error.
fn is_retired_args_entry(func: &FunctionDef) -> bool {
    fn returns_exit(ty: &TypeExpr) -> bool {
        match ty {
            TypeExpr::Named { name, generics, .. } if generics.is_empty() => name == "Exit",
            TypeExpr::Named { name, generics, .. } if name == "Result" && !generics.is_empty() => {
                returns_exit(&generics[0])
            }
            _ => false,
        }
    }
    let lone_args_input = match (&func.receiver, func.params.as_slice()) {
        (Some(recv), []) => recv.name == "Args",
        (
            None,
            [Param {
                ty: TypeExpr::Named { name, generics, .. },
                ..
            }],
        ) => name == "Args" && generics.is_empty(),
        _ => false,
    };
    lone_args_input && returns_exit(&func.return_ty)
}

fn check_ordering(
    module: &Module,
    entry_items_start: usize,
    http_entry_name: Option<&str>,
    errors: &mut Vec<CanonError>,
) {
    let entry_items = &module.items[entry_items_start..];
    // Union variants and product fields are checked in check_type_expr (covers
    // every position they appear in, not just top-level TypeDef bodies).

    // Function declarations in the entry file must be alphabetical by
    // *surface* name — the single sequence `canon check --fix` sorts (constructors
    // spell their type name; a self-named constructor is rewritten to
    // `Self` by `resolve_new_syntax`, so map it back). Constructors,
    // shape implementations, and free functions all share the one
    // sequence: a per-receiver-only check would never compare two
    // anonymous arrows constructing different types. Equal surface names
    // (one shape's implementations for several receivers) keep their
    // written order — `canon check --fix`'s sort is stable, so the checker
    // accepts any order among equals. Imported items are exempt — they
    // follow their own file's ordering. `main` is also exempt: it's the
    // entry point, a distinguished role rather than a regular free
    // function, and forcing it into alphabetical position with peers (or
    // with synthesised mains produced by `canon test`) is arbitrary.
    let functions: HashSet<&str> = entry_items
        .iter()
        .filter_map(|item| match item {
            Item::TypeDef(td) if td.function => Some(td.name.name.as_str()),
            _ => None,
        })
        .collect();
    let funcs: Vec<(&str, crate::error::Span)> = entry_items
        .iter()
        .filter_map(|item| {
            if let Item::Function(func) = item {
                if func.name.name == "main"
                    || func.sides().is_some()
                    || Some(func.name.name.as_str()) == http_entry_name
                {
                    return None;
                }
                let message = crate::ast::message_shape(func).map(|(_, message)| message);
                let surface = if let Some(function) = message.and_then(|m| functions.get(&*m)) {
                    function
                } else if func.name.name == "Self" {
                    func.receiver
                        .as_ref()
                        .map(|r| r.name.as_str())
                        .unwrap_or(func.name.name.as_str())
                } else {
                    func.name.name.as_str()
                };
                // Minted instantiations (`Inserted<String, Int>` — a `<`
                // can't appear in a source-declared name) are compiler
                // output appended after the source items, not part of
                // the file's ordering.
                if crate::monomorph::instantiation_head(surface).is_some() {
                    return None;
                }
                return Some((surface, func.name.span));
            }
            None
        })
        .collect();
    check_sorted_named("function declaration", &funcs, errors);

    // Type definitions in the entry file must be alphabetical.
    let type_defs: Vec<(&str, crate::error::Span)> = entry_items
        .iter()
        .filter_map(|item| {
            if let Item::TypeDef(td) = item {
                if td.function || crate::monomorph::instantiation_head(&td.name.name).is_some() {
                    return None;
                }
                Some((td.name.name.as_str(), td.name.span))
            } else {
                None
            }
        })
        .collect();
    check_sorted_named("type definition", &type_defs, errors);
}

fn check_sorted_named(
    kind: &str,
    items: &[(&str, crate::error::Span)],
    errors: &mut Vec<CanonError>,
) {
    for window in items.windows(2) {
        let (prev, prev_span) = window[0];
        let (next, span) = window[1];
        if prev_span.file == span.file
            && crate::ast::plain_name(next) < crate::ast::plain_name(prev)
        {
            errors.push(CanonError::CheckError {
                message: format!(
                    "{}s must be in alphabetical order: `{}` should come before `{}`",
                    kind, next, prev
                ),
                span,
            });
        }
    }
}

/// Dead-code lint: entry-file declarations not reachable from the
/// entry point (`main` or the HTTP handler).
///
/// Canon has no private visibility and no comments — the code *is* the
/// documentation — so unreachable declarations are pure noise and get
/// flagged (see the language spec § Dead Code). The walk is name-based and
/// conservative: a method call `x.foo()` marks every declaration named
/// `foo`, a type mention marks the type and (through its definition)
/// its variants, and declarations sharing a name (trait impls,
/// validated constructors) live or die together.
///
/// Returns one error per unused name. Empty when the module has no
/// entry point: a library's declarations are all exported surface, so
/// there is nothing to flag. Only entry-file items
/// (`entry_items_start..`) are reported — imported files are their own
/// compilation concern.
pub fn lint_dead_code(module: &Module, entry_items_start: usize) -> Vec<CanonError> {
    let entry_items = &module.items[entry_items_start..];

    let mut seeds: HashSet<String> = HashSet::new();
    for item in entry_items {
        if let Item::Function(func) = item {
            if func.receiver.is_none()
                && (func.name.name == "main"
                    || entry_world_of(&func.return_ty) == Some(EntryWorld::Http))
            {
                seeds.insert(func.name.name.clone());
            }
        }
    }
    if seeds.is_empty() {
        return Vec::new();
    }
    // An equation uses what it compares.
    for item in entry_items {
        if let Item::Function(func) = item {
            if func.sides().is_some() {
                seeds.insert(func.name.name.clone());
            }
        }
    }

    // name -> union of names referenced by every declaration of it.
    let mut refs: HashMap<String, HashSet<String>> = HashMap::new();
    // An imported generic can be the only caller of a local family
    // member. For example, List<Ticket> -> Sort uses Ticket^2 => Ord.
    for item in &module.items[..entry_items_start] {
        if let Item::Function(f) = item {
            for bound in f.generic_params.iter().filter_map(|p| p.bound.as_ref()) {
                collect_type_names(bound, refs.entry(decl_key(f)).or_default());
            }
        }
    }
    let mut declared_order: Vec<String> = Vec::new();
    let mut declared: HashSet<String> = HashSet::new();
    for item in entry_items {
        let (name, out) = match item {
            Item::Function(func) => {
                let mut out = HashSet::new();
                if let Some(r) = &func.receiver {
                    out.insert(r.name.clone());
                }
                for p in &func.params {
                    collect_type_names(&p.ty, &mut out);
                }
                collect_type_names(&func.return_ty, &mut out);
                for e in &func.body.exprs {
                    collect_expr_names(e, &mut out);
                }
                // A type's JSON key (`FooBar => JsonKey { "fooBar" }`)
                // lives with the type: the derived reader and writer
                // that spell it are no declaration of the entry's.
                if func.name.name == "JsonKey" {
                    if let Some(input) = &func.receiver {
                        refs.entry(input.name.clone())
                            .or_default()
                            .insert("JsonKey".to_string());
                    }
                }
                // A self-constructor (`() => IndexBody { … }`, rewritten
                // to name `Self` with receiver `IndexBody`) is reached
                // through a `IndexBody()` call, which references the
                // *type* name, not `Self`. Key it under the receiver so
                // reachability connects — otherwise every anonymous/
                // self constructor reads as dead code.
                let key = if func.name.name == "Self" {
                    func.receiver
                        .as_ref()
                        .map(|r| r.name.clone())
                        .unwrap_or_else(|| func.name.name.clone())
                } else {
                    func.name.name.clone()
                };
                (key, out)
            }
            Item::TypeDef(td) => {
                let mut out = HashSet::new();
                collect_type_names(&td.body, &mut out);
                // A union is alive through its variants: dispatching on
                // `Dark()` uses `Mode = Dark + Light` even when `Mode`
                // itself is never spelled. Record the reverse edge
                // variant → union.
                if let TypeExpr::Union { variants, .. } = &td.body {
                    for v in variants {
                        if let TypeExpr::Named { name: vname, .. } = v {
                            refs.entry(vname.clone())
                                .or_default()
                                .insert(td.name.name.clone());
                        }
                    }
                }
                (td.name.name.clone(), out)
            }
        };
        if declared.insert(name.clone()) {
            declared_order.push(name.clone());
        }
        refs.entry(name).or_default().extend(out);
    }

    let mut reached: HashSet<String> = HashSet::new();
    let mut queue: Vec<String> = seeds.into_iter().collect();
    while let Some(n) = queue.pop() {
        if !reached.insert(n.clone()) {
            continue;
        }
        // A minted instantiation keeps its schema alive: `Box<Int>`
        // reaches the `Box` declaration it was expanded from, so a
        // schema is dead exactly when no instantiation of it is used.
        if let Some(head) = crate::monomorph::instantiation_head(&n) {
            queue.push(head.to_string());
        }
        if let Some(out) = refs.get(&n) {
            for o in out {
                if !reached.contains(o) {
                    queue.push(o.clone());
                }
            }
        }
    }

    // Span lookup for reporting: the first declaration of each name.
    let mut spans: HashMap<&str, crate::error::Span> = HashMap::new();
    for item in entry_items {
        let (name, span) = match item {
            Item::Function(func) => {
                let key = if func.name.name == "Self" {
                    func.receiver
                        .as_ref()
                        .map(|r| r.name.as_str())
                        .unwrap_or(func.name.name.as_str())
                } else {
                    func.name.name.as_str()
                };
                (key, func.name.span)
            }
            Item::TypeDef(td) => (td.name.name.as_str(), td.name.span),
        };
        spans.entry(name).or_insert(span);
    }

    declared_order
        .iter()
        .filter(|n| !reached.contains(*n))
        .map(|n| CanonError::CheckError {
            message: format!(
                "`{}` is never used: dead code is not allowed to accumulate; \
                 delete it or wire it into the program",
                n
            ),
            span: spans.get(n.as_str()).copied().unwrap_or_default(),
        })
        .collect()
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
                collect_type_names(&arm.return_ty, out);
                for e in &arm.body.exprs {
                    collect_expr_names(e, out);
                }
            }
        }
        Expr::Try { inner, .. } | Expr::Await { inner, .. } => collect_expr_names(inner, out),
        Expr::Lambda {
            params,
            return_ty,
            body,
            ..
        } => {
            for p in params {
                collect_type_names(&p.ty, out);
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
                if let JsonLitPart::Interp(e) = p {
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
                if let HtmlLitPart::Interp(e) = p {
                    out.insert("Escaped".to_string());
                    collect_expr_names(e, out);
                }
            }
        }
        Expr::FormatLit { parts, .. } => {
            for p in parts {
                if let FormatLitPart::Interp(e) = p {
                    out.insert("String".to_string());
                    collect_expr_names(e, out);
                }
            }
        }
        Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {}
    }
}

// ---------------------------------------------------------------------------
// Known codegen gaps
//
// A few features parse and type-check structurally but are not implemented
// by the code generator yet. Accepting them would be a silent trap — the
// program passes `canon check`, then fails (or miscompiles) at `canon build`.
// So reaching one of these features is a hard checker error: the accepted
// language and the implemented language stay the same set, and a clean check
// guarantees the build won't fail in code generation.
//
// `CODEGEN_GAPS` below is the single source of truth for the list; the doc
// page (docs/src/reference/codegen-gaps.md) mirrors it in prose and
// `tests/codegen_gaps.rs` pins that every gap here is documented there.
// ---------------------------------------------------------------------------

/// One feature the checker rejects because the code generator does not
/// implement it yet. See the module-level comment above and the doc page.
#[derive(Debug)]
pub struct CodegenGap {
    /// Short description, phrased to read both inside the error sentence
    /// and as the heading for this gap in `codegen-gaps.md`. The doc-mirror
    /// test matches on this string verbatim, so the two stay in lockstep.
    pub title: &'static str,
}

/// A binding whose WIT parameter the extern lowering can't pass (a
/// record, option or variant, a list of narrow elements) or whose result
/// it can't read back (a tuple of mixed types, flags, `char`).
pub const GAP_BINDING_SHAPE: CodegenGap = CodegenGap {
    title: "binding parameters and results beyond the lowered shapes",
};

/// Bindings the `wasi:http/service` world can't lower: the fused
/// sequences but fetch (file read and write, stdout's stream) and any binding
/// whose WIT carries a `stream` or `future`, which lean on imports only the
/// CLI world has.
pub const GAP_HTTP_WORLD_IMPORTS: CodegenGap = CodegenGap {
    title: "fused and stream-carrying bindings in the `wasi:http/service` world",
};

/// `Stream<T>` beyond `Stream<String>`.
/// The runtime carries one element type — a string chunk — so a stream
/// of anything else has no lowering.
pub const GAP_STREAM: CodegenGap = CodegenGap {
    title: "`Stream<T>` beyond `Stream<String>`",
};

/// Every codegen gap the checker rejects, in the same order as the doc page.
/// Single source of truth for the list.
pub const CODEGEN_GAPS: &[CodegenGap] = &[GAP_BINDING_SHAPE, GAP_HTTP_WORLD_IMPORTS, GAP_STREAM];

fn gap_error(gap: &CodegenGap, detail: &str, span: crate::error::Span) -> CanonError {
    CanonError::CheckError {
        message: format!(
            "{detail}: the code generator does not implement {} yet, so this program \
             cannot build. Tracked in docs/src/reference/codegen-gaps.md",
            gap.title
        ),
        span,
    }
}

/// Scan a fully-loaded module for use of features the code generator doesn't
/// implement yet — see the module-level comment above. Everything is scanned
/// only for declarations *reachable* from the entry: the loader is
/// file-granular, so unreachable sibling bindings would be noise, and
/// `prune_to_reachable` drops them before codegen sees the module. What the
/// checker judges and what the build compiles are the same set.
pub fn codegen_gap_errors(
    module: &Module,
    entry_items_start: usize,
    http_entry: Option<&FunctionDef>,
) -> Vec<CanonError> {
    let reachable = reachable_decl_names(module, entry_items_start);

    // Alias map so payload checks can chase user newtypes (`Duration =
    // Int`) to the scalar they erase to. Borrows only — every consumer
    // reads.
    let mut type_defs: HashMap<&str, &TypeExpr> = HashMap::new();
    for item in &module.items {
        if let Item::TypeDef(td) = item {
            type_defs.insert(td.name.name.as_str(), &td.body);
        }
    }

    let lowered = crate::codegen::lowered_externs(module);
    let mut errors = Vec::new();
    for item in &module.items {
        let Item::Function(func) = item else { continue };
        if !reachable.contains(&decl_key(func)) {
            continue;
        }
        if let Some(elem) = non_string_stream(func, &type_defs) {
            errors.push(gap_error(
                &GAP_STREAM,
                &format!("`Stream<{elem}>` in this signature"),
                func.name.span,
            ));
        }
        // A binding can hide a stream: Canon has no surface for `stream`
        // or `future`, so `wasi:cli/stdin`'s
        // `func() -> tuple<stream<u8>, future<…>>` is spelled
        // `Unit => Result<Stdin, IoError>` and `sig_mentions` sees
        // nothing. Codegen then types the import from the Canon
        // signature and the component fails to instantiate against a
        // host that has the real shape — a build that passed both check
        // and build. The vendored WIT is the only place the shape shows.
        if let Some(ext) = &func.extern_wasm {
            // The one stream parameter codegen pumps has to be spelled
            // as the stream it is: `String => …` would hand it a
            // string where a stage belongs.
            if crate::codegen::extern_takes_stream(&ext.path)
                && !func
                    .params
                    .iter()
                    .find(|p| !type_roots_at(&p.ty, "Unit", &type_defs))
                    .is_some_and(|p| type_roots_at(&p.ty, "Stream", &type_defs))
            {
                errors.push(gap_error(
                    &GAP_STREAM,
                    &format!(
                        "`{}` takes a `stream`, which Canon spells `Stream<String>`",
                        ext.path
                    ),
                    func.name.span,
                ));
            }
            if crate::codegen::extern_uses_async_value(wit(module), &ext.path)
                && !crate::codegen::extern_returns_byte_stream(wit(module), &ext.path)
                && !crate::codegen::extern_is_fused(&ext.path)
            {
                errors.push(gap_error(
                    &GAP_STREAM,
                    &format!(
                        "`{}` has a `stream` or `future` in its WIT signature",
                        ext.path
                    ),
                    func.name.span,
                ));
            }
        }
        // A binding its WIT declares lowers unless a parameter is one
        // the extern lowering can't pass or the result one it can't
        // read back; a stream or future is reported above.
        if let Some(ext) = &func.extern_wasm {
            if !crate::codegen::extern_is_fused(&ext.path)
                && !crate::codegen::extern_uses_async_value(wit(module), &ext.path)
                && crate::codegen::wit_func(wit(module), &ext.path).is_some()
                && !lowered.contains(&ext.path)
            {
                errors.push(gap_error(
                    &GAP_BINDING_SHAPE,
                    &format!("`{}`", ext.path),
                    func.name.span,
                ));
            }
        }
    }

    // `wasi:http/service` world: mirror `WasmGen::new_http`, which imports
    // every extern after its fixed block but a fused or stream-carrying
    // one. Codegen is handed the pruned module (`prune_to_reachable`), so
    // an unreached sibling binding is not in that block and must not be
    // reported here.
    if let Some(entry) = http_entry {
        let unlowered = |path: &str| {
            !crate::ast::HTTP_WORLD_IMPORT_PREFIXES
                .iter()
                .any(|p| path.starts_with(p))
                && path != crate::codegen::WASI_HTTP_CLIENT_SEND
                && (crate::codegen::extern_is_fused(path)
                    || crate::codegen::extern_uses_async_value(wit(module), path))
        };
        let mut offending: Vec<&str> = module
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Function(f) if reachable.contains(&decl_key(f)) => f
                    .extern_wasm
                    .as_ref()
                    .map(|e| e.path.as_str())
                    .filter(|p| unlowered(p)),
                _ => None,
            })
            .collect();
        offending.sort_unstable();
        offending.dedup();
        if !offending.is_empty() {
            errors.push(gap_error(
                &GAP_HTTP_WORLD_IMPORTS,
                &format!(
                    "an HTTP handler can't call a fused or stream-carrying binding, \
                     and this program reaches {}",
                    offending.join(", ")
                ),
                entry.name.span,
            ));
        }
    }
    errors
}

/// Whether any type in the function's signature (parameters or return)
/// mentions `ty_name`.
/// Whether `ty` is `root` or a newtype chain ending at it (`Stdin =
/// Stream<String>` roots at `Stream`).
fn type_roots_at(ty: &TypeExpr, root: &str, type_defs: &HashMap<&str, &TypeExpr>) -> bool {
    let mut current = ty;
    for _ in 0..20 {
        let TypeExpr::Named { name, generics, .. } = current else {
            return false;
        };
        if name == root {
            return true;
        }
        if !generics.is_empty() {
            return false;
        }
        match type_defs.get(name.as_str()) {
            Some(next) => current = next,
            None => return false,
        }
    }
    false
}

/// The element of the first `Stream<…>` in a signature whose chain does
/// not end at `String` — the one element type the runtime carries
/// (`stream`) — rendered for the diagnostic. `None` when every stream
/// in the signature is one of strings.
fn non_string_stream(func: &FunctionDef, type_defs: &HashMap<&str, &TypeExpr>) -> Option<String> {
    fn walk(ty: &TypeExpr, type_defs: &HashMap<&str, &TypeExpr>) -> Option<String> {
        match ty {
            TypeExpr::Named { name, generics, .. } => {
                if name == "Stream"
                    && !matches!(generics.as_slice(), [g] if type_roots_at(g, "String", type_defs))
                {
                    return Some(match generics.as_slice() {
                        [TypeExpr::Named { name, .. }] => name.clone(),
                        _ => "…".to_string(),
                    });
                }
                generics.iter().find_map(|g| walk(g, type_defs))
            }
            TypeExpr::Union { variants, .. } => variants.iter().find_map(|v| walk(v, type_defs)),
            TypeExpr::Product { fields, .. } => fields.iter().find_map(|f| walk(f, type_defs)),
            TypeExpr::Repeat { ty, .. } => walk(ty, type_defs),
            TypeExpr::Function {
                params, return_ty, ..
            } => params
                .iter()
                .find_map(|p| walk(p, type_defs))
                .or_else(|| walk(return_ty, type_defs)),
        }
    }
    func.params
        .iter()
        .find_map(|p| walk(&p.ty, type_defs))
        .or_else(|| walk(&func.return_ty, type_defs))
}

/// The name a function declaration is reached *by*: its own name, except a
/// self-constructor (rewritten to `Self`) is reached through its receiver
/// type name — mirrors the keying in `lint_dead_code`.
pub(crate) fn decl_key(func: &FunctionDef) -> String {
    if func.name.name == "Self" {
        func.receiver
            .as_ref()
            .map(|r| r.name.clone())
            .unwrap_or_else(|| func.name.name.clone())
    } else {
        func.name.name.clone()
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

/// The module reduced to what `roots` reach.
pub(crate) fn prune_to_reached(module: &Module, roots: &[Item]) -> Module {
    let mut queue = Vec::new();
    for item in roots {
        let (name, out) = item_refs(item);
        queue.push(name);
        queue.extend(out);
    }
    let reached = reached(module, queue);
    Module {
        imports: Vec::new(),
        items: module
            .items
            .iter()
            .filter(|item| reached.contains(&item_refs(item).0))
            .cloned()
            .collect(),
        span: module.span,
        wit: module.wit.clone(),
    }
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
pub fn prune_to_reachable(module: &Module, entry_items_start: usize) -> Module {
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

/// What `canonc` compiles for a loaded program: the text of every
/// declaration the entry reaches, as written, in load order, each once.
/// A type the program declares hides a dependency's of the same name.
pub fn reachable_source(loaded: &crate::loader::LoadResult) -> String {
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
            Item::Function(f) => !f.params.iter().any(|p| {
                matches!(&p.ty, TypeExpr::Named { name, .. } if functions.contains(name.as_str()))
            }) && !f.receiver.as_ref().is_some_and(|r| functions.contains(r.name.as_str())),
        };
        if !keep && index < loaded.entry_items_start {
            start -= 1;
        }
        index += 1;
        keep
    });
    let pruned = prune_to_reachable(&module, start);
    // `found-3.Read` becomes `Found3Read`, or another word if the program
    // writes that one.
    let mut word = "Found".to_string();
    let written = |word: &str| {
        let digit = |rest: &str| rest.starts_with(|c: char| c.is_ascii_digit());
        let mut texts = loaded.texts.values();
        texts.any(|text| text.split(word).skip(1).any(digit))
    };
    while written(&word) {
        word.push('d');
    }
    let mut spellings = loaded.spellings.clone();
    for spelling in spellings.values_mut().flat_map(HashMap::values_mut) {
        if let Some(rest) = spelling.strip_prefix(crate::loader::FOUND) {
            *spelling = format!("{word}-{rest}");
        }
    }
    let mut seen = HashSet::new();
    let mut out = String::new();
    for item in &pruned.items {
        let span = match item {
            Item::Function(f) => f.span,
            Item::TypeDef(t) => t.span,
        };
        let Some(text) = loaded.texts.get(&span.file) else {
            continue;
        };
        if span.end <= span.start {
            continue;
        }
        let text = &text[span.start..span.end];
        if seen.insert((span.file, span.start)) {
            match spellings.get(&span.file) {
                Some(spellings) => out.push_str(&respelled(text, spellings)),
                None => out.push_str(text),
            }
            out.push_str("\n\n");
        }
    }
    out
}

/// `text` with each name two modules declare written as one type name
/// of its own: `billing.Id` becomes `BillingId`.
pub fn respelled(text: &str, spellings: &HashMap<String, String>) -> String {
    let Ok(tokens) = crate::lexer::Scanner::new(text).scan_tokens() else {
        return text.to_string();
    };
    let mut out = String::new();
    let mut at = 0;
    for token in tokens {
        let Some(spelling) = spellings.get(&crate::ast::capitalised(&token.lexeme)) else {
            continue;
        };
        if token.kind != crate::lexer::TokenKind::Ident {
            continue;
        }
        out.push_str(&text[at..token.span.start]);
        let word: String = spelling
            .split(['.', '-', '@', '/', ':'])
            .filter(|part| !part.is_empty())
            .map(crate::ast::capitalised)
            .collect();
        if token.lexeme.starts_with(char::is_lowercase) {
            out.push_str(&crate::ast::lowercased(&word));
        } else {
            out.push_str(&word);
        }
        at = token.span.end;
    }
    out.push_str(&text[at..]);
    out
}

/// The reachability key of an item and the set of names it references.
/// Shared shape with `lint_dead_code`'s inline collection.
fn item_refs(item: &Item) -> (String, HashSet<String>) {
    match item {
        Item::Function(func) => {
            let mut out = HashSet::new();
            if let Some(r) = &func.receiver {
                out.insert(r.name.clone());
            }
            for p in &func.params {
                collect_type_names(&p.ty, &mut out);
            }
            collect_type_names(&func.return_ty, &mut out);
            for e in &func.body.exprs {
                collect_expr_names(e, &mut out);
            }
            (decl_key(func), out)
        }
        Item::TypeDef(td) => {
            let mut out = HashSet::new();
            collect_type_names(&td.body, &mut out);
            (td.name.name.clone(), out)
        }
    }
}

/// Build a module's `SymbolTable`, discarding diagnostics. Tooling
/// entry point — LSP completion needs the alias/variant/method indexes
/// over a possibly half-typed buffer, where duplicate-definition noise
/// (the buffer plus its own import closure) is expected and harmless.
pub(crate) fn symbols_for_tooling(module: &Module) -> SymbolTable {
    let mut errors = Vec::new();
    collect_symbols(module, &mut errors)
}

fn collect_symbols(module: &Module, errors: &mut Vec<CanonError>) -> SymbolTable {
    let mut types: HashSet<String> = BUILTIN_TYPES.iter().map(|s| s.to_string()).collect();
    let mut generic_types: HashMap<String, Vec<String>> = BUILTIN_GENERIC_TYPES
        .iter()
        .map(|(s, arity)| {
            let params = (0..*arity).map(|i| format!("${}", i + 1)).collect();
            (s.to_string(), params)
        })
        .collect();
    let mut variant_of: HashMap<String, String> = HashMap::new();

    variant_of.insert("None".to_string(), "Option".to_string());
    variant_of.insert("Some".to_string(), "Option".to_string());
    variant_of.insert("Ok".to_string(), "Result".to_string());
    variant_of.insert("Err".to_string(), "Result".to_string());
    types.insert("None".to_string());
    types.insert("Some".to_string());
    types.insert("Ok".to_string());
    types.insert("Err".to_string());
    variant_of.insert("False".to_string(), "Bool".to_string());
    variant_of.insert("True".to_string(), "Bool".to_string());
    let mut union_members: HashMap<String, Vec<String>> = [
        ("Bool", ["False", "True"]),
        ("Option", ["None", "Some"]),
        ("Result", ["Err", "Ok"]),
    ]
    .into_iter()
    .map(|(u, vs)| (u.to_string(), vs.map(String::from).to_vec()))
    .collect();

    let mut type_canon: HashMap<String, String> = HashMap::new();
    for item in &module.items {
        if let Item::TypeDef(td) = item {
            let name = td.name.name.clone();
            // Declaration-side parameters are part of the type's
            // identity (positionally normalized), so `Map<K, V> = …`
            // and a parameter-free `Map = …` never merge.
            let canon = crate::ast::type_def_canonical(td);
            let already_known = types.contains(&name) || generic_types.contains_key(&name);
            if already_known {
                // Structurally identical duplicates merge — type
                // equality is syntactic (one canonical spelling per
                // type), so `Length = Int` declared by two loaded files
                // is one type, not a clash. Only a *differing* body
                // under the same name is an error.
                if type_canon.get(&name) != Some(&canon) {
                    errors.push(CanonError::CheckError {
                        message: format!("duplicate type definition `{}`", name),
                        span: td.name.span,
                    });
                }
            } else if td.generic_params.is_empty() {
                types.insert(name.clone());
                type_canon.insert(name, canon);
            } else {
                let params = td
                    .generic_params
                    .iter()
                    .map(|g| g.name.name.clone())
                    .collect();
                generic_types.insert(name.clone(), params);
                type_canon.insert(name, canon);
            }
        }
    }

    for item in &module.items {
        if let Item::TypeDef(td) = item {
            if let TypeExpr::Union { variants, .. } = &td.body {
                for variant in variants {
                    if let TypeExpr::Named { name, generics, .. } = variant {
                        let name_s = name.clone();
                        // A variant may also have its own TypeDef (carrying a
                        // payload). Register `types` only if it isn't already
                        // there, but always record the variant → union link
                        // so dispatch patterns and constructor-type lookups
                        // resolve correctly. A generic-applied variant
                        // (`Node<K, V>` inside `Map<K, V> = Empty + Node<K, V>`)
                        // records the link under its head name; its own
                        // parameterized TypeDef supplies the type entry.
                        if generics.is_empty()
                            && !types.contains(&name_s)
                            && !generic_types.contains_key(&name_s)
                        {
                            types.insert(name_s.clone());
                        }
                        let members = union_members.entry(td.name.name.clone()).or_default();
                        if !members.contains(&name_s) {
                            members.push(name_s.clone());
                        }
                        variant_of
                            .entry(name_s)
                            .or_insert_with(|| td.name.name.clone());
                    }
                }
            }
        }
    }

    // Field access table. Two shapes of typedef contribute:
    //
    //   * `T = A * B * ...`  — a real product; each named component is a
    //     field on `T`.
    //   * `T = U`           — a newtype alias; `T` has a single field
    //     named after the underlying type `U` (see the language spec § "Newtypes
    //     Are 1-Component Products"). This makes `value.U` a valid
    //     unwrap expression: `Greeting("hi").String` yields the inner
    //     `String`. Method lookup still walks the alias chain (so
    //     `Greeting("hi").print()` works without an explicit unwrap),
    //     but the unwrap form exists for cases where the explicit step
    //     reads more clearly.
    let mut product_fields: HashMap<String, Vec<String>> = HashMap::new();
    let mut repetitions: HashMap<String, (String, u64)> = HashMap::new();
    let mut repeated_inputs: HashMap<(String, String), Vec<String>> = HashMap::new();
    for item in &module.items {
        if let Item::TypeDef(td) = item {
            // A parameterized typedef's fields only mean something per
            // instantiation (its component spellings mention the type
            // parameters); the field table gets the instantiated copies,
            // never the schema.
            if !td.generic_params.is_empty() {
                continue;
            }
            match &td.body {
                TypeExpr::Product { fields, .. } => {
                    let names: Vec<String> = fields
                        .iter()
                        .filter_map(|f| {
                            if let TypeExpr::Named { name, .. } = f {
                                Some(name.clone())
                            } else {
                                None
                            }
                        })
                        .collect();
                    if !names.is_empty() {
                        product_fields.insert(td.name.name.clone(), names);
                    }
                }
                TypeExpr::Named { name, .. } => {
                    // Newtype `T = U` (or `T = U<…>`): one component named
                    // after the underlying type. The generic args don't
                    // affect the field's name — `MessageContent = Option<Content>`
                    // still has a single field named `Option`. See the language spec
                    // § "Newtypes Are 1-Component Products".
                    product_fields.insert(td.name.name.clone(), vec![name.clone()]);
                }
                TypeExpr::Repeat { ty, count, .. } => {
                    // `T^N` is the N-fold product: N components of one
                    // type, positional by definition.
                    if let Some(elem) = ty.simple_name() {
                        product_fields.insert(
                            td.name.name.clone(),
                            vec![elem.to_string(); *count as usize],
                        );
                        repetitions.insert(td.name.name.clone(), (elem.to_string(), *count));
                    }
                }
                _ => {}
            }
        }
    }

    // Constructors whose input binds by type, keyed by the type they
    // construct. A second qualifying constructor for the same type
    // disqualifies the name: the call site alone doesn't say which
    // family member it selects, so neither component list can be
    // checked against it.
    let mut ctor_components: HashMap<String, Vec<String>> = HashMap::new();
    let mut ctor_ambiguous: HashSet<String> = HashSet::new();
    for item in &module.items {
        if let Item::Function(func) = item {
            let Some(recv) = &func.receiver else { continue };
            // A module's own arrow to a type another module declares
            // (`Saved * Msg => Load` beside ui's `Endpoint * Msg =>
            // Load`) lands as a member on its first input, named after
            // the type: it makes the family a choice too.
            if func.name.name != "Self"
                && !func.params.is_empty()
                && constructed_type_expr(&func.return_ty)
                    .and_then(TypeExpr::simple_name)
                    .is_some_and(|t| t == func.name.name)
            {
                ctor_ambiguous.insert(func.name.name.clone());
            }
            if func.name.name != "Self" || crate::ast::message_shape(func).is_some() {
                continue;
            }
            // `T^N` binds positionally — never by type — but still
            // makes the family a choice (`String^2 => StartsWith` beside
            // `Prefixes * String => StartsWith`).
            if func
                .params
                .iter()
                .any(|p| matches!(&p.ty, TypeExpr::Repeat { .. }))
            {
                ctor_ambiguous.insert(recv.name.clone());
                continue;
            }
            let mut components: Vec<String> = Vec::new();
            for param in &func.params {
                push_component_names(&param.ty, &mut components);
            }
            if components.len() < 2 {
                continue;
            }
            if ctor_components
                .insert(recv.name.clone(), components)
                .is_some()
            {
                ctor_ambiguous.insert(recv.name.clone());
            }
        }
    }
    for name in &ctor_ambiguous {
        ctor_components.remove(name);
    }

    let mut methods: HashMap<(String, String), MethodSig> = HashMap::new();
    let mut member_arities: HashMap<(String, String), HashSet<usize>> = HashMap::new();
    let mut messages: HashMap<(String, String), MethodSig> = HashMap::new();
    for item in &module.items {
        if let Item::Function(func) = item {
            // A command is reached only through its message, so it is
            // registered there and nowhere a constructor family is read.
            if let Some((receiver, message)) = crate::ast::message_shape(func)
                .filter(|(_, message)| !is_primitive_type_name(message))
            {
                let (return_ty, result_ok_ty) = method_return_summary(&func.return_ty);
                messages.insert(
                    (receiver, message),
                    MethodSig {
                        arity: 1,
                        return_ty,
                        returns: peel_future(&func.return_ty),
                        result_ok_ty,
                    },
                );
                continue;
            }
            if let Some(recv) = &func.receiver {
                let (return_ty, result_ok_ty) = method_return_summary(&func.return_ty);
                let primary_key = (recv.name.clone(), func.name.name.clone());
                let arity = params_arity(&func.params);
                let primary_sig = MethodSig {
                    arity,
                    return_ty: return_ty.clone(),
                    returns: peel_future(&func.return_ty),
                    result_ok_ty: result_ok_ty.clone(),
                };
                // Constructor families: several `Self` members share the
                // `(Type, "Self")` key. The zero-arg member owns it — the
                // `T()` legality check reads this slot's arity — while
                // parameterized members are typed through the per-param
                // commutative entries below. Mirrors codegen's
                // `assign_func_indices` keying.
                member_arities
                    .entry(primary_key.clone())
                    .or_default()
                    .insert(arity);
                if func.name.name == "Self" && !func.params.is_empty() {
                    methods.entry(primary_key).or_insert(primary_sig);
                } else {
                    methods.insert(primary_key, primary_sig);
                }
                // Register under each param type for commutative calling.
                // For constructors (name == "Self"), also register the TYPE NAME as the method
                // so that `param_val.TypeName()` (commutative constructor call) is recognized.
                // For product-type params (A * B), register each component separately.
                // `ctor_arity` is the number of remaining args when that component is the receiver.
                let mut components: Vec<String> = Vec::new();
                for param in &func.params {
                    push_component_names(&param.ty, &mut components);
                }
                // When one component is the receiver, the caller passes
                // the rest as arguments — the same count regardless of
                // whether the components were declared as one product
                // param or (post-flatten, for constructors) as N params.
                let ctor_arity = components.len().saturating_sub(1);
                if func
                    .params
                    .iter()
                    .any(|p| matches!(p.ty, TypeExpr::Repeat { .. }))
                {
                    let name = if func.name.name == "Self" {
                        &recv.name
                    } else {
                        &func.name.name
                    };
                    let mut slots: Vec<String> = Vec::new();
                    for param in &func.params {
                        match &param.ty {
                            TypeExpr::Repeat { ty, count, .. } => {
                                if let TypeExpr::Named { name, .. } = ty.as_ref() {
                                    slots.extend((0..*count).map(|_| name.clone()));
                                }
                            }
                            TypeExpr::Named { name, .. } => slots.push(name.clone()),
                            _ => {}
                        }
                    }
                    let mut firsts: Vec<&String> = slots.iter().collect();
                    firsts.dedup();
                    for first in firsts {
                        repeated_inputs
                            .entry((first.clone(), name.clone()))
                            .or_insert_with(|| slots.clone());
                    }
                }
                for param_name in &components {
                    member_arities
                        .entry((param_name.clone(), func.name.name.clone()))
                        .or_default()
                        .insert(arity);
                    if func.name.name == "Self" {
                        member_arities
                            .entry((param_name.clone(), recv.name.clone()))
                            .or_default()
                            .insert(ctor_arity);
                    }
                    methods
                        .entry((param_name.clone(), func.name.name.clone()))
                        .or_insert(MethodSig {
                            arity,
                            return_ty: return_ty.clone(),
                            returns: peel_future(&func.return_ty),
                            result_ok_ty: result_ok_ty.clone(),
                        });
                    if func.name.name == "Self" {
                        // e.g. "str".JsonValue() (arity 0) or Port(...).HttpServer(state) (arity 1)
                        methods
                            .entry((param_name.clone(), recv.name.clone()))
                            .or_insert(MethodSig {
                                arity: ctor_arity,
                                return_ty: return_ty.clone(),
                                returns: peel_future(&func.return_ty),
                                result_ok_ty: result_ok_ty.clone(),
                            });
                    }
                }
            }
        }
    }

    // Duplicate-definition guard. Two function bodies that collide on
    // (receiver, name, first-input-component) would land on the same
    // dispatch slot in codegen — historically that surfaced as an
    // internal invalid-wasm error ("inconsistent lengths") when a user
    // name collided with a transitively-loaded stdlib declaration. It
    // is a checked error now. Constructor *families* are the legal form
    // this key deliberately carves out: same type, several `Self`
    // members, each with a distinct first input component (selection is
    // by argument type, so colliding first components would make the
    // call site ambiguous).
    let mut seen_defs = HashSet::new();
    for item in &module.items {
        if let Item::Function(func) = item {
            if (func.name.name == "main" || func.sides().is_some()) && func.receiver.is_none() {
                continue;
            }
            // A command is selected by its message, whichever side of
            // the receiver the alphabet puts it: `Map * Insert => Map`
            // and `Map * Remove => Map` are two members, not a collision.
            // A generic member over containers is told apart by all its
            // inputs: expansion gives each instance a type of its own.
            let over_containers = !func.generic_params.is_empty()
                && func.params.iter().any(|p| {
                    let ty = match &p.ty {
                        TypeExpr::Repeat { ty, .. } => ty,
                        ty => ty,
                    };
                    let fields: Vec<&TypeExpr> = match ty {
                        TypeExpr::Product { fields, .. } => fields.iter().collect(),
                        ty => vec![ty],
                    };
                    fields.iter().any(|f| {
                        matches!(f, TypeExpr::Named { name, generics, .. }
                            if !generics.is_empty()
                                && matches!(name.as_str(), "Future" | "List" | "Option" | "Result" | "Stream"))
                    })
                });
            let first_component = match crate::ast::message_shape(func) {
                Some((_, message)) => Some(message),
                None if over_containers => Some(
                    func.params
                        .iter()
                        .map(|p| crate::ast::type_expr_canonical(&p.ty))
                        .collect::<Vec<_>>()
                        .join(" * "),
                ),
                // An applied input is its whole application: members over
                // `Compared<Option<T>>` and `Compared<Result<T, E>>` take
                // different values.
                None => func.params.first().and_then(|p| match &p.ty {
                    named @ TypeExpr::Named { .. } => Some(crate::ast::type_expr_canonical(named)),
                    TypeExpr::Product { fields, .. } => fields
                        .first()
                        .and_then(|f| f.simple_name().map(|s| s.to_string())),
                    TypeExpr::Repeat { ty, .. } => Some(crate::ast::type_expr_canonical(ty)),
                    _ => None,
                }),
            };
            let key = (
                func.receiver.as_ref().map(|r| r.name.clone()),
                func.name.name.clone(),
                first_component,
            );
            // A command over `List<Int>` and one over `List<String>`.
            let over = crate::ast::message_shape(func)
                .map(|_| crate::ast::type_expr_canonical(&func.return_ty));
            if !seen_defs.insert((key.clone(), over)) {
                let (recv, fname, comp) = key;
                let message = if fname == "Self" {
                    let ty = recv.unwrap_or_default();
                    match comp {
                        Some(c) => format!(
                            "duplicate constructor: `{}` already has a constructor whose first input is `{}`",
                            ty, c
                        ),
                        None => format!(
                            "duplicate constructor: `{}` already has a zero-argument constructor",
                            ty
                        ),
                    }
                } else {
                    match recv {
                        Some(r) => format!("duplicate function `{}` on `{}`", fname, r),
                        None => format!("duplicate function `{}`", fname),
                    }
                };
                errors.push(CanonError::CheckError {
                    message,
                    span: func.name.span,
                });
            }
        }
    }

    let mut standalone_types: HashSet<String> = HashSet::new();
    for item in &module.items {
        if let Item::TypeDef(td) = item {
            standalone_types.insert(td.name.name.clone());
        }
    }
    let capabilities = capabilities(&module.items);

    // Type aliases: `A = B` or `A = B<...>` where the right-hand side is a
    // single named type. The checker uses these to resolve method lookups
    // and dispatch-arm pattern matches through alias chains, so methods
    // and variants declared on the base type apply to the alias too.
    //
    // Generic arguments on the right-hand side are stripped at the alias
    // level — `MessageContent = Option<Content>` is recorded as
    // `MessageContent -> Option`. This makes a dispatch on a
    // `MessageContent` value match patterns like `None` / `Some<Content>`
    // (which live under `variant_of["None"] == "Option"`) by walking
    // through the alias.
    let mut aliases: HashMap<String, String> = HashMap::new();
    let mut elem_of: HashMap<String, String> = HashMap::new();
    let mut payload_of: HashMap<String, String> = HashMap::new();
    let mut type_parts: HashMap<String, Vec<String>> = HashMap::new();
    let mut functions: HashMap<String, MethodSig> = HashMap::new();
    let mut function_inputs: HashMap<String, Vec<String>> = HashMap::new();
    for item in &module.items {
        if let Item::TypeDef(td) = item {
            // A function type aliases its canonical spelling, which is
            // also a lambda's type: a lambda fills a function-typed slot
            // as any value fills a slot of its newtype.
            if let TypeExpr::Function {
                params, return_ty, ..
            } = &td.body
            {
                aliases.insert(td.name.name.clone(), type_expr_canonical(&td.body));
                function_inputs.insert(
                    td.name.name.clone(),
                    params.iter().map(type_expr_canonical).collect(),
                );
                let (ret, result_ok_ty) = method_return_summary(return_ty);
                functions.insert(
                    td.name.name.clone(),
                    MethodSig {
                        arity: params.len(),
                        return_ty: ret,
                        returns: peel_future(return_ty),
                        result_ok_ty,
                    },
                );
            }
            let mut parts: HashSet<String> = HashSet::new();
            collect_type_names(&td.body, &mut parts);
            type_parts.insert(td.name.name.clone(), parts.into_iter().collect());
            if let TypeExpr::Named { name, generics, .. } = &td.body {
                aliases.insert(td.name.name.clone(), name.clone());
                if name == "List" || name == "Stream" {
                    if let [TypeExpr::Named { name: elem, .. }] = generics.as_slice() {
                        elem_of.insert(td.name.name.clone(), elem.clone());
                    }
                }
                if matches!(name.as_str(), "Option" | "Result") {
                    if let Some(TypeExpr::Named { name: payload, .. }) = generics.first() {
                        payload_of.insert(td.name.name.clone(), payload.clone());
                    }
                }
            }
        }
    }

    // JSON prelude: a JSON literal types as `Json` even when the module
    // never mentions `canon/Json` (the loader auto-injects the stdlib
    // module only when interpolation / the `Json` validator / `Encoded` is
    // actually used — a fully static literal is a plain constant). For the
    // static case the checker still needs `Json` to be a known type whose
    // alias chain reaches `String`, so `{"k":"v"}.print()` and a `-> Json`
    // annotation work import-free. A user- or stdlib-defined `Json` wins.
    if !types.contains("Json") && !generic_types.contains_key("Json") {
        types.insert("Json".to_string());
        aliases.insert("Json".to_string(), "String".to_string());
    }

    // Same for `Html`: a fully static HTML literal (`<div>hi</div>` —
    // a compile-time constant) is typed `Html` without the stdlib's
    // `web/html.can` in scope, so the checker needs the alias chain to
    // reach `String` intrinsically. A user- or stdlib-defined `Html`
    // wins (the stdlib's is the same `Html = String`).
    if !types.contains("Html") && !generic_types.contains_key("Html") {
        types.insert("Html".to_string());
        aliases.insert("Html".to_string(), "String".to_string());
    }

    // Free functions: every `FunctionDef` with no receiver and a name
    // distinct from `main` and `Self`. These can be invoked with constructor
    // syntax (`Foo()`, `bar(x)`); the checker accepts them in that role and
    // the codegen routes the call through `func_table` lookups.
    let mut free_funcs: HashMap<String, MethodSig> = HashMap::new();
    let mut futures: HashMap<String, usize> = HashMap::new();
    for item in &module.items {
        if let Item::Function(func) = item {
            if func.extern_wasm.as_ref().is_some_and(|e| e.is_async) {
                match &func.receiver {
                    Some(made) if func.name.name == "Self" => {
                        futures.insert(made.name.clone(), func.params.len())
                    }
                    receiver => futures.insert(
                        func.name.name.clone(),
                        func.params.len() + usize::from(receiver.is_some()),
                    ),
                };
            }
            if func.receiver.is_some() {
                continue;
            }
            if func.name.name == "main" || func.name.name == "Self" {
                continue;
            }
            let (return_ty, result_ok_ty) = method_return_summary(&func.return_ty);
            free_funcs.insert(
                func.name.name.clone(),
                MethodSig {
                    arity: func.params.len(),
                    return_ty,
                    returns: peel_future(&func.return_ty),
                    result_ok_ty,
                },
            );
        }
    }

    SymbolTable {
        types,
        generic_types,
        variant_of,
        union_members,
        methods,
        member_arities,
        product_fields,
        ctor_components,
        standalone_types,
        capabilities,
        free_funcs,
        futures,
        aliases,
        given: module
            .items
            .iter()
            .filter_map(|item| match item {
                Item::TypeDef(td) if td.function => Some(td.name.name.clone()),
                _ => None,
            })
            .collect(),
        elem_of,
        payload_of,
        repetitions,
        repeated_inputs,
        messages,
        type_parts,
        functions,
        function_inputs,
    }
}

fn check_self_constructor_signature(
    func: &FunctionDef,
    receiver_name: &str,
    symbols: &SymbolTable,
    errors: &mut Vec<CanonError>,
) {
    // Collect this constructor's generic param names so we can accept
    // return types like `HttpServer<S>` when S is a declared generic.
    let generic_names: std::collections::HashSet<&str> = func
        .generic_params
        .iter()
        .map(|g| g.name.name.as_str())
        .collect();

    let is_self_ty = |name: &str, generics: &[TypeExpr]| {
        name == receiver_name
            && (generics.is_empty()
                || name == "List"
                || generics.iter().all(|g| {
                    matches!(g, TypeExpr::Named { name, generics: inner, .. }
                        if generic_names.contains(name.as_str()) && inner.is_empty())
                }))
    };

    let valid = match &func.return_ty {
        TypeExpr::Named { name, generics, .. } => {
            if is_self_ty(name, generics) {
                true
            } else if (name == "Result" || name == "Option") && !generics.is_empty() {
                matches!(
                    &generics[0],
                    TypeExpr::Named { name, generics, .. } if is_self_ty(name, generics)
                )
            } else {
                false
            }
        }
        _ => false,
    };
    if !valid {
        errors.push(CanonError::CheckError {
            message: format!(
                "constructor `{}` must return `{}`, `Result<{}, E>`, or `Option<{}>`",
                receiver_name, receiver_name, receiver_name, receiver_name
            ),
            span: func.return_ty.span(),
        });
    }

    check_endomorphism_input(func, receiver_name, symbols, errors);
}

/// An arrow that returns one of its own input types is a **command**, and
/// the types of a command cannot identify it — insert, remove, and update
/// all share `Map * String => Map` — so a command takes exactly one other
/// input, its **message**: a type declared for the operation
/// (`Insert = Key * Value`, `Map * Insert => Map`), applied by piping the
/// value into it (`map -> Insert(…)`). A message is not a part of the
/// value it applies to (`Key` is a part of `Map`, so it names nothing) and
/// not a primitive (`String` names nothing either); a message with no
/// payload is a `Unit` newtype. Exact-name comparison throughout: an
/// input that is a *newtype* of the constructed type (`Rest = Map`
/// flowing into a `Map` constructor) is a different type and carries its
/// own information. Binding files are exempt — WIT shapes its signatures.
fn check_endomorphism_input(
    func: &FunctionDef,
    constructed: &str,
    symbols: &SymbolTable,
    errors: &mut Vec<CanonError>,
) {
    if func.extern_wasm.is_some() {
        return;
    }
    let names_constructed = |ty: &TypeExpr| match ty {
        TypeExpr::Named { name, generics, .. } if generics.is_empty() => name == constructed,
        TypeExpr::Repeat { ty, .. } => matches!(ty.as_ref(),
            TypeExpr::Named { name, generics, .. } if generics.is_empty() && name == constructed),
        _ => false,
    };
    let Some(own_input) = func.params.iter().find(|p| names_constructed(&p.ty)) else {
        return;
    };
    let Some((_, message)) = crate::ast::message_shape(func) else {
        errors.push(CanonError::CheckError {
            message: format!(
                "an arrow that returns its own input type is a command, and a command takes \
                 exactly one other input, its message: declare a type for the operation \
                 (`Insert = Key * Value`) and write `{constructed} * Insert => {constructed}`",
            ),
            span: own_input.span,
        });
        return;
    };
    let message_span = func
        .params
        .iter()
        .find(|p| p.ty.simple_name() == Some(message.as_str()))
        .map_or(own_input.span, |p| p.span);
    if !symbols.standalone_types.contains(&message) || is_primitive_type_name(&message) {
        errors.push(CanonError::CheckError {
            message: format!(
                "`{message}` cannot be a message: declare a type for the operation \
                 (`Msg = {message}`) — a command is applied by piping the value into its \
                 message, so the message names what the command does",
            ),
            span: message_span,
        });
    } else if symbols.parts_of(constructed).contains(&message) {
        errors.push(CanonError::CheckError {
            message: format!(
                "`{message}` is a part of `{constructed}`, so it cannot be its message: a \
                 message is a type of its own, named for the operation (`Insert = Key * Value`)",
            ),
            span: message_span,
        });
    }
}

pub(crate) fn is_primitive_type_name(name: &str) -> bool {
    matches!(
        name,
        "Bool" | "Float" | "Int" | "String" | "Unit" | "Never" | "List" | "Option" | "Result"
    )
}

/// Explicit call-site type arguments on a user generic are consumed by
/// the expansion pass before checking, so any that survive to here sit
/// on a name that takes none — reject them so an annotation is never
/// silently inert.
fn check_expr_type_args(name: &str, type_args: &[TypeExpr], errors: &mut Vec<CanonError>) {
    if type_args.is_empty() {
        return;
    }
    errors.push(CanonError::CheckError {
        message: format!("`{}` does not take type arguments", name),
        span: type_args[0].span(),
    });
}

/// `Json("…")` / `Html("…")` fed a **static string literal** that the
/// corresponding literal form can already express is ceremony around a
/// literal — the parse can never fail, so the validating-constructor
/// spelling is a second way of writing the literal, and the language
/// keeps one. The check fires only when the string's content, pasted
/// into source, parses as a single all-static JSON/HTML literal;
/// runtime strings (the actual parsing use case), scalar documents
/// (`Json("\"text\"")` — no literal form), and malformed input all pass
/// through untouched.
fn check_literal_form_ceremony(name: &str, args: &[Expr], errors: &mut Vec<CanonError>) {
    if name != "Json" && name != "Html" {
        return;
    }
    let [Expr::StringLit { value, span }] = args else {
        return;
    };
    let probe = format!("Unit => Probe {{\n    {}\n}}\n", value);
    let Ok(tokens) = crate::lexer::Scanner::new(&probe).scan_tokens() else {
        return;
    };
    let Ok(module) = crate::parser::Parser::new(tokens).parse() else {
        return;
    };
    let [Item::Function(f)] = &module.items[..] else {
        return;
    };
    let [expr] = &f.body.exprs[..] else {
        return;
    };
    let expressible = match (name, expr) {
        ("Json", Expr::JsonLit { parts, .. }) => {
            parts.iter().all(|p| matches!(p, JsonLitPart::Static(_)))
        }
        ("Html", Expr::HtmlLit { parts, .. }) => {
            parts.iter().all(|p| matches!(p, HtmlLitPart::Static(_)))
        }
        _ => false,
    };
    if expressible {
        errors.push(CanonError::CheckError {
            message: format!(
                "`{name}(\"…\")` wraps a document the {name} literal already expresses: \
                 write the literal directly ({example}) — the validating constructor is \
                 for strings built at runtime",
                name = name,
                example = if name == "Json" {
                    "`{\"k\":v}` / `[v]`"
                } else {
                    "`<tag>…</tag>`"
                },
            ),
            span: *span,
        });
    }
}

/// A function type named anywhere inside `ty`: its values are lambdas,
/// handed to an input of that type and never stored, returned or
/// wrapped.
fn function_type_inside(ty: &TypeExpr, symbols: &SymbolTable) -> Option<(String, Span)> {
    match ty {
        TypeExpr::Named {
            name,
            generics,
            span,
        } => {
            if symbols.functions.contains_key(name) {
                return Some((name.clone(), *span));
            }
            generics
                .iter()
                .find_map(|g| function_type_inside(g, symbols))
        }
        TypeExpr::Union { variants: tys, .. } | TypeExpr::Product { fields: tys, .. } => {
            tys.iter().find_map(|t| function_type_inside(t, symbols))
        }
        TypeExpr::Repeat { ty, .. } => function_type_inside(ty, symbols),
        TypeExpr::Function {
            params, return_ty, ..
        } => params
            .iter()
            .chain(std::iter::once(return_ty.as_ref()))
            .find_map(|t| function_type_inside(t, symbols)),
    }
}

fn function_type_misplaced(name: &str, span: Span) -> CanonError {
    CanonError::CheckError {
        message: format!(
            "`{name}` is a function type: its values are lambdas, handed to an input of that \
             type — never stored, returned or wrapped"
        ),
        span,
    }
}

/// `unseen`: for imported code, the program's own types, which it can't
/// name and so can't shadow.
fn check_type_def(
    td: &TypeDef,
    symbols: &SymbolTable,
    unseen: Option<&HashSet<String>>,
    errors: &mut Vec<CanonError>,
) {
    if !matches!(td.body, TypeExpr::Function { .. }) {
        if let Some((name, span)) = function_type_inside(&td.body, symbols) {
            errors.push(function_type_misplaced(&name, span));
        }
    }
    // `T^N` is a type of its own only at the top of a definition
    // (`Rgb = Channel^3`); nested inside a product or a union it has no
    // name to construct or read through.
    match &td.body {
        TypeExpr::Repeat { .. } => check_repetition_shape(&td.body, errors),
        body => {
            if let Some(span) = repetition_in(body) {
                errors.push(CanonError::CheckError {
                    message: format!(
                        "`{}` nests a repetition: give it its own name (`Rgb = Channel^3`) \
                         and use that",
                        td.name.name
                    ),
                    span,
                });
            }
        }
    }
    // A parenthesised alias in lowercase only means something in a
    // binding file, where `apply_bindings` has already rewritten it
    // into an extern function before the checker runs.
    if starts_lowercase(&td.name.name) {
        errors.push(CanonError::CheckError {
            message: format!(
                "`{0} = (…) => …` binds a host function: write the input of a \
                 function without parentheses (`{0} = Input => Output`)",
                td.name.name
            ),
            span: td.name.span,
        });
    }
    let mut generic_scope: HashSet<String> = HashSet::new();
    for param in &td.generic_params {
        if !generic_scope.insert(param.name.name.clone()) {
            errors.push(CanonError::CheckError {
                message: format!("duplicate type parameter `{}`", param.name.name),
                span: param.span,
            });
        }
        if symbols.knows_type(&param.name.name)
            && !unseen.is_some_and(|u| u.contains(&param.name.name))
        {
            errors.push(CanonError::CheckError {
                message: format!(
                    "type parameter `{}` shadows a declared type",
                    param.name.name
                ),
                span: param.span,
            });
        }
    }
    for param in &td.generic_params {
        if let Some(bound) = &param.bound {
            check_type_expr(bound, symbols, &generic_scope, errors);
        }
    }
    check_type_expr(&td.body, symbols, &generic_scope, errors);
}

// A law speaks of one variant by its name: `Bulk -> Acknowledged = …` is
// said of `Bulk -> Reply`, the union that `Acknowledged` is given.
fn of_the_union(func: &FunctionDef, symbols: &SymbolTable) -> Option<FunctionDef> {
    func.sides()?;
    let mut func = func.clone();
    let [Expr::MethodCall {
        receiver, method, ..
    }, _] = &mut func.body.exprs[..]
    else {
        return None;
    };
    let tag = match &**receiver {
        Expr::Ident(id) => id,
        Expr::Constructor { name, args, .. } if args.is_empty() => name,
        _ => return None,
    };
    let union = symbols.variant_of.get(&tag.name)?;
    let given = |of: &String| (of.clone(), method.name.clone());
    if symbols.methods.contains_key(&given(&tag.name))
        || !symbols.methods.contains_key(&given(union))
    {
        return None;
    }
    let span = tag.span;
    **receiver = Expr::MethodCall {
        receiver: receiver.clone(),
        method: Ident {
            name: union.clone(),
            span,
        },
        type_args: vec![],
        args: vec![],
        piped: true,
        span,
    };
    Some(func)
}

fn check_function(
    func: &FunctionDef,
    symbols: &SymbolTable,
    errors: &mut Vec<CanonError>,
    main_found: &mut bool,
) {
    let widened = of_the_union(func, symbols);
    let func = widened.as_ref().unwrap_or(func);
    let whole_input = |ty: &TypeExpr| matches!(ty, TypeExpr::Named { name, .. } if symbols.functions.contains_key(name));
    let misplaced = func
        .params
        .iter()
        .filter(|p| !whole_input(&p.ty))
        .map(|p| &p.ty)
        .chain(std::iter::once(&func.return_ty))
        .find_map(|t| function_type_inside(t, symbols))
        .or_else(|| {
            func.receiver
                .as_ref()
                .filter(|r| func.name.name == "Self" && symbols.functions.contains_key(&r.name))
                .map(|r| (r.name.clone(), r.span))
        });
    if let Some((name, span)) = misplaced {
        errors.push(function_type_misplaced(&name, span));
    }
    if let Some((left, right)) = func.sides() {
        let [l, r] = [left, right].map(|side| expr_type_name_in_scope(side, symbols));
        if l != "<unknown>"
            && r != "<unknown>"
            && symbols.resolve_alias(&l) != symbols.resolve_alias(&r)
        {
            errors.push(CanonError::CheckError {
                message: format!(
                    "both sides of an equation are the same type: the left is `{l}`, the right `{r}`"
                ),
                span: func.span,
            });
        }
    }
    if func.receiver.is_none() && entry_world_of(&func.return_ty) == Some(EntryWorld::Http) {
        entry_inputs_are_capabilities(func, "Request", symbols, errors);
    }
    if func.name.name == "main" {
        if *main_found {
            errors.push(CanonError::CheckError {
                message: "duplicate entry point: only one CLI entry (`Stdout => Run { … }`) \
                          may be defined"
                    .to_string(),
                span: func.span,
            });
        }
        *main_found = true;

        if func.receiver.is_some() {
            errors.push(CanonError::CheckError {
                message: "the entry point must not have a receiver".to_string(),
                span: func.span,
            });
        }
        // The entry receives what the program may reach on the host, and
        // nothing else: each input is a capability (`Stdout * SystemClock
        // => Run`), and the world imports exactly those.
        entry_inputs_are_capabilities(func, "", symbols, errors);

        // Entries are anonymous, selected by their world-shaped return
        // (`Unit => Run`). A literal `main` name is a leftover of
        // the camelCase surface. Anonymous entries reach here
        // already renamed to the internal `main` by
        // `resolve_new_syntax`, distinguished by the `anonymous` flag.
        if !func.anonymous {
            errors.push(CanonError::CheckError {
                message: "`main` is not a name: entries are anonymous and selected by their \
                          world-shaped return — write `Stdout => Run { … }`"
                    .to_string(),
                span: func.name.span,
            });
        }
    } else if func.extern_wasm.is_none()
        && func.sides().is_none()
        && starts_lowercase(&func.name.name)
    {
        // Binding files (the FFI boundary, `extern_wasm` above) are the
        // one place for this form.
        errors.push(CanonError::CheckError {
            message: format!(
                "`{0} = (…) => …` binds a host function: write the input of a \
                 function without parentheses (`{0} = Input => Output`)",
                func.name.name
            ),
            span: func.name.span,
        });
    } else if func.extern_wasm.is_none()
        && func.receiver.is_none()
        && !func.anonymous
        && func.sides().is_none()
    {
        // The unified declaration rule (the language spec, § Types and
        // Functions): a bodied declaration is named after the type it
        // constructs — the name is checkable from the signature alone.
        // Constructors normalised to `Self` and anonymous arrows satisfy
        // it by construction; what reaches here is a free named function,
        // where the rule bites: the name must be the constructed return
        // type (modulo `Result`/`Option`/`Future` peeling and newtype
        // chains).
        if let Some(constructed) = constructed_type_name(&func.return_ty) {
            let is_generic_param = func
                .generic_params
                .iter()
                .any(|g| g.name.name == constructed);
            if !is_generic_param
                && func.name.name != constructed
                && symbols.resolve_alias(&func.name.name) != symbols.resolve_alias(&constructed)
            {
                errors.push(CanonError::CheckError {
                    message: format!(
                        "a bodied declaration is named after the type it constructs: \
                         `{}` returns `{}`",
                        func.name.name, constructed
                    ),
                    span: func.name.span,
                });
            }
        }
    } else if func.extern_wasm.is_none()
        && func.name.name != "Self"
        && !func.anonymous
        && func.receiver.is_some()
    {
        // The same rule, receiver-carrying half. `resolve_new_syntax`
        // turns any named bodied declaration whose name is not a type in
        // its file into a method on its first component — which would
        // otherwise let an arbitrary verb wear PascalCase (`Frobnicated =
        // (Int) => Int` is not a Frobnicated constructor; the name lies).
        // The name must construct the type it names (modulo
        // `Result`/`Option`/`Future` peeling and newtype chains) — the
        // cross-file result-newtype case, where the newtype's TypeDef
        // lives in another loaded file.
        let constructs_name = constructed_type_name(&func.return_ty)
            .map(|constructed| {
                func.name.name == constructed
                    || symbols.resolve_alias(&func.name.name) == symbols.resolve_alias(&constructed)
            })
            .unwrap_or(false);
        if !constructs_name {
            let constructed =
                constructed_type_name(&func.return_ty).unwrap_or_else(|| "…".to_string());
            errors.push(CanonError::CheckError {
                message: format!(
                    "`{name}` is not the type this declaration constructs: mint a result \
                     newtype (`{name} = {constructed}`) and construct it with an anonymous \
                     arrow — a name carries no information the types don't",
                    name = func.name.name,
                    constructed = constructed,
                ),
                span: func.name.span,
            });
        }
    }

    let generic_scope: HashSet<String> = func
        .generic_params
        .iter()
        .map(|g| g.name.name.clone())
        .collect();

    for param in &func.generic_params {
        if let Some(bound) = &param.bound {
            check_type_expr(bound, symbols, &generic_scope, errors);
        }
    }
    check_type_expr(&func.return_ty, symbols, &generic_scope, errors);
    for param in &func.params {
        check_type_expr(&param.ty, symbols, &generic_scope, errors);
        check_repetition_shape(&param.ty, errors);
    }

    if let Some(recv) = &func.receiver {
        if !symbols.knows_type(&recv.name) && !generic_scope.contains(&recv.name) {
            errors.push(CanonError::CheckError {
                message: format!("unknown receiver type `{}`", recv.name),
                span: recv.span,
            });
        }
        if func.name.name == "Self" {
            check_self_constructor_signature(func, &recv.name, symbols, errors);
        }
    } else if func.name.name != "main" {
        // A receiver-less constructor (the constructed type's TypeDef
        // lives in another loaded file, so `resolve_new_syntax` left it
        // free) gets the same endomorphism check as a `Self` constructor:
        // the constructed identity is the function's own name.
        check_endomorphism_input(func, &func.name.name, symbols, errors);
    }

    if func.extern_wasm.is_some() {
        return;
    }

    // A generic schema's body is checked through its instantiations —
    // the expansion pass mints a concrete copy per use and each copy
    // runs the full body check below. The flat name-typed model here
    // has nothing sound to say about a body whose value types are
    // parameters.
    if !func.generic_params.is_empty() {
        return;
    }

    let scope = ExprScope::from_function(func, symbols);
    if func.is_law() {
        for side in &func.body.exprs {
            check_expr(side, &scope, symbols, errors);
        }
        return;
    }
    check_unconditional_self_call(func, symbols, errors);
    check_self_call_on_own_input(func, symbols, errors);
    check_block(&func.body, &func.return_ty, &scope, symbols, errors);
    check_contextual_arm_annotations(&func.body, Some(&func.return_ty), symbols, errors);
    for e in &func.body.exprs {
        check_lambda_position(e, false, errors);
    }
}

/// A one-input constructor that calls itself on every path never
/// returns: `String => Escaped { … -> Glued -> Escaped }`, with `Glued =
/// String`, reads as a relabel but selects the same member again. The
/// call is unconditional when it sits outside every dispatch arm and
/// lambda of a body with no `?` (which could leave first).
fn check_unconditional_self_call(
    func: &FunctionDef,
    symbols: &SymbolTable,
    errors: &mut Vec<CanonError>,
) {
    let (Some(constructed), [input]) = (&func.receiver, func.params.as_slice()) else {
        return;
    };
    let Some(input) = input.ty.simple_name() else {
        return;
    };
    if func.name.name != "Self" || func.body.exprs.iter().any(may_leave) {
        return;
    }
    let mut calls = Vec::new();
    for expr in &func.body.exprs {
        unconditional_calls(expr, &constructed.name, &mut calls);
    }
    for (value, span) in calls {
        // The member a pipe selects: the first along the value's alias
        // chain that the family declares.
        let mut current = expr_type_name_in_scope(value, symbols);
        for _ in 0..20 {
            if symbols
                .methods
                .get(&(current.clone(), constructed.name.clone()))
                .is_some_and(|m| m.arity == 0)
            {
                break;
            }
            match symbols.aliases.get(&current) {
                Some(next) => current = next.clone(),
                None => break,
            }
        }
        if current == input {
            errors.push(CanonError::CheckError {
                message: format!(
                    "this `-> {name}` calls the `{input} => {name}` it sits in, on every path, \
                     so it never returns: a pipe into a type is a call whenever a member of its \
                     family takes the value — give the input a type of its own (`Raw => {name}`), \
                     or end the recursion in a dispatch arm",
                    name = constructed.name,
                ),
                span,
            });
        }
    }
}

/// A one-input constructor over plain data is a pure function, so a
/// dispatch arm that hands its own input, unchanged, back to it (`Int =>
/// Floored { … * False { Int -> Floored } }`) never returns once that
/// arm is taken: the call takes the same path again. An arm that binds
/// the input's name (`* Int { … }`) rebinds it, and a lambda has inputs
/// of its own. A capability or resource input is left alone: a loop over
/// one reads a changing world.
fn check_self_call_on_own_input(
    func: &FunctionDef,
    symbols: &SymbolTable,
    errors: &mut Vec<CanonError>,
) {
    let (Some(constructed), [input]) = (&func.receiver, func.params.as_slice()) else {
        return;
    };
    let Some(input) = input.ty.simple_name() else {
        return;
    };
    if func.name.name != "Self" || scalar_primitive_root(symbols, input).is_none() {
        return;
    }
    let mut spans = Vec::new();
    for expr in &func.body.exprs {
        arm_calls_on_input(expr, &constructed.name, input, false, &mut spans);
    }
    for span in spans {
        errors.push(CanonError::CheckError {
            message: format!(
                "this `{input} -> {name}` hands the `{input} => {name}` it sits in its own \
                 input, unchanged, so it never returns once this arm is taken: recurse on a \
                 smaller value, or end the recursion in this arm",
                name = constructed.name,
            ),
            span,
        });
    }
}

/// Every one-value call of `name` inside a dispatch arm of `expr` whose
/// value is the bare `input` parameter.
fn arm_calls_on_input(expr: &Expr, name: &str, input: &str, in_arm: bool, out: &mut Vec<Span>) {
    let is_input = |e: &Expr| matches!(e, Expr::Ident(id) if id.name == input);
    match expr {
        Expr::MethodCall {
            receiver,
            method,
            args,
            span,
            ..
        } => {
            if in_arm && method.name == name && args.is_empty() && is_input(receiver) {
                out.push(*span);
            }
            arm_calls_on_input(receiver, name, input, in_arm, out);
            for a in args {
                arm_calls_on_input(a, name, input, in_arm, out);
            }
        }
        Expr::Constructor {
            name: ctor,
            args,
            span,
            ..
        } => {
            if in_arm && ctor.name == name && args.len() == 1 && is_input(&args[0]) {
                out.push(*span);
            }
            for a in args {
                arm_calls_on_input(a, name, input, in_arm, out);
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            arm_calls_on_input(scrutinee, name, input, in_arm, out);
            for arm in arms {
                if arm.param_ty.simple_name() == Some(input) {
                    continue;
                }
                for e in &arm.body.exprs {
                    arm_calls_on_input(e, name, input, true, out);
                }
            }
        }
        Expr::ProductValue { fields, .. } => {
            for f in fields {
                arm_calls_on_input(f, name, input, in_arm, out);
            }
        }
        Expr::FieldAccess { receiver, .. }
        | Expr::Await {
            inner: receiver, ..
        }
        | Expr::Try {
            inner: receiver, ..
        } => arm_calls_on_input(receiver, name, input, in_arm, out),
        Expr::FormatLit { parts, .. } => {
            for p in parts {
                if let FormatLitPart::Interp(e) = p {
                    arm_calls_on_input(e, name, input, in_arm, out);
                }
            }
        }
        Expr::JsonLit { parts, .. } => {
            for p in parts {
                if let JsonLitPart::Interp(e) = p {
                    arm_calls_on_input(e, name, input, in_arm, out);
                }
            }
        }
        Expr::HtmlLit { parts, .. } => {
            for p in parts {
                if let HtmlLitPart::Interp(e) = p {
                    arm_calls_on_input(e, name, input, in_arm, out);
                }
            }
        }
        _ => {}
    }
}

/// Whether evaluating `expr` can leave the declaration early: a `?`
/// anywhere outside a lambda.
fn may_leave(expr: &Expr) -> bool {
    match expr {
        Expr::Try { .. } => true,
        Expr::Lambda { .. } => false,
        Expr::MethodCall { receiver, args, .. } => {
            may_leave(receiver) || args.iter().any(may_leave)
        }
        Expr::Constructor { args, .. } => args.iter().any(may_leave),
        Expr::Match {
            scrutinee, arms, ..
        } => may_leave(scrutinee) || arms.iter().any(|a| a.body.exprs.iter().any(may_leave)),
        Expr::ProductValue { fields, .. } => fields.iter().any(may_leave),
        Expr::FieldAccess { receiver, .. }
        | Expr::Await {
            inner: receiver, ..
        } => may_leave(receiver),
        Expr::FormatLit { parts, .. } => parts
            .iter()
            .any(|p| matches!(p, FormatLitPart::Interp(e) if may_leave(e))),
        Expr::JsonLit { parts, .. } => parts
            .iter()
            .any(|p| matches!(p, JsonLitPart::Interp(e) if may_leave(e))),
        Expr::HtmlLit { parts, .. } => parts
            .iter()
            .any(|p| matches!(p, HtmlLitPart::Interp(e) if may_leave(e))),
        Expr::Ident(_) | Expr::StringLit { .. } | Expr::IntLit { .. } | Expr::FloatLit { .. } => {
            false
        }
    }
}

/// Every one-value call of `name` that `expr` always evaluates — outside
/// dispatch arms and lambdas — with the value it is handed.
fn unconditional_calls<'e>(expr: &'e Expr, name: &str, out: &mut Vec<(&'e Expr, Span)>) {
    match expr {
        Expr::MethodCall {
            receiver,
            method,
            args,
            span,
            ..
        } => {
            if method.name == name && args.is_empty() {
                out.push((receiver, *span));
            }
            unconditional_calls(receiver, name, out);
            for a in args {
                unconditional_calls(a, name, out);
            }
        }
        Expr::Constructor {
            name: ctor,
            args,
            span,
            ..
        } => {
            if ctor.name == name && args.len() == 1 {
                out.push((&args[0], *span));
            }
            for a in args {
                unconditional_calls(a, name, out);
            }
        }
        Expr::Match { scrutinee, .. } => unconditional_calls(scrutinee, name, out),
        Expr::ProductValue { fields, .. } => {
            for f in fields {
                unconditional_calls(f, name, out);
            }
        }
        Expr::FieldAccess { receiver, .. }
        | Expr::Await {
            inner: receiver, ..
        } => unconditional_calls(receiver, name, out),
        Expr::FormatLit { parts, .. } => {
            for p in parts {
                if let FormatLitPart::Interp(e) = p {
                    unconditional_calls(e, name, out);
                }
            }
        }
        _ => {}
    }
}

/// Whether a value of type `ty` has a `-> String`: a `String` itself, or
/// a member of the `String` family along its alias chain. An unknown
/// type gets the benefit of the doubt.
fn converts_to_string(ty: &str, symbols: &SymbolTable) -> bool {
    ty == "<unknown>"
        || symbols.resolve_alias(ty) == "String"
        || method_known_via_aliases(ty, "String", 0, symbols)
}

fn starts_lowercase(name: &str) -> bool {
    !crate::ast::is_type_name(name)
}

/// Resolves a scrutinee's static type down to the union it dispatches on,
/// walking the alias chain (`MessageContent = Option<Content>` dispatches
/// on `Option`'s variants). `None` when the type never reaches a union —
/// an unknown scrutinee, or one that isn't a union at all. The bound keeps
/// a malformed alias cycle finite.
/// Whether `variant` is one of `union`'s variants.
fn is_member(symbols: &SymbolTable, variant: &str, union: &str) -> bool {
    symbols
        .union_members
        .get(union)
        .is_some_and(|vs| vs.iter().any(|v| v == variant))
}

fn resolve_dispatch_union<'a>(scrutinee_ty: &'a str, symbols: &'a SymbolTable) -> Option<&'a str> {
    let is_union = |name: &str| symbols.union_members.contains_key(name);
    let mut current = scrutinee_ty;
    for _ in 0..20 {
        if is_union(current) {
            return Some(current);
        }
        current = symbols.aliases.get(current)?.as_str();
    }
    None
}

/// Union-dispatch shape rules (the ordering spec, "Dispatch arms follow
/// the union's variant order", and "every variant must be handled;
/// there is no wildcard arm"):
///
///   * arms appear in the union's variant order — alphabetical, since
///     union variants themselves are enforced alphabetical;
///   * no variant appears twice;
///   * every variant of the scrutinee's union is covered.
///
/// Skipped when the scrutinee's union can't be resolved (unknown
/// scrutinee, or an arm already failed membership — those cases produce
/// their own errors) so one mistake doesn't cascade.
fn check_union_dispatch_shape(
    arms: &[MatchArm],
    scrutinee_ty: &str,
    symbols: &SymbolTable,
    errors: &mut Vec<CanonError>,
) {
    if scrutinee_ty.is_empty() || scrutinee_ty == "<unknown>" || arms.is_empty() {
        return;
    }
    let Some(union_name) = resolve_dispatch_union(scrutinee_ty, symbols) else {
        return;
    };

    let arm_names: Vec<(&str, crate::error::Span)> = arms
        .iter()
        .filter_map(|a| match &a.param_ty {
            TypeExpr::Named { name, span, .. } => Some((name.as_str(), *span)),
            _ => None,
        })
        .collect();

    // Every arm must be a variant of this union for the shape rules to
    // apply cleanly — membership failures already errored above.
    if !arm_names
        .iter()
        .all(|(n, _)| is_member(symbols, n, union_name))
    {
        return;
    }

    for pair in arm_names.windows(2) {
        let ((a, _), (b, bspan)) = (pair[0], pair[1]);
        if crate::ast::plain_name(a) > crate::ast::plain_name(b) {
            errors.push(CanonError::CheckError {
                message: format!(
                    "dispatch arms must follow the union's variant order: `{}` before `{}`",
                    b, a
                ),
                span: bspan,
            });
        }
        if a == b {
            errors.push(CanonError::CheckError {
                message: format!("duplicate dispatch arm `{}`", a),
                span: bspan,
            });
        }
    }

    let covered: HashSet<&str> = arm_names.iter().map(|(n, _)| *n).collect();
    let mut missing: Vec<&str> = symbols.union_members[union_name]
        .iter()
        .map(String::as_str)
        .filter(|v| !covered.contains(v))
        .collect();
    missing.sort_unstable();
    if !missing.is_empty() {
        errors.push(CanonError::CheckError {
            message: format!(
                "non-exhaustive dispatch on `{}`: every variant must be handled (there is \
                 no wildcard arm) — missing `{}`",
                union_name,
                missing.join("`, `")
            ),
            span: arm_names.first().map(|(_, s)| *s).unwrap_or_default(),
        });
    }
}

/// The type a declaration constructs: its return type with
/// `Result`/`Option`/`Future` peeled (the language spec, § Anonymous
/// Constructors). `None` when the return isn't a named type (a product,
/// a function type) — the naming rule doesn't apply there.
fn constructed_type_name(ty: &TypeExpr) -> Option<String> {
    match ty {
        TypeExpr::Named { name, generics, .. } => {
            if matches!(name.as_str(), "Result" | "Option" | "Future") && !generics.is_empty() {
                constructed_type_name(&generics[0])
            } else {
                Some(name.clone())
            }
        }
        _ => None,
    }
}

fn check_type_expr(
    ty: &TypeExpr,
    symbols: &SymbolTable,
    generic_scope: &HashSet<String>,
    errors: &mut Vec<CanonError>,
) {
    match ty {
        TypeExpr::Named {
            name,
            generics,
            span,
        } => {
            if name == "Self" {
                // allowed in method bodies / trait declarations; not validated here
            } else if name == crate::ast::ELIDED_RETURN {
                // an elided arm type still awaiting (or denied) context
                // propagation — reported by the dispatch check, not as
                // an unknown type
            } else if name.starts_with("__extern__") {
                // extern type alias body — the Rust path isn't a Canon type
            } else if generic_scope.contains(name) {
                if !generics.is_empty() {
                    errors.push(CanonError::CheckError {
                        message: format!(
                            "type parameter `{}` cannot be applied to type arguments",
                            name
                        ),
                        span: *span,
                    });
                }
            } else if !symbols.knows_type(name) {
                errors.push(CanonError::CheckError {
                    message: format!("unknown type `{}`{}", name, did_you_mean(name, symbols)),
                    span: *span,
                });
            } else if let Some(params) = symbols.generic_types.get(name.as_str()) {
                if !generics.is_empty() && generics.len() != params.len() {
                    errors.push(CanonError::CheckError {
                        message: format!(
                            "wrong number of type arguments for `{}`: expected {}, found {}",
                            name,
                            params.len(),
                            generics.len()
                        ),
                        span: *span,
                    });
                } else if !is_builtin_generic(name)
                    && generics.is_empty()
                    && !params.iter().all(|p| generic_scope.contains(p))
                {
                    // A bare reference to a user generic type is legal
                    // only inside a generic declaration that binds the
                    // referenced declaration's parameters name-for-name
                    // (a family shares its parameter names); anywhere
                    // else the reference needs its arguments. Concrete
                    // applications never reach here — the expansion
                    // pass collapses them into instantiated flat names
                    // before checking.
                    errors.push(CanonError::CheckError {
                        message: format!(
                            "generic type `{}` requires {} type argument(s)",
                            name,
                            params.len()
                        ),
                        span: *span,
                    });
                }
            }
            for g in generics {
                check_type_expr(g, symbols, generic_scope, errors);
            }
        }
        TypeExpr::Union { variants, .. } => {
            let names: Vec<(&str, crate::error::Span)> = variants
                .iter()
                .filter_map(|v| {
                    if let TypeExpr::Named { name, span, .. } = v {
                        Some((name.as_str(), *span))
                    } else {
                        None
                    }
                })
                .collect();
            check_sorted_named("union variant", &names, errors);
            for window in names.windows(2) {
                if window[0].0 == window[1].0 {
                    errors.push(CanonError::CheckError {
                        message: format!("union variant `{}` is listed twice", window[1].0),
                        span: window[1].1,
                    });
                }
            }
            for v in variants {
                check_type_expr(v, symbols, generic_scope, errors);
            }
        }
        TypeExpr::Product { fields, .. } => {
            let names: Vec<(&str, crate::error::Span)> = fields
                .iter()
                .filter_map(|f| {
                    if let TypeExpr::Named { name, span, .. } = f {
                        Some((name.as_str(), *span))
                    } else {
                        None
                    }
                })
                .collect();
            // A substituted type parameter carries no source span: the
            // product is an instantiation's, ordered by its schema.
            if names
                .iter()
                .all(|(_, span)| *span != crate::error::Span::default())
            {
                check_sorted_named("product field", &names, errors);
            }
            for f in fields {
                check_type_expr(f, symbols, generic_scope, errors);
            }
        }
        TypeExpr::Repeat { ty, .. } => {
            check_type_expr(ty, symbols, generic_scope, errors);
        }
        TypeExpr::Function {
            generic_params,
            params,
            return_ty,
            ..
        } => {
            let mut scope = generic_scope.clone();
            for gp in generic_params {
                scope.insert(gp.name.name.clone());
                if let Some(bound) = &gp.bound {
                    check_type_expr(bound, symbols, &scope, errors);
                }
            }
            for p in params {
                check_type_expr(p, symbols, &scope, errors);
            }
            check_type_expr(return_ty, symbols, &scope, errors);
        }
    }
}

struct ExprScope {
    names: Vec<String>,
    /// Repetition parameters in scope: element type name → count.
    /// A `T^N` parameter binds no bare name — its components are
    /// reached positionally (`T.1` … `T.N`), so the bare reference is
    /// an error and positional access is valid only against this map.
    repeated: HashMap<String, u64>,
}

impl ExprScope {
    fn from_function(func: &FunctionDef, symbols: &SymbolTable) -> Self {
        let mut names: Vec<String> = Vec::new();
        let mut repeated: HashMap<String, u64> = HashMap::new();
        for p in &func.params {
            push_param_names(&p.ty, &mut names);
            push_repeated_params(&p.ty, &mut repeated);
        }
        if let Some(recv) = &func.receiver {
            // A constructor's own type names its first input (`Json` for
            // the `String` a `String => Json` takes) only when the two
            // share a representation: in `Age => Wrapped`, `Wrapped`
            // would read an `Int` as a string.
            let aliases_input = func.name.name != "Self"
                || func.params.first().is_some_and(|p| {
                    p.ty.simple_name()
                        .is_some_and(|n| repr_root(n, symbols) == repr_root(&recv.name, symbols))
                });
            if aliases_input {
                names.push(recv.name.clone());
            }
        }
        Self { names, repeated }
    }

    fn contains(&self, name: &str) -> bool {
        self.names.iter().any(|n| n == name)
    }
}

fn push_param_names(ty: &TypeExpr, names: &mut Vec<String>) {
    match ty {
        TypeExpr::Named { name, .. } => names.push(name.clone()),
        TypeExpr::Product { fields, .. } => {
            for f in fields {
                push_param_names(f, names);
            }
        }
        _ => {}
    }
}

/// The canonicity backstop for elided arm types. The formatter strips
/// an arm annotation that *syntactically* restates the context type;
/// it cannot see alias chains, so an annotation that restates the
/// context through an alias (`=> Unit` inside a `Unit => Run`
/// entry, `=> TestResult` inside a test newtype's constructor) would
/// survive as a second spelling of the elided form. The checker owns
/// the alias table, so it closes the leak: such an annotation is an
/// error directing to the elided spelling. Only bare `Named`-to-`Named`
/// alias equivalence is flagged — generic annotations either match
/// canonically (already stripped) or genuinely differ.
fn check_contextual_arm_annotations(
    block: &Block,
    expected: Option<&TypeExpr>,
    symbols: &SymbolTable,
    errors: &mut Vec<CanonError>,
) {
    let n = block.exprs.len();
    for (i, expr) in block.exprs.iter().enumerate() {
        let exp = if i + 1 == n { expected } else { None };
        contextual_arm_annotations_expr(expr, exp, symbols, errors);
    }
}

fn contextual_arm_annotations_expr(
    expr: &Expr,
    expected: Option<&TypeExpr>,
    symbols: &SymbolTable,
    errors: &mut Vec<CanonError>,
) {
    match expr {
        Expr::Match {
            scrutinee, arms, ..
        } => {
            contextual_arm_annotations_expr(scrutinee, None, symbols, errors);
            for arm in arms {
                if let (
                    Some(TypeExpr::Named { name: ctx_name, .. }),
                    TypeExpr::Named {
                        name: arm_name,
                        generics,
                        span,
                    },
                ) = (expected, &arm.return_ty)
                {
                    // A minted context (`Eq<Option<Int>>`) is compiler
                    // output: its arms keep the source's spelling.
                    if generics.is_empty()
                        && arm_name != ctx_name
                        && !symbols.given.contains(ctx_name)
                        && crate::monomorph::instantiation_head(ctx_name).is_none()
                        && arm_name != crate::ast::ELIDED_RETURN
                        && symbols.resolve_alias(arm_name) == symbols.resolve_alias(ctx_name)
                    {
                        errors.push(CanonError::CheckError {
                            message: format!(
                                "arm type `{arm_name}` restates the context type `{ctx_name}` \
                                 through its alias chain: elide it (`* Pattern {{ … }}`)"
                            ),
                            span: *span,
                        });
                    }
                }
                let semantic = if crate::ast::is_elided_return_ty(&arm.return_ty) {
                    expected.cloned()
                } else {
                    Some(arm.return_ty.clone())
                };
                check_contextual_arm_annotations(&arm.body, semantic.as_ref(), symbols, errors);
            }
        }
        Expr::Lambda {
            return_ty, body, ..
        } => {
            check_contextual_arm_annotations(body, Some(return_ty), symbols, errors);
        }
        Expr::MethodCall { receiver, args, .. } => {
            contextual_arm_annotations_expr(receiver, None, symbols, errors);
            for a in args {
                contextual_arm_annotations_expr(a, None, symbols, errors);
            }
        }
        Expr::Constructor { args, .. } => {
            for a in args {
                contextual_arm_annotations_expr(a, None, symbols, errors);
            }
        }
        Expr::Try { inner, .. } | Expr::Await { inner, .. } => {
            contextual_arm_annotations_expr(inner, None, symbols, errors);
        }
        Expr::FieldAccess { receiver, .. } => {
            contextual_arm_annotations_expr(receiver, None, symbols, errors);
        }
        Expr::ProductValue { fields, .. } => {
            for f in fields {
                contextual_arm_annotations_expr(f, None, symbols, errors);
            }
        }
        _ => {}
    }
}

/// A lambda is handed to what calls it: an argument of a call (a list
/// builtin's, or an input of a function type). Anywhere else it is a
/// value nothing can call, and none of its kind is stored or returned.
fn check_lambda_position(e: &Expr, handed: bool, errors: &mut Vec<CanonError>) {
    let args_of = |args: &[Expr], errors: &mut Vec<CanonError>| {
        for a in args {
            match a {
                Expr::ProductValue { fields, .. } => {
                    for f in fields {
                        check_lambda_position(f, true, errors);
                    }
                }
                other => check_lambda_position(other, true, errors),
            }
        }
    };
    match e {
        Expr::Lambda { body, span, .. } => {
            if !handed {
                errors.push(CanonError::CheckError {
                    message: "a lambda is handed to a call, as an argument: here nothing \
                              receives it"
                        .to_string(),
                    span: *span,
                });
            }
            for x in &body.exprs {
                check_lambda_position(x, false, errors);
            }
        }
        Expr::MethodCall { receiver, args, .. } => {
            check_lambda_position(receiver, false, errors);
            args_of(args, errors);
        }
        Expr::Constructor { name, args, .. } => {
            if name.name == "List" {
                for a in flatten_product_args(args) {
                    check_lambda_position(a, false, errors);
                }
            } else {
                args_of(args, errors);
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            check_lambda_position(scrutinee, false, errors);
            for arm in arms {
                for x in &arm.body.exprs {
                    check_lambda_position(x, false, errors);
                }
            }
        }
        Expr::Try { inner, .. } | Expr::Await { inner, .. } => {
            check_lambda_position(inner, false, errors)
        }
        Expr::ProductValue { fields, .. } => {
            for f in fields {
                check_lambda_position(f, false, errors);
            }
        }
        Expr::FieldAccess { receiver, .. } => check_lambda_position(receiver, false, errors),
        _ => {}
    }
}

/// The span of the first `T^N` anywhere inside a type expression, or
/// `None`.
fn repetition_in(ty: &TypeExpr) -> Option<Span> {
    match ty {
        TypeExpr::Repeat { span, .. } => Some(*span),
        TypeExpr::Named { generics, .. } => generics.iter().find_map(repetition_in),
        TypeExpr::Union { variants: tys, .. } | TypeExpr::Product { fields: tys, .. } => {
            tys.iter().find_map(repetition_in)
        }
        TypeExpr::Function {
            params, return_ty, ..
        } => params
            .iter()
            .chain([return_ty.as_ref()])
            .find_map(repetition_in),
    }
}

/// Validate a repetition's shape: the count must be at least 2 (`T^1`
/// is ceremony around a plain `T`, `T^0` is `Unit`).
fn check_repetition_shape(ty: &TypeExpr, errors: &mut Vec<CanonError>) {
    match ty {
        TypeExpr::Repeat { count, span, .. } if *count < 2 => {
            errors.push(CanonError::CheckError {
                message: format!(
                    "repetition `^{count}` needs a count of at least 2 — a single \
                     component is a plain type"
                ),
                span: *span,
            });
        }
        TypeExpr::Product { fields, .. } => {
            for f in fields {
                check_repetition_shape(f, errors);
            }
        }
        _ => {}
    }
}

/// A parameter list's call-site arity: a `T^N` parameter counts as N
/// values, everything else as one.
fn params_arity(params: &[Param]) -> usize {
    params
        .iter()
        .map(|p| match &p.ty {
            TypeExpr::Repeat { count, .. } => *count as usize,
            _ => 1,
        })
        .sum()
}

/// Flatten a parameter type into its component type names: a named type
/// contributes itself, a product its fields, and a `T^N` repetition N
/// copies of its element — one name per call-site value.
fn push_component_names(ty: &TypeExpr, components: &mut Vec<String>) {
    match ty {
        TypeExpr::Named { name, .. } => components.push(name.clone()),
        TypeExpr::Product { fields, .. } => {
            for field in fields {
                push_component_names(field, components);
            }
        }
        TypeExpr::Repeat { ty, count, .. } => {
            if let TypeExpr::Named { name, .. } = ty.as_ref() {
                for _ in 0..*count {
                    components.push(name.clone());
                }
            }
        }
        _ => {}
    }
}

/// Collect `T^N` parameters (top-level or as product components) into
/// the scope's repeated map. The element must be a bare named type —
/// anything else never parses as a parameter.
fn push_repeated_params(ty: &TypeExpr, repeated: &mut HashMap<String, u64>) {
    match ty {
        TypeExpr::Repeat { ty, count, .. } => {
            if let TypeExpr::Named { name, .. } = ty.as_ref() {
                repeated.insert(name.clone(), *count);
            }
        }
        TypeExpr::Product { fields, .. } => {
            for f in fields {
                push_repeated_params(f, repeated);
            }
        }
        _ => {}
    }
}

fn check_block(
    block: &Block,
    return_ty: &TypeExpr,
    scope: &ExprScope,
    symbols: &SymbolTable,
    errors: &mut Vec<CanonError>,
) {
    if block.exprs.is_empty() {
        errors.push(CanonError::CheckError {
            message: "function body must contain at least one expression".to_string(),
            span: block.span,
        });
        return;
    }

    for expr in &block.exprs {
        check_expr(expr, scope, symbols, errors);
    }

    let last = block.exprs.last().unwrap();
    let last_ty = expr_type_name_in_scope(last, symbols);
    // An instance named by its inputs (`Json<List<Int>>`) is the type
    // its member builds.
    let last_ty = match symbols.aliases.get(&last_ty) {
        Some(built) if last_ty.contains('<') => built.clone(),
        _ => last_ty,
    };
    // A function gives the values of the type after its arrow.
    let given = |name: &str| symbols.given_by(name).to_string();
    let last_ty = given(&last_ty);
    let return_ty_name = match return_ty {
        TypeExpr::Named { name, .. } => given(name),
        _ => "<complex>".to_string(),
    };
    // Newtype substitutability: the produced value satisfies the declared
    // return when either type's alias chain reaches the other — a body
    // producing `Html` satisfies `-> Button` where `Button = Html` (the
    // underlying flows into the alias slot), and a body producing
    // `Rest` (`Rest = Map`) satisfies `-> Map`.
    let alias_compatible = |from: &str, to: &str| -> bool {
        let mut cur = from.to_string();
        for _ in 0..20 {
            if cur == to {
                return true;
            }
            match symbols.aliases.get(&cur) {
                Some(next) => cur = next.clone(),
                None => return false,
            }
        }
        false
    };
    // `Unit` is zero-width and single-valued, so every type rooted at it
    // (`Exited`, `Printed`, …) holds the same one value — they are freely
    // interchangeable in a return position: any effect marker may flow
    // into another. (Data-carrying newtypes — `String`- or
    // `Int`-rooted — stay strict: only a reachable alias chain compatible.)
    let both_unit_rooted =
        alias_compatible(&last_ty, "Unit") && alias_compatible(&return_ty_name, "Unit");
    if last_ty != return_ty_name
        && last_ty != "<unknown>"
        && !both_unit_rooted
        && !alias_compatible(&last_ty, &return_ty_name)
        && !alias_compatible(&return_ty_name, &last_ty)
    {
        errors.push(CanonError::CheckError {
            message: format!(
                "function returns `{}` but last expression has type `{}`{}",
                return_ty_name,
                last_ty,
                if return_ty_name == "Run" && alias_compatible(&last_ty, "Unit") {
                    ": a program ends `Ok()`"
                } else {
                    ""
                }
            ),
            span: last.span(),
        });
        return;
    }
    check_held(last, return_ty, symbols, errors);
}

/// What `Ok`, `Err` or `Some` holds at the end of a body, an arm or a
/// lambda is what the declared type says: `text -> Ok` is no
/// `Result<Int, E>`.
fn check_held(
    last: &Expr,
    return_ty: &TypeExpr,
    symbols: &SymbolTable,
    errors: &mut Vec<CanonError>,
) {
    let (variant, held) = match last {
        Expr::Constructor { name, args, .. } if args.len() == 1 => (&name.name, &args[0]),
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } if args.is_empty() => (&method.name, &**receiver),
        _ => return,
    };
    let at = match variant.as_str() {
        "Ok" | "Some" => 0,
        "Err" => 1,
        _ => return,
    };
    let TypeExpr::Named { generics, .. } = return_ty else {
        return;
    };
    let Some(TypeExpr::Named { name: expected, .. }) = generics.get(at) else {
        return;
    };
    // `found = Unit => Result<Cat, E>` holds a `Cat`.
    let expected = symbols.given_by(expected);
    // `text -> Twist` with a `Twist` that can fail is a `Result`, also in
    // the constructor of `Twist` that takes a text.
    if let Some((of, call)) = wrapped_member(held, symbols) {
        errors.push(CanonError::CheckError {
            message: format!(
                "`{variant}` holds a `{expected}` here, and `{of} -> {call}` calls the constructor \
                 that may fail: give the value itself to `{variant}`, or take the call's with `?`"
            ),
            span: held.span(),
        });
        return;
    }
    // A variant is typed as its union: `Rename(…)` is still a `Rename`.
    let built = match held {
        Expr::MethodCall { method, .. } => Some(&method.name),
        Expr::Constructor { name, .. } => Some(&name.name),
        _ => None,
    };
    if built.is_some_and(|built| built == expected) {
        return;
    }
    let found = expr_type_name_in_scope(held, symbols);
    let reaches = |from: &str, to: &str| {
        let mut current = Some(from);
        std::iter::from_fn(|| {
            let name = current?;
            current = symbols.aliases.get(name).map(String::as_str);
            Some(name)
        })
        .take(20)
        .any(|name| name == to)
    };
    let known = |name: &str| {
        let head = name.split('<').next().unwrap_or(name);
        symbols.types.contains(head)
    };
    let one = |a: &str, b: &str| reaches(a, b) || reaches(b, a);
    let widens = symbols
        .variant_of
        .get(&found)
        .is_some_and(|of| one(of, expected));
    let units = reaches(&found, "Unit") && reaches(expected, "Unit");
    if known(&found) && known(expected) && !one(&found, expected) && !widens && !units {
        errors.push(CanonError::CheckError {
            message: format!("`{variant}` holds a `{expected}` here, and this is a `{found}`"),
            span: held.span(),
        });
    }
}

/// The member that a pipe of one value into a type selects, if it gives an
/// `Option` or a `Result`: the type it takes and the one it constructs.
fn wrapped_member(call: &Expr, symbols: &SymbolTable) -> Option<(String, String)> {
    let (value, name) = match call {
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } if args.is_empty() => (&**receiver, &method.name),
        Expr::Constructor { name, args, .. } if args.len() == 1 => (&args[0], &name.name),
        _ => return None,
    };
    let mut current = expr_type_name_in_scope(value, symbols);
    for _ in 0..20 {
        let member = symbols.methods.get(&(current.clone(), name.clone()));
        if let Some(member) = member.filter(|m| m.arity == 0) {
            let wraps = matches!(&member.returns, TypeExpr::Named { name, .. }
                if name == "Option" || name == "Result");
            return wraps.then(|| (current, name.clone()));
        }
        current = symbols.aliases.get(&current)?.clone();
    }
    None
}

/// Validate a literal-pattern dispatch: `scrutinee.( * ("a") -> R {…}
/// * ("b") -> R {…} * (String) -> R {…} )`.
///
/// Rules (see the language spec § Literal Dispatch):
///   * The scrutinee must be `String` or `Int` (directly or through a
///     newtype alias chain), matching the literal kind of every arm.
///   * The final arm is a mandatory catch-all naming the scrutinee's
///     type — literal arms can never be exhaustive, so totality comes
///     from the catch-all.
///   * Literal arms follow canonical order (alphabetical for strings,
///     ascending for ints) with no duplicates — the same
///     "one canonical spelling" rule as everywhere else.
fn check_literal_dispatch(
    arms: &[MatchArm],
    scrutinee_ty: &str,
    scope: &ExprScope,
    symbols: &SymbolTable,
    errors: &mut Vec<CanonError>,
    span: crate::error::Span,
) {
    let generic_scope: HashSet<String> = HashSet::new();
    let base = symbols.resolve_alias(scrutinee_ty);
    let scrutinee_known = !scrutinee_ty.is_empty() && scrutinee_ty != "<unknown>";
    if scrutinee_known && base != "String" && base != "Int" {
        errors.push(CanonError::CheckError {
            message: format!(
                "literal dispatch requires a `String` or `Int` scrutinee: `{}` is neither",
                scrutinee_ty
            ),
            span,
        });
    }
    if !arms.iter().any(|a| a.literals.is_empty()) {
        errors.push(CanonError::CheckError {
            message: format!(
                "literal dispatch must end with a catch-all arm `({})`: \
                 literal arms can never be exhaustive",
                if scrutinee_known {
                    scrutinee_ty
                } else {
                    "String"
                }
            ),
            span,
        });
    }
    for (i, arm) in arms.iter().enumerate() {
        check_type_expr(&arm.return_ty, symbols, &generic_scope, errors);
        for literal in &arm.literals {
            let message = match literal {
                ArmLiteral::Str(_) if scrutinee_known && base == "Int" => {
                    "string literal arm on an `Int` scrutinee"
                }
                ArmLiteral::Int(_) if scrutinee_known && base == "String" => {
                    "integer literal arm on a `String` scrutinee"
                }
                _ => continue,
            };
            errors.push(CanonError::CheckError {
                message: message.to_string(),
                span: arm.span,
            });
        }
        if arm.literals.is_empty() {
            if i != arms.len() - 1 {
                errors.push(CanonError::CheckError {
                    message: "the catch-all arm must be the last arm of a literal dispatch"
                        .to_string(),
                    span: arm.span,
                });
            }
            check_type_expr(&arm.param_ty, symbols, &generic_scope, errors);
            if let TypeExpr::Named {
                name, span: pspan, ..
            } = &arm.param_ty
            {
                if scrutinee_known && name != scrutinee_ty && symbols.resolve_alias(name) != base {
                    errors.push(CanonError::CheckError {
                        message: format!(
                            "catch-all arm `({})` does not match the scrutinee type `{}`",
                            name, scrutinee_ty
                        ),
                        span: *pspan,
                    });
                }
            }
        }
        // The scrutinee value is in scope inside every arm body, under
        // its own type name (and its primitive base, mirroring the
        // receiver alias-chain rule in `build_local_scope`).
        let mut inner_scope = ExprScope {
            names: scope.names.clone(),
            repeated: scope.repeated.clone(),
        };
        if scrutinee_known {
            inner_scope.names.push(scrutinee_ty.to_string());
            if base != scrutinee_ty {
                inner_scope.names.push(base.to_string());
            }
        }
        for expr in &arm.body.exprs {
            check_expr(expr, &inner_scope, symbols, errors);
        }
    }
    // Canonical order + no duplicates: the literals of an arm ascend,
    // the arms ascend by their first literal, and no literal appears
    // twice in the dispatch.
    let key = |l: &ArmLiteral| match l {
        ArmLiteral::Int(v) => (*v, String::new()),
        ArmLiteral::Str(s) => (0, s.clone()),
    };
    let spell = |l: &ArmLiteral| match l {
        ArmLiteral::Int(v) => v.to_string(),
        ArmLiteral::Str(s) => format!("\"{s}\""),
    };
    let order = |l: &ArmLiteral| match l {
        ArmLiteral::Int(_) => "ascending",
        ArmLiteral::Str(_) => "alphabetical",
    };
    let mut seen: HashSet<(i64, String)> = HashSet::new();
    let mut previous_first: Option<&ArmLiteral> = None;
    for arm in arms.iter().filter(|a| !a.literals.is_empty()) {
        for (i, literal) in arm.literals.iter().enumerate() {
            if !seen.insert(key(literal)) {
                errors.push(CanonError::CheckError {
                    message: format!("duplicate literal arm `{}` in dispatch", spell(literal)),
                    span: arm.span,
                });
                continue;
            }
            let before = if i == 0 {
                previous_first
            } else {
                arm.literals.get(i - 1)
            };
            if let Some(before) = before {
                if std::mem::discriminant(before) == std::mem::discriminant(literal)
                    && key(literal) < key(before)
                {
                    errors.push(CanonError::CheckError {
                        message: format!(
                            "literal dispatch arms must be in {} order: `{}` should come before `{}`",
                            order(literal),
                            spell(literal),
                            spell(before)
                        ),
                        span: arm.span,
                    });
                }
            }
        }
        previous_first = arm.literals.first();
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
                let path = crate::error::file_path(td.span.file)?;
                let bare = td.name.name.rsplit('.').next().unwrap_or(&td.name.name);
                let interface = format!("/{}/main.can", crate::loader::kebab_case(bare));
                (path.ends_with(&interface) && path.contains('@')).then(|| td.name.name.clone())
            }
            _ => None,
        })
        .collect()
}

/// An entry's inputs, beside the HTTP handler's `Request`, are the
/// capabilities it receives (`Stdout * SystemClock => Run`, `Client *
/// Request => Response`): its world imports those interfaces and no others.
fn entry_inputs_are_capabilities(
    func: &FunctionDef,
    beside: &str,
    symbols: &SymbolTable,
    errors: &mut Vec<CanonError>,
) {
    let inputs = func.params.iter().flat_map(|p| match &p.ty {
        TypeExpr::Product { fields, .. } => fields.iter().collect::<Vec<_>>(),
        ty => vec![ty],
    });
    for ty in inputs {
        let name = crate::ast::type_expr_canonical(ty);
        if name != beside && !symbols.capabilities.contains(&name) {
            errors.push(CanonError::CheckError {
                message: format!(
                    "the entry receives capabilities only, and `{name}` is not one: a \
                     capability is a WASI interface the program reaches (`Environment`, \
                     `Stdout`, `SystemClock`, …)"
                ),
                span: ty.span(),
            });
        }
    }
}

/// A capability named where nothing binds it: only the entry receives one,
/// and every declaration on the way down takes it as an input.
fn capability_out_of_scope(name: &str, span: Span) -> CanonError {
    CanonError::CheckError {
        message: format!(
            "`{name}` is a capability: only the entry receives it (`{name} => Run`) — take it as \
             an input of this declaration and pass it down"
        ),
        span,
    }
}

fn check_expr(expr: &Expr, scope: &ExprScope, symbols: &SymbolTable, errors: &mut Vec<CanonError>) {
    match expr {
        Expr::Ident(ident) => {
            // A payload an arm binds under a repetition's name is that
            // payload (`* Some<Option<Int>> { Option }` under
            // `Option<Option<Int>>^2`); the components stay `Option.1` ….
            if let Some(count) = scope
                .repeated
                .get(&ident.name)
                .filter(|_| !scope.names.contains(&ident.name))
            {
                errors.push(CanonError::CheckError {
                    message: format!(
                        "`{0}` is a repetition parameter (`{0}^{1}`): its components are \
                         positional — use `{0}.1` … `{0}.{1}`",
                        ident.name, count
                    ),
                    span: ident.span,
                });
                return;
            }
            // An identifier in expression position names a *value*, and
            // the only things that carry one are parameters, repetition
            // components and arm bindings — all of which are in scope.
            // Knowing the *type* of the same name proves nothing: every
            // declared type is a known name, so a stale reference read
            // whatever the stack happened to hold instead of failing.
            // Sibling arms are where that lands, since seeding one arm
            // from its neighbour carries the neighbour's payload name
            // along, but a parameter dropped from a signature does it
            // too.
            // `Unit` is the exception, and the only one: it is the
            // single-value type, so its name carries a value with no
            // data to have come from anywhere. A capability is not: it
            // is the authority to reach the host, and only the entry
            // receives it (`SystemClock => Run`).
            if symbols.capabilities.contains(&ident.name) && !scope.contains(&ident.name) {
                errors.push(capability_out_of_scope(&ident.name, ident.span));
                return;
            }
            let is_unit_valued = !symbols.variant_of.contains_key(&ident.name)
                && symbols.resolve_alias(&ident.name) == "Unit";
            // A bare tag's arm binds nothing: the arm is the whole of what
            // the variant says, and the name would read an empty stack.
            if symbols.variant_of.contains_key(&ident.name)
                && !symbols.standalone_types.contains(&ident.name)
                && scope.contains(&ident.name)
            {
                errors.push(CanonError::CheckError {
                    message: format!(
                        "`{0}` carries no payload, so its arm binds nothing: build the value \
                         as `{0}()`",
                        ident.name
                    ),
                    span: ident.span,
                });
                return;
            }
            if !scope.contains(&ident.name) && ident.name != "Self" && !is_unit_valued {
                let message = match symbols.variant_of.get(&ident.name) {
                    Some(union_name) => format!(
                        "`{0}` is a variant of `{1}`: it names a value only inside its \
                         own `* {0}` arm",
                        ident.name, union_name
                    ),
                    None if symbols.knows_type(&ident.name) => format!(
                        "`{0}` is a type here, not a value: nothing in scope is called `{0}`",
                        ident.name
                    ),
                    None => format!("unknown name `{}`", ident.name),
                };
                errors.push(CanonError::CheckError {
                    message,
                    span: ident.span,
                });
            }
        }
        Expr::StringLit { .. } => {}
        Expr::IntLit { .. } | Expr::FloatLit { .. } => {}
        // A hole lowers to `-> Encoded`, so its value must have one: a
        // `T => Encoded` of its own, or the one derived from its shape.
        Expr::JsonLit { parts, .. } => {
            for part in parts {
                if let crate::ast::JsonLitPart::Interp(inner) = part {
                    check_expr(inner, scope, symbols, errors);
                    let ty = expr_type_name_in_scope(inner, symbols);
                    if ty != "<unknown>" && !method_known_via_aliases(&ty, "Encoded", 0, symbols) {
                        errors.push(CanonError::CheckError {
                            message: format!(
                                "a JSON hole writes its value with `-> Encoded`, and `{ty}` has \
                                 none: no writer derives from its shape — declare `{ty} => Encoded`"
                            ),
                            span: inner.span(),
                        });
                    }
                }
            }
        }
        Expr::HtmlLit { parts, .. } => {
            for part in parts {
                if let crate::ast::HtmlLitPart::Interp(inner) = part {
                    check_expr(inner, scope, symbols, errors);
                }
            }
        }
        // A hole lowers to `-> String`, so its value must have one.
        Expr::FormatLit { parts, .. } => {
            for part in parts {
                if let crate::ast::FormatLitPart::Interp(inner) = part {
                    check_expr(inner, scope, symbols, errors);
                    let ty = expr_type_name_in_scope(inner, symbols);
                    if !converts_to_string(&ty, symbols) {
                        let remedy = if ty.starts_with("List") {
                            "fold it into a `String` inside the hole".to_string()
                        } else {
                            format!("convert it inside the hole, or declare `{ty} => String`")
                        };
                        errors.push(CanonError::CheckError {
                            message: format!(
                                "a `{{…}}` hole renders its value with `-> String`, and `{ty}` \
                                 has none: {remedy}"
                            ),
                            span: inner.span(),
                        });
                    }
                }
            }
        }
        Expr::Constructor {
            name,
            type_args,
            args,
            span,
        } => {
            check_expr_type_args(&name.name, type_args, errors);
            if args.is_empty() && symbols.capabilities.contains(&name.name) {
                errors.push(capability_out_of_scope(&name.name, name.span));
                return;
            }
            let is_variant = symbols.variant_of.contains_key(&name.name);
            // A type that carries nothing (`Red = Unit`, a bare tag like
            // `None`) has no slot for a value: `None(1)` would drop it.
            let carries_nothing = name.name != "Unit"
                && (symbols.resolve_alias(&name.name) == "Unit"
                    || matches!(name.name.as_str(), "False" | "None" | "True"));
            if let [arg] = args.as_slice() {
                let given = expr_type_name_in_scope(arg, symbols);
                if carries_nothing
                    && symbols.resolve_alias(&given) != "Unit"
                    && !method_known_via_aliases(&given, &name.name, 0, symbols)
                {
                    errors.push(CanonError::CheckError {
                        message: format!(
                            "`{0}` carries nothing, so it takes no `{given}`: build it as `{0}()`",
                            name.name
                        ),
                        span: *span,
                    });
                }
            }
            // A free function with this exact name (like `Now = () -> Now`
            // or `randomInt = () -> Int`) makes the "constructor" call legal
            // even when the name isn't a known type. Its presence is signalled
            // by an entry in `extern_funcs` with a matching arity.
            let matches_free_func = symbols
                .free_funcs
                .get(&name.name)
                .is_some_and(|sig| sig.arity == args.len());
            // The concurrency combinators are methods, not bare calls —
            // `a.parallel(b)`, not `parallel(a, b)`. Canon has no bare
            // free-function call form anywhere else; steer to the method
            // spelling instead of reporting an unknown type.
            if CONCURRENT_COMBINATORS.contains(&name.name.as_str()) && !matches_free_func {
                errors.push(CanonError::CheckError {
                    message: format!(
                        "`{0}(…)` is not a call form: combinators are methods on the first future: `a.{0}(b)`",
                        name.name
                    ),
                    span: name.span,
                });
                for arg in args {
                    check_expr(arg, scope, symbols, errors);
                }
                return;
            }
            if crate::ast::is_builtin_pipe_vocabulary(&name.name)
                && !symbols.knows_type(&name.name)
                && !matches_free_func
            {
                errors.push(CanonError::CheckError {
                    message: format!(
                        "`{0}` is a builtin and has no prefix form: pipe into it (`… -> {0}`)",
                        name.name
                    ),
                    span: name.span,
                });
            } else if !symbols.knows_type(&name.name) && !is_variant && !matches_free_func {
                errors.push(CanonError::CheckError {
                    message: format!(
                        "unknown type `{}` in constructor{}",
                        name.name,
                        did_you_mean(&name.name, symbols)
                    ),
                    span: name.span,
                });
            }
            if let [arg] = args.as_slice() {
                let given = expr_type_name_in_scope(arg, symbols);
                errors.extend(not_an_input(&given, name, symbols));
            }
            // A lone scalar handed to a union with no member taking it
            // has no variant to become (the piped spelling is checked
            // with the rest of piped construction).
            if let [arg] = args.as_slice() {
                let arg_ty = expr_type_name_in_scope(arg, symbols);
                let target = symbols.resolve_alias(&name.name);
                let converted = member_takes(&arg_ty, &name.name, symbols);
                if let Some(arg_scalar) = scalar_primitive_root(symbols, &arg_ty) {
                    // A scalar newtype built from a different primitive
                    // (`Acc("")` with `Acc = Int`) has no conversion to
                    // run: the erasure would hand an `Int` slot a string.
                    if let Some(target_scalar) = scalar_primitive_root(symbols, &name.name) {
                        let numeric = matches!(
                            (target_scalar, arg_scalar),
                            ("Int", "Float") | ("Float", "Int")
                        );
                        if target_scalar != arg_scalar && !numeric && !converted {
                            errors.push(CanonError::CheckError {
                                message: format!(
                                    "`{}` expects a `{}`, found `{}`",
                                    name.name, target_scalar, arg_scalar
                                ),
                                span: name.span,
                            });
                        }
                    }
                    if let Some(kind) = non_scalar_kind(symbols, &name.name) {
                        if !converted && !injects_into(&arg_ty, target, symbols) {
                            errors.push(CanonError::CheckError {
                                message: format!(
                                    "`{}` is {kind}: a `{}` can't become one",
                                    name.name, arg_scalar
                                ),
                                span: name.span,
                            });
                        }
                    }
                } else if let Some(target_scalar) = scalar_primitive_root(symbols, &name.name) {
                    // The other way round: a union or a container is one
                    // pointer, and the erasure would hand it to the
                    // scalar's slot (`Put(Sack)` with `Put = String`).
                    let root = repr_root(&arg_ty, symbols);
                    let pointer = symbols.union_members.contains_key(&root)
                        || matches!(root.as_str(), "List" | "Option" | "Result" | "Stream");
                    if pointer && !converted {
                        errors.push(CanonError::CheckError {
                            message: format!(
                                "`{}` expects a `{}`, found `{}`",
                                name.name, target_scalar, arg_ty
                            ),
                            span: name.span,
                        });
                    }
                }
            }
            if !args.is_empty() {
                let handed: Vec<String> = flatten_product_args(args)
                    .iter()
                    .map(|a| expr_type_name_in_scope(a, symbols))
                    .collect();
                check_repetition_values(&name.name, &handed, symbols, name.span, errors);
            }
            if matches!(name.name.as_str(), "Option" | "Result") && !args.is_empty() {
                errors.push(CanonError::CheckError {
                    message: format!(
                        "`{}` is built by its variants: `Some(…)` / `None()`, `Ok(…)` / `Err(…)`",
                        name.name
                    ),
                    span: name.span,
                });
            }
            if name.name == "Unit" && !args.is_empty() {
                errors.push(CanonError::CheckError {
                    message: "`Unit` takes nothing: it is the one value of its type, `Unit()`"
                        .to_string(),
                    span: name.span,
                });
            }
            check_literal_form_ceremony(&name.name, args, errors);
            if name.name == "List" {
                check_list_literal_elements(args, symbols, *span, errors);
            }
            if args.is_empty() && !is_variant && !matches_free_func {
                let is_zero_data_builtin = ZERO_DATA_BUILTINS.contains(&name.name.as_str());
                let has_zero_arg_ctor = symbols
                    .methods
                    .get(&(name.name.clone(), "Self".to_string()))
                    .is_some_and(|sig| sig.arity == 0);
                if !is_zero_data_builtin && !has_zero_arg_ctor {
                    errors.push(CanonError::CheckError {
                        message: format!(
                            "constructor `{}()` is not allowed: empty constructors are disallowed",
                            name.name
                        ),
                        span: *span,
                    });
                }
            }
            if let Some((product, field_types)) = product_fields_of(&name.name, symbols) {
                // `Outer(tables)` with `Outer = Tables` relabels a value
                // that already is the product: no fields to supply.
                let relabel = product != name.name
                    && args.len() == 1
                    && widens_to(
                        &expr_type_name_in_scope(&args[0], symbols),
                        &product,
                        symbols,
                    );
                // `Span("checkout")` with a `String => Span` is a call of
                // that member, not a construction from fields.
                let member_call = args.len() == 1
                    && member_takes(
                        &expr_type_name_in_scope(&args[0], symbols),
                        &name.name,
                        symbols,
                    );
                if !relabel && !member_call {
                    check_product_construction_arity(
                        &name.name,
                        &field_types,
                        effective_call_arity(args),
                        *span,
                        errors,
                    );
                }
                if product == name.name && !member_call {
                    let arg_refs: Vec<&Expr> = args.iter().collect();
                    check_product_construction_types(
                        &name.name,
                        "field",
                        &field_types,
                        &arg_refs,
                        symbols,
                        *span,
                        errors,
                    );
                }
            }
            for arg in args {
                check_expr(arg, scope, symbols, errors);
            }
        }
        Expr::MethodCall {
            receiver,
            method,
            type_args,
            args,
            span,
            ..
        } => {
            check_expr_type_args(&method.name, type_args, errors);
            let errors_before_receiver = errors.len();
            check_expr(receiver, scope, symbols, errors);
            // A receiver that failed its own check has no type to name;
            // reporting that again would only echo the first error.
            let receiver_reported = errors.len() > errors_before_receiver;
            let recv_ty = expr_type_name_in_scope(receiver, symbols);
            if let Some(stream) = match method.name.as_str() {
                "Print" | "print" => Some("Stdout"),
                "Eprint" | "eprint" => Some("Stderr"),
                _ => None,
            } {
                let given = args.first().map(|a| expr_type_name_in_scope(a, symbols));
                // `canon test`'s harness is the compiler's own (span file
                // 0): it prints the verdicts with no capability to hand.
                let through = given.is_some_and(|ty| {
                    symbols.capabilities.contains(&ty) && ty.rsplit('.').next() == Some(stream)
                });
                if method.span.file != 0 && (args.len() != 1 || !through) {
                    errors.push(CanonError::CheckError {
                        message: format!(
                            "`{}` writes through its stream's capability: `-> {}({stream})`",
                            method.name, method.name
                        ),
                        span: method.span,
                    });
                }
            }
            if check_lambda_element(
                receiver,
                &recv_ty,
                &method.name,
                args,
                symbols,
                *span,
                errors,
            ) {
                return;
            }
            // Applying a function-typed input: the value piped in is its
            // first input, the arguments the rest.
            if let Some(inputs) = symbols.function_inputs.get(&method.name) {
                if crate::ast::applies_function(&method.name, args) {
                    for a in args {
                        check_expr(a, scope, symbols, errors);
                    }
                    if !scope.contains(&method.name) {
                        errors.push(CanonError::CheckError {
                            message: format!(
                                "`{0}` is a function type: only an input of that type, in \
                                 scope as `{0}`, can be applied",
                                method.name
                            ),
                            span: method.span,
                        });
                        return;
                    }
                    let mut handed = vec![recv_ty.clone()];
                    handed.extend(
                        flatten_product_args(args)
                            .iter()
                            .map(|a| expr_type_name_in_scope(a, symbols)),
                    );
                    let fits = handed.len() == inputs.len()
                        && handed.iter().zip(inputs).all(|(h, i)| {
                            h == "<unknown>"
                                || symbols.alias_chain(h).contains(i)
                                || symbols.alias_chain(i).contains(h)
                                // A name says which container it is, not
                                // what that holds.
                                || i.split_once('<').is_some_and(|(of, _)| {
                                    symbols.alias_chain(h).iter().any(|n| n == of)
                                })
                        });
                    if !fits && !receiver_reported {
                        errors.push(CanonError::CheckError {
                            message: format!(
                                "`{}` takes `{}`, but is handed `{}`",
                                method.name,
                                inputs.join(" * "),
                                handed.join(" * ")
                            ),
                            span: *span,
                        });
                    }
                    return;
                }
            }
            // Message application: `map -> Insert(Key("a") * Value("1"))`
            // builds the message from what rides in the parentheses and
            // applies the receiver's command for it. A value that already
            // is the message passes through (`Node.Rest -> Insert(Insert)`
            // in a recursive body); a payload-less message (`Clear =
            // Unit`) takes nothing.
            if symbols.message_sig(&recv_ty, &method.name).is_some() {
                let whole_message = args.len() == 1
                    && symbols
                        .alias_chain(&expr_type_name_in_scope(&args[0], symbols))
                        .contains(&method.name);
                if whole_message {
                    check_expr(&args[0], scope, symbols, errors);
                } else if symbols.resolve_alias(&method.name) == "Unit" {
                    if !args.is_empty() {
                        errors.push(CanonError::CheckError {
                            message: format!(
                                "`{}` carries no payload: apply it as `-> {}`",
                                method.name, method.name
                            ),
                            span: *span,
                        });
                    }
                } else {
                    let message = Expr::Constructor {
                        name: method.clone(),
                        type_args: Vec::new(),
                        args: args.clone(),
                        span: *span,
                    };
                    check_expr(&message, scope, symbols, errors);
                }
                return;
            }
            for arg in args {
                check_expr(arg, scope, symbols, errors);
            }
            // A command is reached through its message, never through the
            // type it returns: `map -> Map(Insert(…))` spells the same
            // call a second way.
            let handed: Vec<String> = flatten_product_args(args)
                .iter()
                .filter(|a| !matches!(a, Expr::Lambda { .. }))
                .map(|a| expr_type_name_in_scope(a, symbols))
                .collect();
            if !args.is_empty()
                && symbols.messages.keys().any(|(r, m)| {
                    r == &method.name
                        && handed.iter().any(|h| {
                            h == "<unknown>"
                                || symbols.alias_chain(h).contains(m)
                                || symbols.alias_chain(m).contains(h)
                        })
                })
                && symbols.alias_chain(&recv_ty).contains(&method.name)
            {
                errors.push(CanonError::CheckError {
                    message: format!(
                        "a command is applied by piping the value into its message \
                         (`{} -> Message(…)`), not by constructing `{}` around it",
                        recv_ty, method.name
                    ),
                    span: *span,
                });
                return;
            }
            // For types that are both a standalone typedef and a variant of a union,
            // try method lookup on the specific type first (e.g. JsonObject.get before
            // falling back to JsonValue.get).
            let recv_ty_specific: String = match receiver.as_ref() {
                Expr::Ident(ident)
                    if symbols.standalone_types.contains(&ident.name)
                        && symbols.variant_of.contains_key(&ident.name) =>
                {
                    ident.name.clone()
                }
                Expr::Constructor { name, .. }
                    if symbols.standalone_types.contains(&name.name)
                        && symbols.variant_of.contains_key(&name.name) =>
                {
                    name.name.clone()
                }
                _ => recv_ty.clone(),
            };
            let effective_arity = effective_call_arity(args);
            // A method lookup tries, in order: the specific receiver type,
            // the broader receiver type (when they differ), and the alias
            // chain of each. This lets methods declared on `String`/`Int`/…
            // be invoked on user aliases (`Path`, `Now`, `Url`, …) without
            // redeclaring them.
            // Concurrency combinators are compiler builtins invoked as
            // methods on the first future: `a.parallel(b)` / `a.race(b)`.
            // The receiver's static type is a `Future<T>` produced by an
            // async call, which ordinary method lookup can't see.
            let is_concurrent_combinator =
                CONCURRENT_COMBINATORS.contains(&method.name.as_str()) && effective_arity == 1;
            if is_concurrent_combinator {
                check_combined(&method.name, [receiver, &args[0]], symbols, errors);
            }
            // Piped construction: `A -> B(rest)` is the same call as
            // `B(A * rest)`, so a method whose name is a type constructor
            // (a typedef, a union variant, or a primitive) is really
            // building a `B` — the receiver fills the first input slot.
            // A builtin's name is its operation even where it also names a
            // type (`Length = Int`), unless a declared family owns it —
            // codegen's `is_builtin_op` routing, mirrored.
            let builtin_op = crate::ast::is_builtin_pipe_vocabulary(&method.name)
                && !symbols.methods.keys().any(|(_, m)| m == &method.name);
            let is_piped_construction = !builtin_op
                && (symbols.standalone_types.contains(&method.name)
                    || symbols.variant_of.contains_key(&method.name)
                    || matches!(
                        method.name.as_str(),
                        "Int" | "Float" | "String" | "Bool" | "Some" | "None" | "Ok" | "Err"
                    ));
            // Construction alone only accounts for the arguments when the
            // name takes them: a multi-field product takes the rest of its
            // fields, and the wrappers take their payload. Anything else
            // carrying arguments has to match a declared constructor at
            // that arity — otherwise the receiver relabels to the newtype,
            // the arguments are dropped on the floor, and codegen emits a
            // call with the wrong stack shape.
            let construction_takes_args = effective_arity == 0
                || symbols
                    .product_fields
                    .get(&method.name)
                    .is_some_and(|fields| fields.len() >= 2)
                || matches!(method.name.as_str(), "Some" | "Ok" | "Err");
            let has_alias_method =
                method_known_via_aliases(&recv_ty_specific, &method.name, effective_arity, symbols)
                    || (recv_ty_specific != recv_ty
                        && method_known_via_aliases(
                            &recv_ty,
                            &method.name,
                            effective_arity,
                            symbols,
                        ));
            let known = is_concurrent_combinator
                || (is_piped_construction && construction_takes_args)
                || has_alias_method;
            check_repeated_inputs(&recv_ty, &method.name, args, symbols, *span, errors);
            if let Some((case, union)) = case_of(receiver, &method.name, symbols) {
                errors.push(CanonError::CheckError {
                    message: format!(
                        "`{case}()` is a `{union}`, and `{0}` takes the `{case}` an arm \
                         binds: dispatch on the `{union}`, and write `{case} -> {0}` in the arm",
                        method.name
                    ),
                    span: *span,
                });
            }
            if !(known || (recv_ty == "<unknown>" && receiver_reported)) {
                errors.push(CanonError::CheckError {
                    message: if recv_ty == "<unknown>" {
                        format!(
                            "the value piped into `{}` has no type the checker can name here — \
                             give it one with a relabel (`-> Type`) before the pipe",
                            method.name
                        )
                    } else {
                        let hint = if symbols.knows_type(&method.name)
                            || symbols.free_funcs.contains_key(&method.name)
                            || crate::ast::is_builtin_pipe_vocabulary(&method.name)
                        {
                            String::new()
                        } else {
                            did_you_mean(&method.name, symbols)
                        };
                        format!(
                            "no method `{}` on type `{}` with {} argument(s){}",
                            method.name, recv_ty, effective_arity, hint
                        )
                    },
                    span: *span,
                });
            } else if is_piped_construction
                && (!has_alias_method || widens_to(&recv_ty, &method.name, symbols))
            {
                // The canonical call form pipes the first arg (`A -> B(rest)`
                // for `B(A * rest)`), so a multi-field product's construction
                // reaches the checker as a `MethodCall`, not an
                // `Expr::Constructor` — the receiver fills the first field
                // slot and `args` (itself flattened the same way a direct
                // constructor's args are) fills the rest.
                if let Some((product, field_types)) = product_fields_of(&method.name, symbols) {
                    // `tables -> Outer` with `Outer = Tables` is a relabel
                    // of the product, not a construction.
                    let relabel = product != method.name
                        && args.is_empty()
                        && widens_to(&recv_ty, &product, symbols);
                    if !relabel && !is_product_rebuild(&recv_ty, &method.name, args, symbols) {
                        check_product_construction_arity(
                            &method.name,
                            &field_types,
                            1 + effective_call_arity(args),
                            *span,
                            errors,
                        );
                    }
                }
            }
            if known {
                check_builtin_args(
                    receiver,
                    &recv_ty,
                    &method.name,
                    args,
                    symbols,
                    *span,
                    errors,
                );
            }
            if is_piped_construction && !has_alias_method {
                if args.is_empty() {
                    errors.extend(not_an_input(&recv_ty, method, symbols));
                }
                // A field written as a construction (`state -> Nums`): no
                // constructor builds the field's type from the product, so
                // codegen would relabel the product's pointer as the
                // field. The likely intent was the field read, so teach
                // that spelling.
                let recv_terminal = symbols.resolve_alias(&recv_ty);
                if !widens_to(&recv_ty, &method.name, symbols)
                    && symbols
                        .product_fields
                        .get(recv_terminal)
                        .is_some_and(|fields| fields.len() >= 2 && fields.contains(&method.name))
                {
                    errors.push(CanonError::CheckError {
                        message: format!(
                            "`{m}` is a field of `{r}` — read it with `.{m}`; `-> {m}` is construction, and no `{r} => {m}` constructor exists",
                            m = method.name,
                            r = recv_terminal
                        ),
                        span: *span,
                    });
                }
                // A scalar newtype (`Greeting = String`) or a bare
                // primitive pipe (`x -> Int`) erases to its underlying
                // primitive at the value level: codegen leaves the
                // receiver's own compiled representation on the stack
                // unchanged (see `compile_method_call`'s scalar-erasure
                // fallback). If the receiver's static type resolves to a
                // *different* primitive and no declared conversion method
                // covers the pair (that's what `has_alias_method` already
                // checked), the emitted wasm has the wrong stack shape —
                // an `i64` where the callee expects a string's `i32`
                // pointer/length pair, for instance — and wasmtime rejects
                // it as invalid. Catch the mismatch here instead.
                if let Some(target_scalar) = scalar_primitive_root(symbols, &method.name) {
                    if let Some(recv_scalar) = scalar_primitive_root(symbols, &recv_ty) {
                        // The Int ↔ Float pair is the one cross-primitive
                        // conversion codegen owns (wasm numerics:
                        // `i64.trunc_f64_s` / `f64.convert_i64_s`), so
                        // `x -> Int` on a Float truncates rather than
                        // mismatching. Every other conversion is a stdlib
                        // constructor (`has_alias_method` above).
                        let is_numeric_conversion = matches!(
                            (target_scalar, recv_scalar),
                            ("Int", "Float") | ("Float", "Int")
                        );
                        if target_scalar != recv_scalar && !is_numeric_conversion {
                            errors.push(CanonError::CheckError {
                                message: format!(
                                    "`{}` expects a `{}`, found `{}`",
                                    method.name, target_scalar, recv_scalar
                                ),
                                span: *span,
                            });
                        }
                    } else {
                        // Same stack-shape hole from the other side: a
                        // receiver whose alias chain terminates in a
                        // multi-field product (one pointer at the value
                        // level) piped into a scalar constructor. The
                        // erasure fallback would leave the product's
                        // pointer where the primitive's representation
                        // belongs. Only a *known* multi-field product
                        // fires — unknown, generic, union, and
                        // single-field receivers keep the conservative
                        // pass-through above.
                        if let Some(recv_fields) = symbols
                            .product_fields
                            .get(recv_terminal)
                            .filter(|fields| fields.len() >= 2)
                        {
                            if !recv_fields.contains(&method.name) {
                                errors.push(CanonError::CheckError {
                                    message: format!(
                                        "`{}` expects a `{}`, found `{}`",
                                        method.name, target_scalar, recv_ty
                                    ),
                                    span: *span,
                                });
                            }
                        } else if matches!(recv_terminal, "List" | "Option" | "Result") {
                            // Same hole again: a container is one pointer
                            // at the value level, so the erasure fallback
                            // would hand the constructed type the
                            // container's pointer. The payload has to be
                            // taken out first.
                            errors.push(CanonError::CheckError {
                                message: format!(
                                    "`{}` expects a `{}`, found `{}`: unwrap it with `?`, or \
                                     dispatch on it, before constructing",
                                    method.name, target_scalar, recv_terminal
                                ),
                                span: *span,
                            });
                        } else if recv_terminal == "Stream" {
                            // A stream is one pointer to its stage, and
                            // its chunks are what a string constructor
                            // could take.
                            errors.push(CanonError::CheckError {
                                message: format!(
                                    "`{}` expects a `{}`, found a stream: drain it with `-> String`, \
                                     or pull a chunk with `-> First`, before constructing",
                                    method.name, target_scalar
                                ),
                                span: *span,
                            });
                        } else if recv_terminal == "Unit" {
                            // `Unit` carries no value for the scalar to hold.
                            errors.push(CanonError::CheckError {
                                message: format!(
                                    "`{}` expects a `{}`, found `{}`, which carries nothing",
                                    method.name, target_scalar, recv_ty
                                ),
                                span: *span,
                            });
                        } else if symbols.union_members.contains_key(recv_terminal) {
                            // And again for a user union: one pointer at
                            // the value level, with no rendering of it.
                            // `Bool` reaches `String` through the stdlib
                            // family, which `has_alias_method` already
                            // took. The erasure fallback handed the
                            // constructed type the union's pointer, and
                            // codegen, finding nothing to do with it,
                            // dropped the value — the statement compiled,
                            // ran, and printed nothing at all.
                            errors.push(CanonError::CheckError {
                                message: format!(
                                    "`{}` expects a `{}`, found the union `{}`: dispatch on it \
                                     before constructing",
                                    method.name, target_scalar, recv_terminal
                                ),
                                span: *span,
                            });
                        }
                    }
                } else if args.is_empty()
                    && !member_takes(&recv_ty, &method.name, symbols)
                    && other_union(receiver, &method.name, symbols)
                {
                    errors.push(CanonError::CheckError {
                        message: format!(
                            "a `{}` can't become a `{}`, another union: dispatch on it, and \
                             build each case",
                            symbols.given_by(&recv_ty),
                            symbols.given_by(&method.name)
                        ),
                        span: *span,
                    });
                } else if let Some(recv_scalar) = scalar_primitive_root(symbols, &recv_ty)
                    .or_else(|| (symbols.resolve_alias(&recv_ty) == "Unit").then_some("Unit"))
                    .or_else(|| {
                        let root = repr_root(&recv_ty, symbols);
                        let target = symbols.resolve_alias(&method.name);
                        ["List", "Option", "Result", "Stream"]
                            .into_iter()
                            .find(|c| *c == root && *c != target)
                    })
                {
                    // The other direction: a scalar or a bare container
                    // piped into a union has no variant to become — the
                    // erasure fallback would hand the union a string,
                    // number or list where its tagged pointer belongs.
                    let target = symbols.resolve_alias(&method.name);
                    if let Some(kind) = non_scalar_kind(symbols, &method.name) {
                        if args.is_empty()
                            && !receiver_reported
                            && !member_takes(&recv_ty, &method.name, symbols)
                            && !injects_into(&recv_ty, target, symbols)
                            && !case_taken(receiver, recv_scalar, &method.name, symbols)
                        {
                            let found = match &**receiver {
                                Expr::Ident(value) if value.name != recv_scalar => {
                                    format!("`{}`, a `{recv_scalar}`,", value.name)
                                }
                                _ => format!("a `{recv_scalar}`"),
                            };
                            errors.push(CanonError::CheckError {
                                message: format!(
                                    "`{}` is {kind}: {found} can't become one",
                                    method.name
                                ),
                                span: *span,
                            });
                        }
                    }
                }
            }
            if is_piped_construction && !has_alias_method {
                let handed: Vec<String> = std::iter::once(recv_ty.clone())
                    .chain(
                        flatten_product_args(args)
                            .iter()
                            .map(|a| expr_type_name_in_scope(a, symbols)),
                    )
                    .collect();
                check_repetition_values(&method.name, &handed, symbols, *span, errors);
            }
            if is_piped_construction {
                // The canonical call form pipes the first arg (`A -> B(rest)`
                // for `B(A * rest)`), so a multi-field product's construction
                // reaches the checker as a `MethodCall`, not an
                // `Expr::Constructor` — validate it the same way, with the
                // receiver standing in for the first constructor arg.
                // A constructor's *declared input components* are checked
                // the same way a product type's fields are: the Binding
                // Rule (`docs/src/spec/functions.md`) says types alone must
                // select each component, so written order deciding one is
                // the error. `product_fields` covers `B(a * b)` where `B`
                // is a product type; `ctor_components` covers
                // `(A * B) => C`, where the product is the constructor's
                // input rather than the constructed type.
                // A newtype registers a single-component `product_fields`
                // entry, so require a real multi-field product before it
                // wins the lookup.
                // A family member taking the receiver at this arity is a
                // call, not the product's construction (`host ->
                // Redis(port)` beside `Redis = Pending * Socket`), as
                // codegen routes it.
                // Values that each fit a field of the product build it
                // even so (`description -> Comment(link)` beside
                // `Description * Issue => Comment`).
                let fits = |handed: &str, field: &str| {
                    symbols.alias_chain(handed).iter().any(|t| t == field)
                        || symbols.alias_chain(field).iter().any(|t| t == handed)
                };
                let fills_fields = symbols
                    .product_fields
                    .get(&method.name)
                    .is_some_and(|fields| {
                        let handed: Vec<String> = std::iter::once(recv_ty.clone())
                            .chain(
                                flatten_product_args(args)
                                    .iter()
                                    .map(|a| expr_type_name_in_scope(a, symbols)),
                            )
                            .collect();
                        handed.len() == fields.len()
                            && handed.iter().all(|h| fields.iter().any(|f| fits(h, f)))
                    });
                let member_takes = !fills_fields
                    && symbols.alias_chain(&recv_ty).iter().any(|r| {
                        symbols
                            .methods
                            .get(&(r.clone(), method.name.clone()))
                            .is_some_and(|sig| sig.arity == effective_call_arity(args))
                    });
                let (noun, components) = match symbols
                    .product_fields
                    .get(&method.name)
                    .filter(|fields| fields.len() >= 2 && !member_takes)
                {
                    Some(fields) => ("field", Some(fields.clone())),
                    None => (
                        "component",
                        symbols.ctor_components.get(&method.name).cloned(),
                    ),
                };
                if is_product_rebuild(&recv_ty, &method.name, args, symbols) {
                    check_product_rebuild(&method.name, args, symbols, *span, errors);
                } else if let Some(field_types) = components {
                    let mut ctor_args: Vec<&Expr> = vec![receiver.as_ref()];
                    match args.as_slice() {
                        [Expr::ProductValue { fields, .. }] => ctor_args.extend(fields.iter()),
                        _ => ctor_args.extend(args.iter()),
                    }
                    check_product_construction_types(
                        &method.name,
                        noun,
                        &field_types,
                        &ctor_args,
                        symbols,
                        *span,
                        errors,
                    );
                }
            }
        }
        Expr::Match {
            scrutinee,
            arms,
            span,
        } => {
            check_expr(scrutinee, scope, symbols, errors);
            // An elided arm type survives `propagate_elided_arm_types`
            // only when the dispatch is not in return position — there
            // is no context type to fill it with, so the arm must spell
            // its own.
            if let Some(arm) = arms
                .iter()
                .find(|a| crate::ast::is_elided_return_ty(&a.return_ty))
            {
                errors.push(CanonError::CheckError {
                    message: "a dispatch outside return position spells its arm types \
                              (`* Pattern => Type { … }`): there is no context type to elide \
                              into"
                        .to_string(),
                    span: arm.span,
                });
            }
            for arm in arms {
                if let (TypeExpr::Named { name, .. }, Some(last)) =
                    (&arm.return_ty, arm.body.exprs.last())
                {
                    check_branch_value("arm", name, last, symbols, errors);
                    check_held(last, &arm.return_ty, symbols, errors);
                }
            }
            let scrutinee_ty = expr_type_name_in_scope(scrutinee, symbols);
            let generic_scope: HashSet<String> = HashSet::new();
            // Literal-pattern dispatch (`* ("/notes") -> …` on a String
            // scrutinee, `* (404) -> …` on an Int) has its own rules —
            // mandatory trailing catch-all, canonical literal order,
            // no duplicates — and skips the union-variant machinery.
            if arms.iter().any(|a| !a.literals.is_empty()) {
                check_literal_dispatch(arms, &scrutinee_ty, scope, symbols, errors, *span);
                return;
            }
            // Binding dispatch: a single no-literal arm whose pattern
            // names the scrutinee's own type (never one of its
            // variants) binds the scrutinee under that name for the arm
            // body — the one way to use a computed value twice (the
            // language spec § Binding Dispatch). Works on any scrutinee
            // type, unions included (`map -> ( * Map => R { … } )`);
            // a single *variant* arm falls through to the union
            // machinery and fails its exhaustiveness rule.
            if let [arm] = arms.as_slice() {
                if let TypeExpr::Named {
                    name: pattern_name,
                    span: pspan,
                    ..
                } = &arm.param_ty
                {
                    if arm.literals.is_empty()
                        && !symbols.variant_of.contains_key(pattern_name.as_str())
                    {
                        let generic_scope: HashSet<String> = HashSet::new();
                        check_type_expr(&arm.param_ty, symbols, &generic_scope, errors);
                        check_type_expr(&arm.return_ty, symbols, &generic_scope, errors);
                        let scrut_known = !scrutinee_ty.is_empty() && scrutinee_ty != "<unknown>";
                        if scrut_known
                            && *pattern_name != scrutinee_ty
                            && symbols.resolve_alias(pattern_name.as_str())
                                != symbols.resolve_alias(&scrutinee_ty)
                        {
                            errors.push(CanonError::CheckError {
                                message: format!(
                                    "a single-arm dispatch binds the scrutinee, so its arm \
                                     must name the scrutinee's type `{}`, found `{}`",
                                    scrutinee_ty, pattern_name
                                ),
                                span: *pspan,
                            });
                        }
                        let mut inner_scope = ExprScope {
                            names: scope.names.clone(),
                            repeated: scope.repeated.clone(),
                        };
                        inner_scope.names.push(pattern_name.clone());
                        if scrut_known {
                            inner_scope.names.push(scrutinee_ty.clone());
                            let base = symbols.resolve_alias(&scrutinee_ty);
                            if base != scrutinee_ty {
                                inner_scope.names.push(base.to_string());
                            }
                        }
                        for expr in &arm.body.exprs {
                            check_expr(expr, &inner_scope, symbols, errors);
                        }
                        return;
                    }
                }
            }
            for arm in arms {
                // Validate param_ty and return_ty as type expressions
                check_type_expr(&arm.param_ty, symbols, &generic_scope, errors);
                check_type_expr(&arm.return_ty, symbols, &generic_scope, errors);
                // Verify the variant belongs to the scrutinee's type.
                //
                // The scrutinee may be a newtype wrapper around a union
                // (e.g. `MessageContent = Option<Content>`). We resolve
                // through the alias chain so dispatching
                // `MessageContent.(None, Some)` matches `Option`'s
                // variants. See `aliases` in `collect_symbols` for how the
                // chain is built.
                //
                // This must fire even when the arm's pattern isn't a variant
                // of *any* union (an arbitrary type name like `Int`) —
                // otherwise such an arm silently skips membership,
                // exhaustiveness, and ordering checks alike, letting a
                // dispatch that matches nothing compile and drop its arms at
                // runtime.
                if let TypeExpr::Named {
                    name: variant_name,
                    span: vspan,
                    ..
                } = &arm.param_ty
                {
                    if !scrutinee_ty.is_empty() && scrutinee_ty != "<unknown>" {
                        if let Some(union_name) = resolve_dispatch_union(&scrutinee_ty, symbols) {
                            let matched = is_member(symbols, variant_name, union_name);
                            if !matched {
                                errors.push(CanonError::CheckError {
                                    message: format!(
                                        "pattern `{}` is not a variant of `{}`",
                                        variant_name, union_name
                                    ),
                                    span: *vspan,
                                });
                            }
                        } else if let Some(root) = scalar_primitive_root(symbols, &scrutinee_ty) {
                            // The scrutinee isn't a union at all, so it has no
                            // variants for an arm to name. Without this the
                            // membership check simply never ran and every arm
                            // was accepted — `Bool`'s `* False` / `* True`
                            // against a `String` compiled to invalid wasm.
                            // Only a scalar-rooted scrutinee fires: generics
                            // and unresolved names keep the benefit of the
                            // doubt.
                            errors.push(CanonError::CheckError {
                                message: format!(
                                    "dispatching on `{}`, which is a `{}`: only a union has \
                                     variants to match, and a literal dispatch spells its \
                                     patterns as literals",
                                    scrutinee_ty, root
                                ),
                                span: *vspan,
                            });
                        } else {
                            // `Unit` and a product have no variants either.
                            let root = symbols.resolve_alias(&scrutinee_ty);
                            if root == "Unit" || symbols.product_fields.contains_key(root) {
                                errors.push(CanonError::CheckError {
                                    message: format!(
                                        "dispatching on `{}`, which is not a union: it has no \
                                         variants to match",
                                        scrutinee_ty
                                    ),
                                    span: *vspan,
                                });
                            }
                        }
                    }
                }
                // Build inner scope: generic type args become accessible by their type name
                let mut inner_scope = ExprScope {
                    names: scope.names.clone(),
                    repeated: scope.repeated.clone(),
                };
                if let TypeExpr::Named {
                    name: variant_name,
                    generics,
                    ..
                } = &arm.param_ty
                {
                    for g in generics {
                        push_param_names(g, &mut inner_scope.names);
                    }
                    // If the variant itself has a TypeDef (e.g. Branch = Left * Right * Value),
                    // the matched value is accessible under the variant name.
                    if symbols.knows_type(variant_name)
                        && symbols.variant_of.contains_key(variant_name.as_str())
                    {
                        inner_scope.names.push(variant_name.clone());
                    }
                }
                for expr in &arm.body.exprs {
                    check_expr(expr, &inner_scope, symbols, errors);
                }
            }
            if arms.is_empty() {
                errors.push(CanonError::CheckError {
                    message: "dispatch expression must have at least one arm".to_string(),
                    span: *span,
                });
            }
            check_union_dispatch_shape(arms, &scrutinee_ty, symbols, errors);
        }
        Expr::Try { inner, .. } => {
            check_expr(inner, scope, symbols, errors);
        }
        Expr::ProductValue { fields, .. } => {
            for f in fields {
                check_expr(f, scope, symbols, errors);
            }
        }
        Expr::FieldAccess {
            receiver,
            field,
            span,
        } => {
            // Positional access into a repetition parameter: `Int.1`
            // reads the first component of an `Int^2` input. Valid only
            // against a repeated parameter in scope, with a 1-based
            // index within its count. The receiver is the parameter
            // *name*, not a value expression, so it skips the ordinary
            // receiver check (a bare repeated name is otherwise an
            // error).
            if let Ok(idx) = field.name.parse::<u64>() {
                if let Expr::Ident(recv_ident) = receiver.as_ref() {
                    if let Some(&count) = scope.repeated.get(&recv_ident.name) {
                        if idx < 1 || idx > count {
                            errors.push(CanonError::CheckError {
                                message: format!(
                                    "positional access `.{idx}` is out of range: `{}^{count}` \
                                     has components `.1` … `.{count}`",
                                    recv_ident.name
                                ),
                                span: *span,
                            });
                        }
                        return;
                    }
                }
                // A value of a repetition type (`Rgb = Channel^3`) reads
                // its components the same way.
                check_expr(receiver, scope, symbols, errors);
                let recv_ty = expr_type_name_in_scope(receiver, symbols);
                if let Some((elem, count)) = repetition_of(&recv_ty, symbols) {
                    if idx < 1 || idx > count {
                        errors.push(CanonError::CheckError {
                            message: format!(
                                "positional access `.{idx}` is out of range: `{recv_ty}` is \
                                 `{elem}^{count}`, components `.1` … `.{count}`"
                            ),
                            span: *span,
                        });
                    }
                    return;
                }
                errors.push(CanonError::CheckError {
                    message: format!(
                        "positional access `.{}` applies only to repetition parameters \
                         (`T^N` inputs)",
                        field.name
                    ),
                    span: *span,
                });
                return;
            }
            check_expr(receiver, scope, symbols, errors);
            let recv_ty = expr_type_name_in_scope(receiver, symbols);
            let recv_ty_for_lookup: String = match receiver.as_ref() {
                Expr::Ident(ident)
                    if symbols.standalone_types.contains(&ident.name)
                        && symbols.variant_of.contains_key(&ident.name) =>
                {
                    ident.name.clone()
                }
                _ => recv_ty.clone(),
            };
            if recv_ty == "<unknown>" {
                return;
            }
            if field.name == recv_ty_for_lookup {
                errors.push(CanonError::CheckError {
                    message: format!("the value already is a `{0}`: drop `.{0}`", field.name),
                    span: *span,
                });
                return;
            }
            // Case 1: product field access. A typedef registers fields via
            // two shapes:
            //   * `T = A * B * ...`  — each named component is a field.
            //   * `T = U`            — newtype with one field named `U`
            //     (see the language spec § "Newtypes Are 1-Component Products").
            let is_product = symbols.product_fields.contains_key(&recv_ty_for_lookup);
            if let Some(fields) = symbols.product_fields.get(&recv_ty_for_lookup) {
                if fields.iter().any(|f| f == &field.name) {
                    return; // valid product field
                }
            }
            // Case 2: a newtype unwraps to any type on its alias chain
            // (`Cleared.String` with `Cleared = Todos = String`).
            let mut held = symbols.aliases.get(&recv_ty_for_lookup);
            for _ in 0..20 {
                match held {
                    Some(name) if *name == field.name => return,
                    Some(name) => held = symbols.aliases.get(name),
                    None => break,
                }
            }
            // `Query.Shown` with a constructor `Query => Shown` is a call.
            if method_known_via_aliases(&recv_ty_for_lookup, &field.name, 0, symbols) {
                errors.push(CanonError::CheckError {
                    message: format!(
                        "type `{recv_ty_for_lookup}` has no field `{0}`: `-> {0}` constructs one",
                        field.name
                    ),
                    span: *span,
                });
                return;
            }
            // No known field. If the receiver is
            // a product (or newtype), be specific about it being a missing
            // field; otherwise use the generic message.
            if is_product {
                errors.push(CanonError::CheckError {
                    message: format!(
                        "type `{}` has no field `{}`",
                        recv_ty_for_lookup, field.name
                    ),
                    span: *span,
                });
            } else {
                errors.push(CanonError::CheckError {
                    message: format!(
                        "field access `.{}` on `{}`: not a product field",
                        field.name, recv_ty_for_lookup
                    ),
                    span: *span,
                });
            }
        }
        Expr::Lambda {
            params,
            return_ty,
            body,
            ..
        } => {
            let generic_scope: HashSet<String> = HashSet::new();
            check_type_expr(return_ty, symbols, &generic_scope, errors);
            for param in params {
                check_type_expr(&param.ty, symbols, &generic_scope, errors);
                if let TypeExpr::Repeat { span, .. } = &param.ty {
                    errors.push(CanonError::CheckError {
                        message: "repetition inputs (`T^N`) are supported in top-level \
                                  constructors, not lambdas"
                            .to_string(),
                        span: *span,
                    });
                }
            }
            let mut inner_scope = ExprScope {
                names: scope.names.clone(),
                repeated: scope.repeated.clone(),
            };
            for param in params {
                push_param_names(&param.ty, &mut inner_scope.names);
            }
            for expr in &body.exprs {
                check_expr(expr, &inner_scope, symbols, errors);
            }
            if let (TypeExpr::Named { name, .. }, Some(last)) = (return_ty, body.exprs.last()) {
                check_branch_value("lambda", name, last, symbols, errors);
                check_held(last, return_ty, symbols, errors);
            }
        }
        // Await nodes are inserted by the checker itself and are
        // never produced by the parser. Nothing to validate structurally.
        Expr::Await { inner, .. } => {
            check_expr(inner, scope, symbols, errors);
        }
    }
}

/// `parallel` and `race` start both sides before they wait, so each is the
/// call of a binding that gives a `Future`, and what the two give is read
/// back as one type.
fn check_combined(
    name: &str,
    sides: [&Expr; 2],
    symbols: &SymbolTable,
    errors: &mut Vec<CanonError>,
) {
    let name = name.to_lowercase();
    let given = sides.map(|side| {
        let (called, taken) = match side {
            Expr::MethodCall { method, args, .. } => (method, 1 + effective_call_arity(args)),
            Expr::Constructor { name, args, .. } => (name, effective_call_arity(args)),
            _ => return None,
        };
        (symbols.futures.get(&called.name) == Some(&taken))
            .then(|| (&called.name, symbols.resolve_alias(&called.name)))
    });
    for (side, given) in sides.iter().zip(given) {
        let message = match given {
            None => format!(
                "`{name}` runs two calls of bindings that give a `Future`, as `MonotonicClock -> \
                 Slept(1)` does: this is not one"
            ),
            Some((_, "String" | "Unit")) => continue,
            Some((_, "Float" | "Int")) if name == "parallel" => continue,
            Some((called, _)) => format!("`{name}` can't give back a `{called}` yet"),
        };
        errors.push(CanonError::CheckError {
            message,
            span: side.span(),
        });
    }
    if let [Some((first, a)), Some((second, b))] = given {
        if a != b {
            errors.push(CanonError::CheckError {
                message: format!(
                    "`{name}` runs a `{first}` beside a `{second}`: they must be of one type"
                ),
                span: sides[1].span(),
            });
        }
    }
}

/// A bare case and its union (`O()`, with `O = Unit`), when the constructor
/// `name` takes the case alone.
fn case_of<'a>(
    value: &'a Expr,
    name: &str,
    symbols: &'a SymbolTable,
) -> Option<(&'a String, &'a String)> {
    let Expr::Constructor {
        name: case, args, ..
    } = value
    else {
        return None;
    };
    let member = |of: &str| {
        symbols
            .member_arities
            .contains_key(&(of.into(), name.into()))
    };
    if !args.is_empty() || symbols.resolve_alias(&case.name) != "Unit" || !member(&case.name) {
        return None;
    }
    let union = symbols.variant_of.get(&case.name)?;
    (!member(union)).then_some((&case.name, union))
}

/// Whether `value` is a union's, and `name` another union that can't
/// take it: one that neither holds it nor takes the variant it builds
/// (`O() -> Winner`, with `O` in `Mark` too, or `None() -> Winner` with a
/// constructor `None => Winner`).
fn other_union(value: &Expr, name: &str, symbols: &SymbolTable) -> bool {
    let found = expr_type_name_in_scope(value, symbols);
    let (from, to) = (symbols.resolve_alias(&found), symbols.resolve_alias(name));
    let union = |name: &str| symbols.union_members.contains_key(name);
    from != to
        && union(from)
        && union(to)
        && !injects_into(&found, to, symbols)
        && !injects_into(built_by(value), to, symbols)
        && !case_taken(value, from, name, symbols)
}

/// The type a construction names, or nothing.
fn built_by(value: &Expr) -> &str {
    match value {
        Expr::Constructor { name, .. } | Expr::MethodCall { method: name, .. } => &name.name,
        _ => "",
    }
}

/// Whether `value`, a case of a prelude type, is taken by a constructor
/// of `name`: `None() -> Winner` with `None => Winner`.
fn case_taken(value: &Expr, from: &str, name: &str, symbols: &SymbolTable) -> bool {
    is_primitive_type_name(from) && member_takes(built_by(value), name, symbols)
}

/// A dispatch arm's or a lambda's value takes its declared
/// representation: a `String` where an `Int` is declared is no newtype of
/// it, and the wrong values would be left on the stack.
fn check_branch_value(
    what: &str,
    name: &str,
    last: &Expr,
    symbols: &SymbolTable,
    errors: &mut Vec<CanonError>,
) {
    let found = expr_type_name_in_scope(last, symbols);
    // A `Unit` leaves nothing where a value is due: an arm of a `Run`
    // ends `Ok()`, as the body would. Nor does a value end a `Unit`.
    let unit = |name: &str| symbols.resolve_alias(name) == "Unit";
    let given = symbols.resolve_alias(&found);
    let valued = given != "Never" && is_primitive_type_name(given);
    if valued && unit(&found) != unit(name) {
        errors.push(CanonError::CheckError {
            message: format!(
                "this {what} is a `{name}`, but its value is a `{found}`{}",
                if name == "Run" {
                    ": a program ends `Ok()`"
                } else {
                    ""
                }
            ),
            span: last.span(),
        });
    }
    // `O()` is a value of the first union that has an `O`.
    let (name, found) = (symbols.given_by(name), symbols.given_by(&found).to_string());
    let written = match last {
        Expr::Constructor { name, args, .. } if args.is_empty() => Some(&name.name),
        _ => None,
    };
    let declared = symbols.resolve_alias(name);
    match written {
        Some(case) if is_member(symbols, case, declared) && given != declared => {
            if symbols.union_members.contains_key(given) {
                errors.push(CanonError::CheckError {
                    message: format!(
                        "this {what} is a `{name}`, but its value is a `{found}`: write \
                         `{case}() -> {name}`"
                    ),
                    span: last.span(),
                });
            }
        }
        _ if other_union(last, name, symbols) => errors.push(CanonError::CheckError {
            message: format!("this {what} is a `{name}`, but its value is a `{found}`"),
            span: last.span(),
        }),
        _ => {}
    }
    // Nor does a value of one representation stand for another: it would
    // leave a string or a list where a number or a cell is due.
    let held = |name: &str| is_primitive_type_name(name) && !matches!(name, "Never" | "Unit");
    let spelt = |name: &str, root: &str| match name == root {
        true => format!("a `{name}`"),
        false => format!("a `{name}`, a `{root}`"),
    };
    if held(declared) && held(given) && declared != given {
        errors.push(CanonError::CheckError {
            message: format!(
                "this {what} is {}, but its value is {}",
                spelt(name, declared),
                spelt(&found, given)
            ),
            span: last.span(),
        });
    }
}

/// The element type a list-typed expression carries, when its syntax
/// says: a `List(…)` literal's first element, a `List((T) => U {…})` lambda's return
/// type, the receiver of a transform that keeps the element type, or a
/// named list (`Todos = List<Todo>`) reached through the alias chain.
/// `None` when the checker cannot tell — every check built on it stays
/// silent then.
fn list_elem_type(expr: &Expr, symbols: &SymbolTable) -> Option<String> {
    match expr {
        Expr::Constructor { name, args, .. } if name.name == "List" => {
            let first = flatten_product_args(args).first()?;
            let ty = expr_type_name_in_scope(first, symbols);
            (ty != "<unknown>").then_some(ty)
        }
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } if !symbols.methods.keys().any(|(_, m)| m == &method.name) => {
            match crate::ast::builtin_method_alias(&method.name).unwrap_or(&method.name) {
                "map" | "List" => match args.first() {
                    Some(Expr::Lambda {
                        return_ty: TypeExpr::Named { name, .. },
                        ..
                    }) => Some(name.clone()),
                    _ => None,
                },
                "take" | "skip" | "append" | "concat" | "Filter" | "Stream" => {
                    list_elem_type(receiver, symbols)
                }
                "unfold" => {
                    let seed = expr_type_name_in_scope(receiver, symbols);
                    unfold_step(args.first()?, &seed, symbols).map(|(chunk, _)| chunk)
                }
                _ => named_list_elem(&expr_type_name_in_scope(expr, symbols), symbols),
            }
        }
        other => named_list_elem(&expr_type_name_in_scope(other, symbols), symbols),
    }
}

/// The `(chunk, seed)` field types of an `Unfolded` lambda's step —
/// the product its `Option<Step>` return carries, whose one field
/// names the seed's type `recv_ty` (a `String` seed is told from a
/// `String` chunk by its newtype) and whose other, `String`-rooted
/// field is the chunk. `None` for any other shape.
fn unfold_step(lambda: &Expr, recv_ty: &str, symbols: &SymbolTable) -> Option<(String, String)> {
    let Expr::Lambda {
        return_ty:
            TypeExpr::Named {
                name: option,
                generics,
                ..
            },
        ..
    } = lambda
    else {
        return None;
    };
    let [TypeExpr::Named { name: step, .. }] = generics.as_slice() else {
        return None;
    };
    if option != "Option" {
        return None;
    }
    let fields = product_fields_of(step, symbols)?.1;
    let [a, b] = fields.as_slice() else {
        return None;
    };
    let is_string = |f: &str| symbols.resolve_alias(f) == "String";
    let is_seed = |f: &str| widens_to(f, recv_ty, symbols);
    match (is_seed(a), is_seed(b)) {
        (true, false) if is_string(b) => Some((b.clone(), a.clone())),
        (false, true) if is_string(a) => Some((a.clone(), b.clone())),
        _ => None,
    }
}

/// The element type behind a list newtype, through its alias chain.
fn named_list_elem(name: &str, symbols: &SymbolTable) -> Option<String> {
    let mut current = name;
    for _ in 0..20 {
        if let Some(elem) = symbols.elem_of.get(current) {
            return Some(elem.clone());
        }
        current = symbols.aliases.get(current)?;
    }
    None
}

/// A call's arguments with a lone product flattened to its components.
fn flatten_product_args(args: &[Expr]) -> &[Expr] {
    match args {
        [Expr::ProductValue { fields, .. }] => fields,
        other => other,
    }
}

/// Every element of a `List(…)` literal shares one type: the slots all
/// have the same 8-byte layout, so a mixed list builds and then reads
/// one element's bytes as another's shape.
fn check_list_literal_elements(
    args: &[Expr],
    symbols: &SymbolTable,
    span: Span,
    errors: &mut Vec<CanonError>,
) {
    let types: Vec<String> = flatten_product_args(args)
        .iter()
        .map(|e| expr_type_name_in_scope(e, symbols))
        .filter(|t| t != "<unknown>")
        .collect();
    let Some(first) = types.first() else {
        return;
    };
    if let Some(other) = types.iter().find(|t| !widens_to(t, first, symbols)) {
        errors.push(CanonError::CheckError {
            message: format!("list elements must share one type: `{first}` and `{other}`"),
            span,
        });
    }
}

/// A lambda handed to the prelude's list vocabulary (`list -> Filter(…)`,
/// `list -> List(…)`) takes one element at a time: its input is the
/// list's element type. Answers whether it reported.
fn check_lambda_element(
    receiver: &Expr,
    recv_ty: &str,
    method: &str,
    args: &[Expr],
    symbols: &SymbolTable,
    span: Span,
    errors: &mut Vec<CanonError>,
) -> bool {
    let stem = method.split('<').next().unwrap_or(method);
    let ([Expr::Lambda { params, .. }], "Filter" | "List") = (args, stem) else {
        return false;
    };
    if symbols.resolve_alias(recv_ty) != "List" && !recv_ty.starts_with("List<") {
        return false;
    }
    let ([param], Some(elem)) = (params.as_slice(), list_elem_type(receiver, symbols)) else {
        return false;
    };
    let TypeExpr::Named { name, .. } = &param.ty else {
        return false;
    };
    let wrong = !widens_to(name, &elem, symbols);
    if wrong {
        errors.push(CanonError::CheckError {
            message: format!(
                "`{stem}` on `List<{elem}>` hands the lambda each element as `{elem}`, not `{name}`"
            ),
            span,
        });
    }
    wrong
}

/// Type-check the argument of a builtin against what the receiver's
/// primitive makes it take. Codegen compiles an argument in the shape
/// its own type has and the builtin consumes it in the shape it expects,
/// so a mismatch is invalid wasm at best (`1 -> Sum("x")`) and a silently
/// dropped operand at worst (`"hi" -> Joined(3)`). A user or stdlib
/// declaration of the same name owns the call and is typed by method
/// lookup; an argument whose type the checker cannot name is let
/// through.
fn check_builtin_args(
    receiver: &Expr,
    recv_ty: &str,
    method: &str,
    args: &[Expr],
    symbols: &SymbolTable,
    span: Span,
    errors: &mut Vec<CanonError>,
) {
    if symbols.methods.keys().any(|(_, m)| m == method) {
        return;
    }
    let canonical = crate::ast::builtin_method_alias(method).unwrap_or(method);
    let root = symbols.resolve_alias(recv_ty);
    let args = flatten_product_args(args);
    let expect = |arg: &Expr, wanted: &str, errors: &mut Vec<CanonError>| {
        let got = expr_type_name_in_scope(arg, symbols);
        if got != "<unknown>" && !widens_to(&got, wanted, symbols) {
            errors.push(CanonError::CheckError {
                message: format!("`{method}` on `{recv_ty}` takes `{wanted}`, not `{got}`"),
                span,
            });
        }
    };
    match (root, canonical, args) {
        ("Int" | "Float", "add" | "sub" | "mul" | "div" | "rem" | "eq" | "lt", [a])
        | ("Int", "bitAnd" | "bitOr" | "bitXor" | "shl" | "shr", [a]) => expect(a, root, errors),
        ("String", "concat" | "eq" | "lt", [a]) => expect(a, "String", errors),
        ("String", "byteAt", [a])
        | ("List", "take" | "skip" | "get", [a])
        | ("Stream", "take", [a]) => expect(a, "Int", errors),
        ("List", "Stream", []) => {
            if let Some(elem) = list_elem_type(receiver, symbols) {
                if symbols.resolve_alias(&elem) != "String" {
                    errors.push(CanonError::CheckError {
                        message: format!(
                            "`{method}` on `List<{elem}>`: a stream carries `String` chunks, so only a `List<String>` streams"
                        ),
                        span,
                    });
                }
            }
        }
        ("List", "append", [a]) => {
            if let Some(elem) = list_elem_type(receiver, symbols) {
                let got = expr_type_name_in_scope(a, symbols);
                if got != "<unknown>" && !widens_to(&got, &elem, symbols) {
                    errors.push(CanonError::CheckError {
                        message: format!(
                            "`{method}` on `List<{elem}>` takes `{elem}`, not `{got}`"
                        ),
                        span,
                    });
                }
            }
        }
        ("List", "concat", [a]) => {
            let got = expr_type_name_in_scope(a, symbols);
            if got != "<unknown>" && symbols.resolve_alias(&got) != "List" {
                errors.push(CanonError::CheckError {
                    message: format!("`{method}` on `{recv_ty}` takes `List`, not `{got}`"),
                    span,
                });
            } else if let (Some(mine), Some(theirs)) = (
                list_elem_type(receiver, symbols),
                list_elem_type(a, symbols),
            ) {
                if !widens_to(&mine, &theirs, symbols) {
                    errors.push(CanonError::CheckError {
                        message: format!(
                            "`{method}` on `List<{mine}>` takes a `List<{mine}>`, not `List<{theirs}>`"
                        ),
                        span,
                    });
                }
            }
        }
        ("List", "map", _) => {
            errors.push(CanonError::CheckError {
                message: format!(
                    "a list maps by constructing the new list from it: `list -> List((T) => U {{ … }})`, \
                     not `{method}`"
                ),
                span,
            });
        }
        (
            "Stream",
            "map",
            [Expr::Lambda {
                params, return_ty, ..
            }],
        ) => {
            if let (Some(elem), [param]) = (list_elem_type(receiver, symbols), params.as_slice()) {
                if let TypeExpr::Named { name, .. } = &param.ty {
                    if !widens_to(name, &elem, symbols) {
                        errors.push(CanonError::CheckError {
                            message: format!(
                                "`{method}` on `{root}<{elem}>` binds each element as `{elem}`, not `{name}`"
                            ),
                            span,
                        });
                    }
                }
            }
            if root == "Stream" {
                if let TypeExpr::Named { name, .. } = return_ty {
                    if symbols.resolve_alias(name) != "String" {
                        errors.push(CanonError::CheckError {
                            message: format!(
                                "`{method}` on a stream yields `String` chunks; the lambda returns `{name}`"
                            ),
                            span,
                        });
                    }
                }
            }
        }
        (
            _,
            "unfold",
            [lambda @ Expr::Lambda {
                params, return_ty, ..
            }],
        ) => {
            // The lambda steps the seed: its parameter is the receiver's
            // type and it answers `Option<Step>`, `Step` a product of a
            // `String` chunk and the next seed.
            if let [param] = params.as_slice() {
                if let TypeExpr::Named { name, .. } = &param.ty {
                    if !widens_to(name, recv_ty, symbols) {
                        errors.push(CanonError::CheckError {
                            message: format!(
                                "`{method}` on `{recv_ty}` binds the seed as `{recv_ty}`, not `{name}`"
                            ),
                            span,
                        });
                    }
                }
            }
            if unfold_step(lambda, recv_ty, symbols).is_none() {
                errors.push(CanonError::CheckError {
                    message: format!(
                        "`{method}` on `{recv_ty}` takes a lambda answering `Option<Step>`, `Step` a product of a `String` chunk and the next `{recv_ty}` (told apart by their newtypes); it answers `{}`",
                        match return_ty {
                            TypeExpr::Named { name, generics, .. } => match generics.first() {
                                Some(TypeExpr::Named { name: inner, .. }) => {
                                    format!("{name}<{inner}>")
                                }
                                _ => name.clone(),
                            },
                            _ => "<unknown>".to_string(),
                        }
                    ),
                    span,
                });
            }
        }
        ("List" | "Stream", "fold", [a, b]) => {
            let (lambda, init) = match (a, b) {
                (l @ Expr::Lambda { .. }, i) | (i, l @ Expr::Lambda { .. }) => (l, i),
                _ => return,
            };
            let Expr::Lambda {
                params, return_ty, ..
            } = lambda
            else {
                return;
            };
            let TypeExpr::Named { name: acc, .. } = return_ty else {
                return;
            };
            expect(init, acc, errors);
            let [param] = params.as_slice() else {
                return;
            };
            let TypeExpr::Product { fields, .. } = &param.ty else {
                errors.push(CanonError::CheckError {
                    message: format!(
                        "`{method}` takes a lambda over the accumulator and one element: `({acc} * T) => {acc} {{ … }}`"
                    ),
                    span,
                });
                return;
            };
            let names: Vec<&str> = fields.iter().filter_map(|f| f.simple_name()).collect();
            let Some(elem) = list_elem_type(receiver, symbols) else {
                return;
            };
            let binds_elem = names
                .iter()
                .any(|n| *n != acc.as_str() && widens_to(n, &elem, symbols));
            if names.len() == 2 && !binds_elem {
                errors.push(CanonError::CheckError {
                    message: format!(
                        "`{method}` on `{root}<{elem}>` binds each element as `{elem}`: the lambda takes `({} * {})`",
                        names[0], names[1]
                    ),
                    span,
                });
            }
        }
        _ => {}
    }
}

/// The element type and count behind a repetition type, through the
/// receiver's alias chain (`Pixel = Rgb`, `Rgb = Channel^3`).
/// Building a repetition type (`Rgb = Channel^3`) takes exactly its
/// count of values, each of the element's representation: `2 ->
/// Rgb(5 * 8)` fills three `Channel`s, an `Rgb` piped into it fills none.
fn check_repetition_values(
    name: &str,
    handed: &[String],
    symbols: &SymbolTable,
    span: crate::error::Span,
    errors: &mut Vec<CanonError>,
) {
    let Some((elem, count)) = repetition_of(name, symbols) else {
        return;
    };
    if handed.len() as u64 == 1
        && handed[0] != "<unknown>"
        && repetition_of(&handed[0], symbols).is_some()
    {
        return; // a relabel of a repetition value
    }
    let root = |ty: &str| repr_root(ty, symbols);
    let want = root(&elem);
    let wrong = handed
        .iter()
        .find(|t| t.as_str() != "<unknown>" && root(t) != want);
    if handed.len() as u64 != count || wrong.is_some() {
        errors.push(CanonError::CheckError {
            message: format!(
                "`{name}` is `{elem}^{count}`: it takes {count} `{elem}` values, handed `{}`",
                handed.join(" * ")
            ),
            span,
        });
    }
}

/// The representation a value of `ty` has: its primitive, or the type its
/// aliases end at.
fn repr_root(ty: &str, symbols: &SymbolTable) -> String {
    scalar_primitive_root(symbols, ty)
        .unwrap_or_else(|| symbols.resolve_alias(ty))
        .to_string()
}

fn repetition_of(name: &str, symbols: &SymbolTable) -> Option<(String, u64)> {
    let mut current = name;
    for _ in 0..20 {
        if let Some((elem, count)) = symbols.repetitions.get(current) {
            return Some((elem.clone(), *count));
        }
        current = symbols.aliases.get(current)?;
    }
    None
}

/// The product a construction of `name` builds and the fields it has to
/// supply: `name` itself, or — for a newtype of a product (`Parsed =
/// Todo`, itself a one-field entry in `product_fields`) — the product it
/// aliases, so a lone argument can't slip through the wrapper. A name
/// with a constructor family of its own is a call, not a construction,
/// and the family's arity is checked by method lookup instead.
fn product_fields_of(name: &str, symbols: &SymbolTable) -> Option<(String, Vec<String>)> {
    let mut current = name;
    for _ in 0..20 {
        if let Some(fields) = symbols.product_fields.get(current) {
            if fields.len() >= 2 {
                return Some((current.to_string(), fields.clone()));
            }
        }
        if symbols
            .methods
            .keys()
            .any(|(r, m)| m == current || (r == current && m == "Self"))
        {
            return None;
        }
        current = symbols.aliases.get(current)?;
    }
    None
}

/// What a non-scalar type holds, for a scalar that cannot be relabelled
/// into it: a union's tagged pointer or a container. (A relabel into a
/// `Unit`-rooted type drops the value, which codegen does.)
fn non_scalar_kind(symbols: &SymbolTable, name: &str) -> Option<&'static str> {
    // The builtin containers and their variants build from anything
    // (`List(1)`, `Some(x)`); only a declared name relabels.
    if !symbols.standalone_types.contains(name) {
        return None;
    }
    let root = symbols.resolve_alias(name);
    if symbols.union_members.contains_key(root) {
        Some("a union")
    } else if root == "List" {
        Some("a `List`")
    } else if root == "Stream" {
        Some("a `Stream`")
    } else if symbols.variant_of.contains_key(root) && !symbols.standalone_types.contains(root) {
        Some("a payload-less variant")
    } else {
        None
    }
}

/// A member with a repetition among its inputs (`String^2 => Gt`,
/// `Steps * Limbs^2 => Halves`) binds the repetition positionally, so the
/// by-type construction check skips it. What it can still hold to: the
/// handed values — the receiver, then the arguments — have the slots'
/// representations, one for one. `"b" -> Gt(1)` hands an `Int` where a
/// `String` is read.
fn check_repeated_inputs(
    recv_ty: &str,
    method: &str,
    args: &[Expr],
    symbols: &SymbolTable,
    span: crate::error::Span,
    errors: &mut Vec<CanonError>,
) {
    let mut current = recv_ty;
    let mut found = None;
    for _ in 0..20 {
        if let Some(slots) = symbols
            .repeated_inputs
            .get(&(current.to_string(), method.to_string()))
        {
            found = Some(slots);
            break;
        }
        match symbols.aliases.get(current) {
            Some(next) => current = next,
            None => break,
        }
    }
    let Some(slots) = found else {
        return;
    };
    let root = |ty: &str| repr_root(ty, symbols);
    let mut handed: Vec<String> = std::iter::once(recv_ty.to_string())
        .chain(
            flatten_product_args(args)
                .iter()
                .map(|a| expr_type_name_in_scope(a, symbols)),
        )
        .collect();
    if handed.len() != slots.len() || handed.iter().any(|t| t == "<unknown>") {
        return;
    }
    let mut want: Vec<String> = slots.iter().map(|t| root(t)).collect();
    let mut got: Vec<String> = handed.iter().map(|t| root(t)).collect();
    want.sort();
    got.sort();
    if want != got {
        handed.remove(0);
        errors.push(CanonError::CheckError {
            message: format!(
                "`{method}` takes `{}`, handed `{recv_ty}` then `{}`",
                slots.join(" * "),
                handed.join(" * ")
            ),
            span,
        });
    }
}

/// A function handed a `ty` none of its declarations takes: a type would
/// relabel it.
fn not_an_input(ty: &str, function: &Ident, symbols: &SymbolTable) -> Option<CanonError> {
    let name = &function.name;
    let head = |name: &str| name.split('<').next().map(str::to_string);
    let is_message = |name: &str| {
        let mut messages = symbols.messages.keys();
        messages.any(|(_, message)| head(message) == head(name))
    };
    if ty == "<unknown>"
        || is_message(name)
        || is_message(ty)
        || !symbols.given.contains(name)
        || member_takes(ty, name, symbols)
    {
        return None;
    }
    Some(CanonError::CheckError {
        message: format!("`{name}` takes no `{ty}`"),
        span: function.span,
    })
}

/// Whether a member of `name`'s family takes a `ty` — as its own type or
/// through `ty`'s aliases (a newtype is narrower than its base, so a base
/// value does not select a newtype's member). Such a pipe is a call; one
/// no member takes relabels its argument.
fn member_takes(ty: &str, name: &str, symbols: &SymbolTable) -> bool {
    method_known_via_aliases(ty, name, 0, symbols)
        || symbols.free_funcs.contains_key(name)
        || std::iter::successors(Some(ty), |t| symbols.aliases.get(*t).map(String::as_str))
            .take(20)
            .any(|t| {
                symbols
                    .member_arities
                    .get(&(t.to_string(), name.to_string()))
                    .is_some_and(|arities| arities.contains(&0))
            })
}

/// Whether a value of type `ty` is one of `union`'s variants (through
/// its aliases) — the injection `Bad -> Parsed` for `Parsed = Bad + Good`.
fn injects_into(ty: &str, union: &str, symbols: &SymbolTable) -> bool {
    let mut current = ty;
    for _ in 0..20 {
        if is_member(symbols, current, union) {
            return true;
        }
        match symbols.aliases.get(current) {
            Some(next) => current = next,
            None => return false,
        }
    }
    false
}

/// Whether a value of type `ty` is a `target` through its newtype chain
/// (`Outer = Tables` makes an `Outer` a `Tables`, and a `Tables` an
/// `Outer`'s payload either way round).
fn widens_to(ty: &str, target: &str, symbols: &SymbolTable) -> bool {
    let chain = |from: &str| {
        let mut out = vec![from.to_string()];
        let mut current = from;
        for _ in 0..20 {
            match symbols.aliases.get(current) {
                Some(next) => {
                    current = next;
                    out.push(next.clone());
                }
                None => break,
            }
        }
        out
    };
    chain(ty).iter().any(|t| t == target) || chain(target).iter().any(|t| t == ty)
}

/// Validates that a multi-field product construction supplies exactly one
/// argument per field. Codegen's `build_product_value` (`src/codegen/wasm/compile.rs`)
/// binds each supplied value to a field by type and falls back to binding
/// any unmatched values *positionally* — a floor meant for values codegen
/// can't infer a type for at all. With too few arguments a field is left
/// unbound; with too many, the excess value either gets bound over a field
/// codegen already filled (silently discarding the correct one) or is
/// dropped. Either way the emitted wasm's stack shape no longer matches the
/// product's component layout, and wasmtime rejects it as invalid — so
/// reject the mismatched arity here, at the checker, with a clean error.
fn check_product_construction_arity(
    type_name: &str,
    field_types: &[String],
    arg_count: usize,
    span: Span,
    errors: &mut Vec<CanonError>,
) {
    if field_types.len() < 2 || arg_count == field_types.len() {
        return;
    }
    errors.push(CanonError::CheckError {
        message: format!(
            "cannot construct `{type_name}`: expected {} argument(s) (`{}`), found {arg_count}",
            field_types.len(),
            field_types.join(" * ")
        ),
        span,
    });
}

/// When the lone arg is a value-level product, flatten it: `m(A * B)` has
/// arity 2, not 1. Otherwise the arity is just `args.len()`.
fn effective_call_arity(args: &[Expr]) -> usize {
    if args.len() == 1 {
        if let Expr::ProductValue { fields, .. } = &args[0] {
            return fields.len();
        }
    }
    args.len()
}

/// Summarises a function's declared return type into:
///   - the bare name used for type-checking comparisons (`"Result"`,
///     `"Unit"`, …), and
///   - the Ok-payload name when the return is a `Result<X, Y>` or
///     `Option<X>`, so `?` can give the extracted value its proper type.
///
/// `Future<T>` is transparent here: a method declared as returning
/// `Future<Result<X, Y>>` is summarised exactly like one declared
/// `Result<X, Y>`. The auto-await rule (`auto_await::transform`) inserts
/// the implicit `Expr::Await` at use sites, so the user-visible type after
/// awaiting is the inner type. Keeping the summary in lock-step means
/// `?` and arm-pattern inference work the same way regardless of whether
/// the method is sync or async.
///
/// `Stream<T>` is **not** peeled. A function returning `Stream<T>` is
/// producing a stream value that downstream combinators (`map`, `take`,
/// `concat`, …) operate on directly.
fn peel_future(ty: &TypeExpr) -> TypeExpr {
    match ty {
        TypeExpr::Named { name, generics, .. } if name == "Future" && generics.len() == 1 => {
            generics[0].clone()
        }
        other => other.clone(),
    }
}

fn method_return_summary(ty: &TypeExpr) -> (String, Option<String>) {
    match ty {
        TypeExpr::Named { name, generics, .. } => {
            // Peel one layer of `Future<…>` only — the await is implicit so
            // the rest of the checker only ever sees the already-awaited
            // type. `Stream<…>` stays as-is (producer-side type).
            if name == "Future" && generics.len() == 1 {
                return method_return_summary(&generics[0]);
            }
            let bare = name.clone();
            let ok_ty = match name.as_str() {
                "Result" | "Option" => generics.first().and_then(|g| match g {
                    TypeExpr::Named { name, .. } => Some(name.clone()),
                    _ => None,
                }),
                _ => None,
            };
            (bare, ok_ty)
        }
        _ => ("<complex>".to_string(), None),
    }
}

/// The scalar primitive a type name erases to at the value level, walking
/// its one-level alias chain (`Greeting = String` → `"String"`). `None`
/// when the chain doesn't bottom out at one of the four scalar primitives
/// (products, unions, and generic containers all return `None`).
fn scalar_primitive_root<'a>(symbols: &'a SymbolTable, name: &'a str) -> Option<&'a str> {
    match symbols.resolve_alias(name) {
        s @ ("Int" | "Float" | "Bool" | "String") => Some(s),
        _ => None,
    }
}

/// Combined method lookup: tries the receiver type as given, then walks the
/// type-alias chain (`Path → String`, `Now → String`, …) up to the depth
/// cap, checking both `is_known_method` (built-ins) and `symbols.methods`
/// (user/extern declarations) at each step.
fn method_known_via_aliases(
    receiver_ty: &str,
    method: &str,
    arg_count: usize,
    symbols: &SymbolTable,
) -> bool {
    let mut current = receiver_ty;
    let mut depth = 0;
    loop {
        // Newtype unwrap projection reaches any ancestor type in the alias
        // chain: `Cleared = Todos = String` makes `Cleared.String` (or the
        // piped `-> String`) a valid unwrap. Newtypes are 1-component
        // products, so the projection composes the whole way down.
        if arg_count == 0 && current == method {
            return true;
        }
        if is_known_method(current, method, arg_count) {
            return true;
        }
        // Every member's arity, not the one `methods` keeps per key:
        // `Caption -> Tile("b")` is the `Caption * String` member even
        // beside `Actions * Caption * String => Tile`.
        if symbols
            .member_arities
            .get(&(current.to_string(), method.to_string()))
            .is_some_and(|arities| arities.contains(&arg_count))
        {
            return true;
        }
        if depth >= 20 {
            return false;
        }
        match symbols.aliases.get(current) {
            Some(next) => {
                current = next.as_str();
                depth += 1;
            }
            None => return false,
        }
    }
}

fn is_known_method(receiver_ty: &str, method: &str, arg_count: usize) -> bool {
    // A receiver the checker cannot type accepts nothing: what it
    // cannot see, codegen cannot lower faithfully (accepted = implemented).
    if receiver_ty == "Self" {
        return true;
    }
    // Types-only vocabulary (`Print`/`Sum`/`Joined`/…) maps to the
    // camelCase builtin; only consulted here after user/stdlib lookup
    // missed, so a same-named function still wins.
    let method = crate::ast::builtin_method_alias(method).unwrap_or(method);
    // `print` takes its stream's capability: `-> Print(Stdout)`,
    // `-> Eprint(Stderr)` (`check_expr` checks which).
    if matches!(
        (receiver_ty, method, arg_count),
        ("String" | "Int" | "Float" | "Bool", "print" | "eprint", 1)
    ) {
        return true;
    }
    // Only the base comparisons (`eq`/`lt`) are builtins; the derived
    // `ne`/`le`/`gt`/`ge` are stdlib constructor families
    // (`canon/{int,float,string}.can`) found via `symbols.methods`.
    if matches!(receiver_ty, "Int" | "Float")
        && matches!(method, "add" | "sub" | "mul" | "div" | "rem" | "eq" | "lt")
        && arg_count == 1
    {
        return true;
    }
    if receiver_ty == "Int"
        && matches!(method, "bitAnd" | "bitOr" | "bitXor" | "shl" | "shr")
        && arg_count == 1
    {
        return true;
    }
    if receiver_ty == "String"
        && matches!(
            (method, arg_count),
            ("concat", 1)
                | ("length", 0)
                | ("byteAt", 1)
                | ("substring", 2)
                | ("eq", 1)
                | ("lt", 1)
        )
    {
        return true;
    }
    if receiver_ty == "List"
        && matches!(
            (method, arg_count),
            ("length", 0)
                | ("first", 0)
                | ("get", 1)
                | ("map", 1)
                | ("fold", 2)
                | ("take", 1)
                | ("skip", 1)
                | ("append", 1)
                | ("concat", 1)
                | ("Stream", 0)
        )
    {
        return true;
    }
    if receiver_ty == "Stream"
        && matches!(
            (method, arg_count),
            ("first", 0) | ("map", 1) | ("fold", 2) | ("take", 1)
        )
    {
        return true;
    }
    // Any value seeds a stream.
    if (method, arg_count) == ("unfold", 1) {
        return true;
    }
    // NOTE: `Map` and `Set` have no builtin entries — they are pure
    // Canon (`canon/Map`, `canon/Set`: sorted recursive
    // unions), so their methods arrive through `symbols.methods` like
    // any other stdlib declaration once the module is imported.
    false
}

/// Every type `name` widens to, most specific first: itself, its
/// alias-unwrap chain, and — if it names a union variant — its parent
/// union's alias chain too. Mirrors codegen's `WasmGen::widening_chain`
/// (`src/codegen/wasm/compile.rs`), which drives the same by-type field
/// binding at construction time; kept in lockstep so the checker rejects
/// exactly the arg/field pairings codegen can't route.
fn product_widening_chain(symbols: &SymbolTable, name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut current = name.to_string();
    for _ in 0..20 {
        if !out.contains(&current) {
            out.push(current.clone());
        }
        match symbols.aliases.get(&current) {
            Some(next) => current = next.clone(),
            None => break,
        }
    }
    if let Some(parent) = symbols.variant_of.get(name) {
        let mut cur = parent.clone();
        for _ in 0..20 {
            if !out.contains(&cur) {
                out.push(cur.clone());
            }
            match symbols.aliases.get(&cur) {
                Some(next) => cur = next.clone(),
                None => break,
            }
        }
    }
    out
}

/// How well a value of type `value_ty` fits a field of type `field_ty`:
/// `2` exact (own type name, or a union member whose parent chain
/// reaches `field_ty`), `1` shared erasure base, `0` unrelated. Mirrors
/// codegen's `WasmGen::field_match_score`.
fn product_field_match_score(symbols: &SymbolTable, value_ty: &str, field_ty: &str) -> u8 {
    if value_ty == field_ty {
        return 2;
    }
    if let Some(parent) = symbols.variant_of.get(value_ty) {
        if product_widening_chain(symbols, parent)
            .iter()
            .any(|n| n == field_ty)
        {
            return 2;
        }
    }
    let value_chain = product_widening_chain(symbols, value_ty);
    let field_chain = product_widening_chain(symbols, field_ty);
    if value_chain.iter().any(|n| field_chain.contains(n)) {
        return 1;
    }
    0
}

/// Validates that a product construction's argument types admit the same
/// by-type field assignment codegen's `build_product_value` computes,
/// instead of silently falling through to its positional floor with an
/// incompatible type. That floor exists for values codegen can't infer a
/// type for at all — never for a value whose type is known and simply
/// wrong (e.g. two `Int`s constructing a `Birthday * Username` product,
/// where `Username` is `String`) — so an unfillable field here means
/// codegen would emit a value of the wrong wasm shape into that field's
/// slot, producing a component wasmtime rejects as invalid.
///
/// Skips validation whenever any argument's type can't be statically
/// named (`expr_type_name_in_scope` returns `"<unknown>"`) to avoid
/// false positives on expressions this analysis can't see through.
/// `noun` is what the parts are called in diagnostics: a product type
/// has `field`s, a constructor has input `component`s.
fn check_product_construction_types(
    type_name: &str,
    noun: &str,
    field_types: &[String],
    args: &[&Expr],
    symbols: &SymbolTable,
    span: Span,
    errors: &mut Vec<CanonError>,
) {
    if field_types.len() < 2
        || args.len() != field_types.len()
        || symbols.repetitions.contains_key(type_name)
    {
        return;
    }
    let arg_types: Vec<String> = args
        .iter()
        .map(|a| expr_type_name_in_scope(a, symbols))
        .collect();
    if arg_types.iter().any(|t| t == "<unknown>") {
        return;
    }
    // The by-type assignment, parameterised by the order arguments are
    // tried in. Running it over the written order and its reverse tells
    // us whether written order decided any binding: types alone must
    // select each field, so a divergence means two untagged values are
    // competing for fields that share an underlying type — position
    // would silently carry the meaning, which construction-by-type
    // forbids. (Codegen's positional floor survives only for values the
    // checker can't type at all; those returned `<unknown>` above.)
    // A product's fields take a sibling newtype of their base; a
    // constructor's components bind as codegen's `assign_inputs` does,
    // along one alias chain or the other, so a sibling (`Wrapped` for
    // `Attr`, both `String`) fills nothing there.
    let score = |value_ty: &str, field_ty: &str| -> u8 {
        let s = product_field_match_score(symbols, value_ty, field_ty);
        let along = || {
            symbols.alias_chain(value_ty).iter().any(|n| n == field_ty)
                || symbols.alias_chain(field_ty).iter().any(|n| n == value_ty)
        };
        if s == 1 && noun == "component" && !along() {
            0
        } else {
            s
        }
    };
    let assign = |order: &[usize]| -> Vec<Option<usize>> {
        let mut used = vec![false; arg_types.len()];
        let mut slot_val: Vec<Option<usize>> = vec![None; field_types.len()];
        for threshold in [2u8, 1u8] {
            for (si, field_ty) in field_types.iter().enumerate() {
                if slot_val[si].is_some() {
                    continue;
                }
                if let Some(&vi) = order
                    .iter()
                    .find(|&&vi| !used[vi] && score(&arg_types[vi], field_ty) == threshold)
                {
                    slot_val[si] = Some(vi);
                    used[vi] = true;
                }
            }
        }
        slot_val
    };
    let forward: Vec<usize> = (0..arg_types.len()).collect();
    let reversed: Vec<usize> = forward.iter().rev().copied().collect();
    let slot_val = assign(&forward);
    let slot_val_rev = assign(&reversed);
    let complete = slot_val.iter().all(Option::is_some) && slot_val_rev.iter().all(Option::is_some);
    if complete && slot_val != slot_val_rev {
        let contested: Vec<&str> = field_types
            .iter()
            .zip(slot_val.iter().zip(slot_val_rev.iter()))
            .filter(|(_, (a, b))| a != b)
            .map(|(f, _)| f.as_str())
            .collect();
        errors.push(CanonError::CheckError {
            message: format!(
                "cannot construct `{type_name}`: {noun}s `{}` share an underlying type, \
                 so untagged values would bind by written order; tag each value with \
                 its {noun}'s newtype ({})",
                contested.join("` and `"),
                contested
                    .iter()
                    .map(|f| format!("`{f}(…)`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            span,
        });
        return;
    }
    for (si, field_ty) in field_types.iter().enumerate() {
        if slot_val[si].is_none() {
            errors.push(CanonError::CheckError {
                message: format!(
                    "cannot construct `{type_name}`: no argument's type is compatible with {noun} `{field_ty}`"
                ),
                span,
            });
        }
    }
}

/// `scan -> Scan(prev)`: a product piped into its own type with some
/// of its fields is the product with those fields replaced, the rest
/// carried over from the receiver.
fn is_product_rebuild(recv_ty: &str, product: &str, args: &[Expr], symbols: &SymbolTable) -> bool {
    !args.is_empty()
        && recv_ty == product
        && symbols
            .product_fields
            .get(product)
            .is_some_and(|fields| fields.len() >= 2)
}

/// Each value handed to a rebuild replaces the one field its type
/// selects: exactly, or through its base when no field matches exactly.
fn check_product_rebuild(
    product: &str,
    args: &[Expr],
    symbols: &SymbolTable,
    span: Span,
    errors: &mut Vec<CanonError>,
) {
    let fields = symbols.product_fields[product].clone();
    let mut replaced: Vec<&str> = Vec::new();
    for arg in flatten_product_args(args) {
        let value_ty = expr_type_name_in_scope(arg, symbols);
        if value_ty == "<unknown>" {
            continue;
        }
        let matches = |threshold: u8| -> Vec<&str> {
            fields
                .iter()
                .filter(|f| product_field_match_score(symbols, &value_ty, f) >= threshold)
                .map(String::as_str)
                .collect()
        };
        let exact = matches(2);
        let candidates = if exact.is_empty() { matches(1) } else { exact };
        let message = match candidates.as_slice() {
            [] => format!("cannot rebuild `{product}`: `{value_ty}` is not one of its fields"),
            [field] if replaced.contains(field) => {
                format!("cannot rebuild `{product}`: `{field}` is replaced twice")
            }
            [field] => {
                replaced.push(field);
                continue;
            }
            several => format!(
                "cannot rebuild `{product}`: a `{value_ty}` could replace `{}`; tag it with the field's newtype",
                several.join("` or `")
            ),
        };
        errors.push(CanonError::CheckError { message, span });
    }
}

/// ` — did you mean \`X\`?` for the closest name `name` may have been
/// meant as, or nothing when no name is close. The vocabulary is every
/// name in scope, every builtin, and every prelude declaration — loaded
/// or not, since a misspelt reference is exactly the one that loaded
/// nothing. A name a package of canon-packages declares is not a typo:
/// the hint is the command that adds that package.
fn did_you_mean(name: &str, symbols: &SymbolTable) -> String {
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
    let in_scope = symbols
        .types
        .iter()
        .chain(symbols.free_funcs.keys())
        .chain(symbols.methods.keys().map(|(_, m)| m))
        .map(String::as_str);
    let fixed: Vec<&str> = crate::ast::builtin_pipe_vocabulary()
        .chain(crate::loader::prelude_names())
        .collect();
    in_scope
        .chain(fixed)
        .filter(|c| *c != name && c.starts_with(|ch: char| ch.is_ascii_uppercase()))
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

/// The static type name of an expression, or `"<unknown>"` when the
/// analysis can't see through it. Crate-visible for tooling: LSP
/// completion types the chain left of the cursor with the same rules
/// the checker applies at construction sites.
pub(crate) fn expr_type_name_in_scope(expr: &Expr, symbols: &SymbolTable) -> String {
    match expr {
        Expr::Ident(ident) => {
            // A bare variant *tag* — a name declared only by appearing in
            // a union — widens to that union. A variant with its own
            // `TypeDef` does not: an identifier is a parameter or an
            // arm binding, and there it holds the variant's payload, so
            // `Name = Text` inside `Token = Name + Number` is a `Text`.
            // Widening it made a literal dispatch on such a parameter
            // report the union as the scrutinee.
            match symbols.variant_of.get(&ident.name) {
                Some(parent) if !symbols.standalone_types.contains(&ident.name) => parent.clone(),
                _ => ident.name.clone(),
            }
        }
        Expr::StringLit { .. } => "String".to_string(),
        Expr::IntLit { .. } => "Int".to_string(),
        Expr::FloatLit { .. } => "Float".to_string(),
        Expr::Constructor { name, .. }
            if !symbols.knows_type(&name.name)
                && !symbols.variant_of.contains_key(&name.name)
                && !symbols.free_funcs.contains_key(&name.name) =>
        {
            "<unknown>".to_string()
        }
        Expr::Constructor { name, args, .. } => {
            // Variants widen to their parent union (e.g. `Some(x)` typed as
            // `Option`); free-function constructors take their declared
            // return type; everything else is treated as the type name
            // itself (newtype wrap). A variant built by a constructor of
            // its own is what this one returns.
            let member = |from: &String| {
                let mut cur = from.clone();
                for _ in 0..20 {
                    if let Some(sig) = symbols.methods.get(&(cur.clone(), name.name.clone())) {
                        return Some(sig.return_ty.clone());
                    }
                    cur = symbols.aliases.get(&cur)?.clone();
                }
                None
            };
            let from = args.first().map(|a| expr_type_name_in_scope(a, symbols));
            let variant = symbols.variant_of.get(&name.name);
            if let Some(parent) = variant.filter(|_| from.as_ref().and_then(member).is_none()) {
                parent.clone()
            } else if let Some(t) = from.filter(|t| t != &name.name) {
                // A constructor is identity when the argument already has
                // the target type (`Int(1)` is an `Int`, `Label("x")`
                // wraps) and a *declared conversion* otherwise
                // (conversion is construction, the language spec
                // § Conversions). A conversion is a self-named
                // constructor on the source type — `Int = (String) ->
                // Result<Int, MalformedInt>` registers as `("String",
                // "Int")` — so its declared return type wins for
                // non-matching arguments. This is what types each member
                // of a constructor *family* (`Json = (Bool) -> Json` vs
                // `Json = (String) -> Result<Json, MalformedJson>`) at
                // its call site. The lookup walks the argument's alias
                // chain so a newtyped argument still finds a member
                // declared on its underlying type. No declaration found
                // = plain newtype/product wrap, typed as the
                // constructor's name.
                member(&t).unwrap_or_else(|| {
                    symbols
                        .free_funcs
                        .get(&name.name)
                        .map(|sig| sig.return_ty.clone())
                        .unwrap_or_else(|| name.name.clone())
                })
            } else if let Some(sig) = symbols.free_funcs.get(&name.name) {
                sig.return_ty.clone()
            } else if let Some(sig) = symbols
                .methods
                .get(&(name.name.clone(), "Self".to_string()))
                .filter(|sig| sig.arity == 0)
            {
                // A zero-arg construction takes the nullary constructor's
                // declared return type — an accessor-style constructor may
                // construct into a wrapper (`Unit => Option<Head>`), and the
                // dispatch/`?` on `Head()` must see `Option<Head>`, not `Head`.
                sig.return_ty.clone()
            } else {
                name.name.clone()
            }
        }
        Expr::MethodCall {
            receiver,
            method,
            args,
            ..
        } => {
            // A value piped into a function-typed input applies it.
            if let Some(sig) = symbols
                .functions
                .get(&method.name)
                .filter(|_| crate::ast::applies_function(&method.name, args))
            {
                return sig.return_ty.clone();
            }
            // `Folded` yields whatever its lambda accumulates: the
            // lambda's declared return type.
            if let Some(ty) = fold_result_type(&method.name, args) {
                return ty;
            }
            if method.name == "parallel" || method.name == "Parallel" {
                // `a.parallel(b)` returns `Future<List<T>>`; the
                // auto-await collapses `Future<List<T>>` → `List<T>` at
                // any consuming site, so we report `List` here to keep
                // method-chain typing (`.Json()`, `.get(i)`, etc.)
                // flowing.
                return "List".to_string();
            }
            if method.name == "race" || method.name == "Race" {
                // `a.race(b) -> Future<T>` collapses to `T`. The receiver
                // is `Future<T>` where T is what the inner async call
                // returns; the auto-await transform peels the outer
                // Future in most call shapes, so the receiver's static
                // type name is the best available answer.
                return expr_type_name_in_scope(receiver, symbols);
            }
            let recv_ty = expr_type_name_in_scope(receiver, symbols);
            // A declared member is found on the receiver's type or any
            // ancestor on its alias chain, the way `method_known_via_aliases`
            // accepts the call: `LimbsLeftover -> LimbsBelow(…)` with
            // `LimbsLeftover = Limbs` is the member declared on `Limbs`.
            let canonical = crate::ast::builtin_method_alias(&method.name);
            let mut current = recv_ty.as_str();
            for _ in 0..20 {
                if let Some(sig) = symbols.message_sig(current, &method.name) {
                    return sig.return_ty.clone();
                }
                // A member taking more or fewer inputs doesn't take this
                // call: `body -> Reply` beside `Body * Endpoint => Reply`
                // relabels (or builds the product), as codegen compiles it.
                let key = (current.to_string(), method.name.clone());
                if symbols.types.contains(&method.name)
                    && symbols
                        .member_arities
                        .get(&key)
                        .is_some_and(|arities| !arities.contains(&effective_call_arity(args)))
                {
                    return method.name.clone();
                }
                if let Some(sig) = symbols.methods.get(&key) {
                    return sig.return_ty.clone();
                }
                if let Some(sig) = canonical
                    .and_then(|c| symbols.methods.get(&(current.to_string(), c.to_string())))
                {
                    return sig.return_ty.clone();
                }
                match symbols.aliases.get(current) {
                    Some(next) => current = next.as_str(),
                    None => break,
                }
            }
            // A list relabelled into a declared list newtype (`list ->
            // Todos` with `Todos = List<Todo>`) is a `Todos` — the wrap
            // the method paths above cannot see when `Todos` also has a
            // constructor family keyed on other inputs.
            if matches!(recv_ty.as_str(), "List" | "<unknown>")
                && symbols.elem_of.contains_key(&method.name)
            {
                return method.name.clone();
            }
            // Newtype unwrap projection: `cleared -> String` where
            // `Cleared = Todos = String` yields `String` — the method name
            // is an ancestor type reached along the receiver's alias chain.
            {
                let mut current = recv_ty.clone();
                for _ in 0..20 {
                    if current == method.name {
                        return method.name.clone();
                    }
                    match symbols.aliases.get(&current) {
                        Some(next) => current = next.clone(),
                        None => break,
                    }
                }
            }
            // Piped construction (`A -> B(rest)` builds a `B`, exactly as
            // `B(A * rest)` does): a variant widens to its parent union
            // (`x -> Some` is an `Option`); a primitive or any other type
            // constructor produces its own type (`5 -> Int`, `7 -> Left`).
            // Mirrors the `Expr::Constructor` arm. Names with a
            // shape/constructor body (`Served`, `Route`, `TestResult`) are
            // excluded — their declared return type is resolved by the
            // lookups above (or the builtin fallback), so a shape's result
            // is never masked by its own newtype declaration.
            if let Some(parent) = symbols.variant_of.get(&method.name) {
                return parent.clone();
            }
            let is_shape = symbols.methods.keys().any(|(_, m)| m == &method.name)
                || crate::ast::is_builtin_pipe_vocabulary(&method.name);
            if !is_shape
                && (symbols.standalone_types.contains(&method.name)
                    || matches!(method.name.as_str(), "Int" | "Float" | "String" | "Bool"))
            {
                return method.name.clone();
            }
            // A builtin on a newtype receiver is the base's operation
            // with the base's result: `Limbs -> Length` with `Limbs =
            // List<Int>` is the list's `Length`, and `Unix ->
            // Remainder(60)` is an `Int` — a relabel (`-> Second`) gives
            // it a name again. Walk the alias chain to the base the
            // table knows.
            let mut current = recv_ty.as_str();
            for _ in 0..20 {
                let ty = method_return_type(current, &method.name);
                if ty != "<unknown>" {
                    return ty;
                }
                match symbols.aliases.get(current) {
                    Some(next) => current = next.as_str(),
                    None => break,
                }
            }
            // A pipe into a declared type that no member takes is the
            // relabel `Streamed -> Read`, and a pipe into a variant tags
            // the value (`Unit() -> Ok` is a `Result`) — the same rule
            // the `Constructor` arm applies to `Read(streamed)`.
            if args.is_empty() {
                if let Some(parent) = symbols.variant_of.get(&method.name) {
                    return parent.clone();
                }
                if symbols.types.contains(&method.name) {
                    return method.name.clone();
                }
            }
            "<unknown>".to_string()
        }
        Expr::Match { arms, .. } => arms
            .first()
            .map(|arm| match &arm.return_ty {
                TypeExpr::Named { name, .. } => name.clone(),
                _ => "<unknown>".to_string(),
            })
            .unwrap_or_else(|| "<unknown>".to_string()),
        Expr::Try { inner, exits, .. } => {
            // On a user union, the one variant `try_plan` left to
            // continue is the value's type.
            if !exits.is_empty() {
                let union = expr_type_name_in_scope(inner, symbols);
                let union = symbols.resolve_alias(&union);
                let mut continuing = symbols
                    .variant_of
                    .iter()
                    .filter(|(v, u)| u.as_str() == union && !exits.contains(v))
                    .map(|(v, _)| v.clone())
                    .filter(|v| symbols.standalone_types.contains(v));
                if let (Some(v), None) = (continuing.next(), continuing.next()) {
                    return v;
                }
            }
            // The payload a named `Option<T>` / `Result<T, _>` alias
            // carries (`MaybeValue = Option<Int>`), reached along the
            // inner expression's alias chain — the fallback every
            // branch below ends in.
            let aliased_payload = || {
                let ty = expr_type_name_in_scope(inner, symbols);
                let mut current = ty.as_str();
                for _ in 0..20 {
                    if let Some(payload) = symbols.payload_of.get(current) {
                        return payload.clone();
                    }
                    match symbols.aliases.get(current) {
                        Some(next) => current = next.as_str(),
                        None => break,
                    }
                }
                "<unknown>".to_string()
            };
            // `?` extracts the Ok/Some payload. We compute its type by
            // either inspecting the inner constructor directly (`Ok(x)?`)
            // or, for a method call returning `Result<X, _>` / `Option<X>`,
            // looking up the method's signature in the symbol table.
            match &**inner {
                Expr::Constructor { name, args, .. } => {
                    if matches!(name.name.as_str(), "Ok" | "Some") && !args.is_empty() {
                        return expr_type_name_in_scope(&args[0], symbols);
                    }
                    // Free-function constructor (`Now = () -> Now`):
                    if let Some(sig) = symbols.free_funcs.get(&name.name) {
                        if let Some(ok) = &sig.result_ok_ty {
                            return ok.clone();
                        }
                    }
                    // A nullary member (`Unit => Result<Stdin, IoError>`)
                    // sits under its type's `Self` key.
                    if args.is_empty() {
                        if let Some(sig) = symbols
                            .methods
                            .get(&(name.name.clone(), "Self".to_string()))
                        {
                            if let Some(ok) = &sig.result_ok_ty {
                                return ok.clone();
                            }
                        }
                    }
                    // Method-style constructor invoked as `Name(arg)`
                    // (e.g. `Url("…")` dispatches to
                    // `Url = (String) -> Result<Url, InvalidUrl>`). The
                    // receiver type is inferred from `args[0]` and the
                    // function is registered in `methods[(recv, name)]`.
                    if let Some(arg) = args.first() {
                        let arg_ty = expr_type_name_in_scope(arg, symbols);
                        let mut current = arg_ty.as_str();
                        for _ in 0..20 {
                            if let Some(sig) = symbols
                                .methods
                                .get(&(current.to_string(), name.name.clone()))
                            {
                                if let Some(ok) = &sig.result_ok_ty {
                                    return ok.clone();
                                }
                                break;
                            }
                            match symbols.aliases.get(current) {
                                Some(next) => current = next.as_str(),
                                None => break,
                            }
                        }
                    }
                    aliased_payload()
                }
                Expr::MethodCall {
                    receiver, method, ..
                } => {
                    // `list -> At(n)?` / `list -> First?` hands back an
                    // element, typed from the list: a literal's first
                    // element, or a declared list newtype's element.
                    if matches!(
                        crate::ast::builtin_method_alias(&method.name),
                        Some("get" | "first")
                    ) {
                        if let Some(elem) = list_elem_type(receiver, symbols) {
                            return elem;
                        }
                    }
                    let recv_ty = expr_type_name_in_scope(receiver, symbols);
                    if crate::ast::builtin_method_alias(&method.name) == Some("byteAt")
                        && symbols.resolve_alias(&recv_ty) == "String"
                    {
                        return "Byte".to_string();
                    }
                    if let Some(sig) = symbols.message_sig(&recv_ty, &method.name) {
                        return sig.result_ok_ty.clone().unwrap_or_else(aliased_payload);
                    }
                    let mut current = recv_ty.as_str();
                    for _ in 0..20 {
                        if let Some(sig) = symbols
                            .methods
                            .get(&(current.to_string(), method.name.clone()))
                        {
                            if let Some(ok) = &sig.result_ok_ty {
                                return ok.clone();
                            }
                            break;
                        }
                        match symbols.aliases.get(current) {
                            Some(next) => current = next.as_str(),
                            None => break,
                        }
                    }
                    aliased_payload()
                }
                _ => aliased_payload(),
            }
        }
        Expr::Lambda {
            params,
            return_ty,
            span,
            ..
        } => type_expr_canonical(&TypeExpr::Function {
            generic_params: Vec::new(),
            params: params.iter().map(|p| p.ty.clone()).collect(),
            return_ty: Box::new(return_ty.clone()),
            span: *span,
        }),
        Expr::ProductValue { .. } => "<unknown>".to_string(),
        Expr::FieldAccess {
            receiver, field, ..
        } => {
            // Positional access into a repetition parameter (`Int.1`):
            // every component has the element's type, which is the
            // receiver's own name. Validity (the receiver really is a
            // repeated parameter, the index is in range) is scope
            // information checked in `check_expr`.
            if field.name.parse::<u64>().is_ok() {
                let recv_ty = match receiver.as_ref() {
                    Expr::Ident(recv_ident) => recv_ident.name.clone(),
                    other => expr_type_name_in_scope(other, symbols),
                };
                return match repetition_of(&recv_ty, symbols) {
                    Some((elem, _)) => elem,
                    None => recv_ty,
                };
            }
            // If this is a zero-arg builtin method used without parens, return
            // its return type rather than the field name. We walk the alias
            // chain so `.print` on `Path` / `Now` / etc. resolves through to
            // the underlying `String`'s `print`.
            // A type on the receiver's own alias chain is the newtype
            // projection (`Loaded.Json`, `Loaded = Json`), never the
            // conversion its family may declare from a type further down
            // (`String => Result<Json, MalformedJson>`).
            let recv_ty = expr_type_name_in_scope(receiver, symbols);
            let mut current = recv_ty.as_str();
            for _ in 0..20 {
                if current == field.name {
                    return field.name.clone();
                }
                let ret = method_return_type(current, &field.name);
                if ret != "<unknown>" {
                    return ret;
                }
                if let Some(sig) = symbols
                    .methods
                    .get(&(current.to_string(), field.name.clone()))
                {
                    return sig.return_ty.clone();
                }
                match symbols.aliases.get(current) {
                    Some(next) => current = next.as_str(),
                    None => break,
                }
            }
            field.name.clone()
        }
        // A JSON literal expression has type `Json` (declared in
        // `canon/json.can` as `Json = String`). The checker resolves
        // method dispatch on `Json` through the normal newtype-aliasing
        // path, so `.print` (on String), `.concat` (on String), and
        // `Json`-specific methods all line up.
        //
        // Requires `use canon/Json` to be in scope at the call site
        // — same shape as any other stdlib type. JSON literal syntax
        // is first-class, but its *type name* is part of the stdlib.
        Expr::JsonLit { .. } => "Json".to_string(),
        // HTML literals are `Html` (a `String` newtype) — like `Json`,
        // the type name is intrinsically known to the checker so a
        // fully static literal needs no import (see `collect_symbols`).
        Expr::HtmlLit { .. } => "Html".to_string(),
        // A backtick format string produces a plain `String`.
        Expr::FormatLit { .. } => "String".to_string(),
        Expr::Await { inner, .. } => expr_type_name_in_scope(inner, symbols),
    }
}

/// The type a `Folded` call produces — its lambda's declared return
/// type, the accumulator — or `None` for any other method. The fold's
/// argument is `init * lambda` in either order.
pub(crate) fn fold_result_type(method: &str, args: &[Expr]) -> Option<String> {
    if crate::ast::builtin_method_alias(method).unwrap_or(method) != "fold" {
        return None;
    }
    let parts: &[Expr] = match args {
        [Expr::ProductValue { fields, .. }] => fields,
        other => other,
    };
    parts.iter().find_map(|e| match e {
        Expr::Lambda {
            return_ty: TypeExpr::Named { name, .. },
            ..
        } => Some(name.clone()),
        _ => None,
    })
}

/// The builtin-method fallback table: what `receiver_ty -> method`
/// returns when no user/stdlib declaration claims the pair, or
/// `"<unknown>"` when the builtin doesn't exist on that receiver.
/// Crate-visible for tooling: LSP completion gates the builtin pipe
/// vocabulary (`Sum`, `Print`, `Joined`, …) on the same table.
pub(crate) fn method_return_type(receiver_ty: &str, method: &str) -> String {
    let method = crate::ast::builtin_method_alias(method).unwrap_or(method);
    match (receiver_ty, method) {
        ("String" | "Int" | "Float" | "Bool", "print" | "eprint") => "Unit".to_string(),
        (
            "Int",
            "add" | "sub" | "mul" | "div" | "rem" | "bitAnd" | "bitOr" | "bitXor" | "shl" | "shr",
        ) => "Int".to_string(),
        ("Float", "Int") => "Int".to_string(),
        ("Int", "Float") => "Float".to_string(),
        ("Float", "add" | "sub" | "mul" | "div" | "rem") => "Float".to_string(),
        ("Int", "eq" | "lt") => "Bool".to_string(),
        ("Float", "eq" | "lt") => "Bool".to_string(),
        ("String", "concat" | "substring") => "String".to_string(),
        ("String", "length") => "Int".to_string(),
        ("String", "byteAt") => "Option".to_string(),
        ("String", "eq" | "lt") => "Bool".to_string(),
        ("List", "length") => "Int".to_string(),
        ("List", "take" | "skip") => "List".to_string(),
        ("List", "first") => "Option".to_string(),
        ("List", "get") => "Option".to_string(),
        ("List", "append" | "concat") => "List".to_string(),
        ("List", "Stream") | ("Stream", "map" | "take") | (_, "unfold") => "Stream".to_string(),
        ("Stream", "first") => "Option".to_string(),
        _ => "<unknown>".to_string(),
    }
}
