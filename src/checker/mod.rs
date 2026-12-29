use crate::ast::*;
use crate::error::{CanonError, Span};
use crate::reading::{located, Fault};
use crate::written::format_error;
use std::collections::{BTreeSet, HashSet};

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
    let mut faults = loaded.stamped.faults.clone();
    let entry = ruled::ruled(&loaded.module, &loaded.stamped.roster, loaded.library);
    // A type argument failing a bound (`Sort` of a `Person` without
    // `Ord`) is reported at the program's call; what it then breaks
    // inside the bundled schemas says nothing more.
    let is_unsatisfied = |fault: &Fault| fault.message.contains(crate::stamped::UNSATISFIED);
    let unsatisfied = faults.iter().any(is_unsatisfied);
    let local: HashSet<u32> = loaded
        .local_sources
        .iter()
        .map(|src| crate::loader::file_id_of(&src.path))
        .collect();
    faults.extend(
        entry
            .into_iter()
            .filter(|fault| !unsatisfied || local.contains(&fault.at.file)),
    );
    let (of_laws, mut faults): (Vec<_>, Vec<_>) =
        faults.into_iter().partition(|fault| fault.is_law);
    // What a law gets wrong, the body found from it does too.
    faults.retain(|fault| !of_laws.iter().any(|law| law.message == fault.message));
    faults.splice(0..0, of_laws);
    if let Some(refusal) = &loaded.refusal {
        faults.retain(|fault| fault.is_law && !is_unsatisfied(fault));
        if faults.is_empty() {
            faults.push(refusal.clone());
        }
    }
    // What is said second of one place follows from the first.
    let mut errors = located(faults);
    errors.sort_by_key(|e| (e.span().file, e.span().start));
    errors.dedup_by_key(|e| (e.span().file, e.span().start));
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

/// What the checker says of `module`, whose own items start at `start` and
/// whose bindings are of the interface `urn`.
pub fn check(module: Module, start: usize, urn: &str) -> Vec<CanonError> {
    let files = vec![(String::new(), urn.to_string()); module.items.len()];
    let mut stamped = crate::stamped::expand(&module, start, &files, [""; 2]);
    let faults = &mut stamped.faults;
    faults.extend(ruled::ruled(&module, &stamped.roster, false));
    located(stamped.faults)
}

/// The WIT a module's bindings resolve against: its project's, else the
/// vendored WASI.
pub(crate) fn wit(module: &Module) -> &wit_parser::Resolve {
    module
        .wit
        .as_deref()
        .unwrap_or_else(|| crate::codegen::vendored_resolve())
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
