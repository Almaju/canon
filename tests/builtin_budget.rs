//! Every compiler builtin earns its place. The minimal-primitives doctrine
//! (CLAUDE.md, `docs/src/spec/passages.md`) admits one only for wasm
//! numerics, linear-memory layout, canonical-ABI machinery or a host
//! boundary; everything else is Canon in `packages/canon`. `REASONS` gives
//! each name in `BUILTINS` (`src/ast.rs`) its reason.

use canon::ast::builtin_pipe_vocabulary;

#[derive(Debug, PartialEq)]
enum Reason {
    HostBoundary,
    MemoryLayout,
    WasmNumerics,
}

use Reason::*;

const REASONS: &[(&str, Reason)] = &[
    ("Append", MemoryLayout),
    ("At", MemoryLayout),
    ("BitAnd", WasmNumerics),
    ("BitOr", WasmNumerics),
    ("BitXor", WasmNumerics),
    ("ByteAt", MemoryLayout),
    ("Difference", WasmNumerics),
    ("Eprint", HostBoundary),
    ("Eq", WasmNumerics),
    ("First", MemoryLayout),
    ("Folded", MemoryLayout),
    ("Joined", MemoryLayout),
    ("Length", MemoryLayout),
    ("Lt", WasmNumerics),
    ("Mapped", MemoryLayout),
    ("Print", HostBoundary),
    ("Product", WasmNumerics),
    ("Quotient", WasmNumerics),
    ("Remainder", WasmNumerics),
    ("ShiftedLeft", WasmNumerics),
    ("ShiftedRight", WasmNumerics),
    // A view n slots into the contiguous list, no copy. Written in Canon
    // it copies the rest (O(n) a call), and canonc's `Skip(1)` recursions
    // over its token lists then outgrow 4 GiB of linear memory.
    ("Skip", MemoryLayout),
    ("Substring", MemoryLayout),
    ("Sum", WasmNumerics),
    ("Take", MemoryLayout),
    ("Unfolded", MemoryLayout),
];

#[test]
fn every_builtin_states_its_reason() {
    let builtins: Vec<&str> = builtin_pipe_vocabulary().collect();
    let unexplained: Vec<&&str> = builtins
        .iter()
        .filter(|name| !REASONS.iter().any(|(known, _)| known == *name))
        .collect();
    assert!(
        unexplained.is_empty(),
        "builtins without a reason: {unexplained:?}. A builtin is justified only \
         by wasm numerics, linear-memory layout, canonical-ABI machinery or a host \
         boundary; anything else is Canon in packages/canon. Write it there, or add \
         it to REASONS in tests/builtin_budget.rs with the reason it cannot be."
    );
    let stale: Vec<&str> = REASONS
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| !builtins.iter().any(|b| b == name))
        .collect();
    assert!(
        stale.is_empty(),
        "REASONS lists names that are no longer builtins: {stale:?}"
    );
}
