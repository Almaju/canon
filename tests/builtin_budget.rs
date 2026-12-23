//! Every compiler builtin earns its place. The minimal-primitives doctrine
//! (CLAUDE.md, `docs/src/spec/types-and-functions.md`) admits one only for wasm
//! numerics, linear-memory layout, canonical-ABI machinery or a host
//! boundary; everything else is Canon in `packages/canon`. `REASONS` gives
//! each name in `BUILTIN_ALIASES` (`src/ast.rs`) its reason.

use std::fs;
use std::path::Path;

#[derive(Debug, PartialEq)]
enum Reason {
    CanonicalAbi,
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
    ("Parallel", CanonicalAbi),
    ("Print", HostBoundary),
    ("Product", WasmNumerics),
    ("Quotient", WasmNumerics),
    ("Race", CanonicalAbi),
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

fn builtins() -> Vec<String> {
    let source = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ast.rs"))
        .expect("read src/ast.rs");
    let table = source
        .split("const BUILTIN_ALIASES")
        .nth(1)
        .and_then(|rest| rest.split("];").next())
        .expect("BUILTIN_ALIASES in src/ast.rs");
    table
        .lines()
        .filter_map(|line| line.trim().strip_prefix("(\""))
        .filter_map(|line| line.split('"').next())
        .map(str::to_string)
        .collect()
}

#[test]
fn every_builtin_states_its_reason() {
    let builtins = builtins();
    let unexplained: Vec<&String> = builtins
        .iter()
        .filter(|name| !REASONS.iter().any(|(known, _)| known == name))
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
