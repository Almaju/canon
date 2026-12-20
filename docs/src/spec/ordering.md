# Ordering Rules

Canon's guiding rule: **wherever ordering is discretionary, the compiler
enforces alphabetical order**. Reordering is never a meaningful change,
so diffs that only reshuffle a list cannot exist, and two programmers
writing the same program produce the same bytes.

## Where It Applies

| Construct | Required order |
|---|---|
| Components of a product type | alphabetical |
| Variants of a union type | alphabetical |
| Function components `(A * B)` | alphabetical |
| Type definitions within a file | alphabetical |
| Function declarations within a file | alphabetical by surface name — one sequence of constructors, keyed by the type each constructs |
| Error unions in `Result<T, A + B>` | alphabetical |
| Dispatch arms | the union's variant order (itself alphabetical) |
| Literal dispatch arms | alphabetical for strings, ascending for ints; catch-all last |

One deliberate non-rule: **call operands are never reordered**. The
piped value is the first operand and literal arguments keep their
written order (`0 -> Difference(5)` is not `5 -> Difference(0)`; `T^N`
binds positionally). Where position would *silently* carry meaning,
the construction is an error requiring tags ([Types §
Products](./types.md#products)).

## The Exact Comparison

"Alphabetical" means **byte-wise lexicographic comparison of the UTF-8
names**: the compiler compares the raw strings, case-sensitively. In
ASCII terms, digits sort before uppercase letters, and all uppercase
letters sort before all lowercase letters.

One consequence:

- `notFound` sorts before `noteOneBody` (`F` < `e` byte-wise), even
  though a dictionary would order them the other way.

When in doubt, do not compute it: `canon check --fix` and the checker's error
message (``` `x` should come before `y` ```) will tell you.

## Exemptions

**The entry point** (the CLI or HTTP entry, or a synthesised test
entry) is exempt from the declaration rule and keeps its position.

## Auto-Fixing

`canon check --fix` sorts everything above into canonical order before
checking; `canon check` reports what it would move.

## Source-Level Only, Never a Wire Format

Union variants are numbered by their alphabetical position, so adding
one renumbers those after it: serialized values carry variant
**names**, not indices. At the Component Model boundary
the WIT file's declared order governs the ABI, and the compiler maps
between the two.
