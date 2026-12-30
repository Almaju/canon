use crate::error::CanonError;
use crate::stamped::Block;
use wit_parser::Resolve;

pub(crate) mod ruled;

use ruled::judged;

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

/// The operations the compiler owns.
pub const BUILTINS: &[&str] = &[
    "Append",
    "At",
    "BitAnd",
    "BitOr",
    "BitXor",
    "ByteAt",
    "Difference",
    "Eprint",
    "Eq",
    "First",
    "Folded",
    "Joined",
    "Length",
    "Lt",
    "Mapped",
    "Print",
    "Product",
    "Quotient",
    "Remainder",
    "ShiftedLeft",
    "ShiftedRight",
    "Skip",
    "Substring",
    "Sum",
    "Take",
    "Unfolded",
];

/// The compiler's front-door check: the format phase fused with the
/// semantic checker, over a loaded target. Formatting is part of the
/// language, so each user-authored source that has drifted from
/// canonical form contributes a `FormatError` (spanning its first
/// divergence) to the same error list as type errors: one run reports
/// both. `check` is for callers without source text.
pub fn check_loaded(loaded: &crate::loader::LoadResult) -> Vec<CanonError> {
    let laid = loaded.laid().into_iter();
    let mut errors: Vec<CanonError> = laid.filter_map(|(_, laid)| laid.fault).collect();
    errors.extend(check_semantics(loaded));
    errors
}

/// What a loaded program's meaning gets wrong.
pub fn check_semantics(loaded: &crate::loader::LoadResult) -> Vec<CanonError> {
    let mut errors = judged(
        loaded.wit(),
        &loaded.stamped,
        loaded.library,
        &loaded.refusal,
    );
    // What is said second of one place follows from the first.
    errors.sort_by_key(|e| (e.span().file, e.span().start));
    errors.dedup_by_key(|e| (e.span().file, e.span().start));
    errors
}

/// What the checker says of a program: what it imports and what is its own,
/// packed, whose bindings are of the interface `urn` of `wit`.
pub fn check([imported, own]: [&str; 2], urn: &str, wit: &Resolve) -> Vec<CanonError> {
    let block = |items: &str, is_own| Block {
        berth: String::new(),
        urn: urn.to_string(),
        file: 0,
        is_own,
        items: items.into(),
        lines: "".into(),
    };
    let blocks = [block(imported, false), block(own, true)];
    let stamped = crate::stamped::expand(&blocks, [""; 2]);
    judged(wit, &stamped, false, "")
}
