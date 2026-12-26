# Ordering Rules

Canon's guiding rule: **wherever ordering is discretionary, the compiler
enforces alphabetical order**. Reordering is never a meaningful change,
so diffs that only reshuffle a list cannot exist, and two programmers
writing the same program produce the same bytes.

## Where It Applies

| What | Required order |
|---|---|
| Imports, and the names of each | alphabetical, by module, then by name |
| Declarations of a file | alphabetical: a type, then the passages whose first input it is |
| Parts and cases of a type | alphabetical |
| Inputs of a header, what it touches, its bounds | alphabetical |
| Answers of a header | the one asked for, then its refusals, alphabetical |
| Laws of a passage | those that touch the world, then the others, each alphabetical |
| Examples of a test file | alphabetical, after the declarations |

One deliberate non-rule: **what is given, and what `then` joins, keep the
order written**. In `Order(3 & 5)` and `1 then 2 then 3` the order is
meaning. Where it would silently decide which value is which, the program
is refused and asks for [names](./expressions.md#naming-what-is-given).

## The Exact Comparison

"Alphabetical" means **byte-wise lexicographic comparison of the UTF-8
text**, case-sensitively: digits come before uppercase letters, and
uppercase letters before lowercase ones. So `HTTPStatus` comes before
`Header` (`T` < `e` byte-wise), even though a dictionary would order them
the other way.

When in doubt, do not compute it: `canon check --fix` does it for you.

## Auto-Fixing

```sh
canon check file.can        # form, order and types, no code generated
canon check --fix file.can  # same, writing the canonical form first
```

`canon check` and `canon run` refuse files that are not in canonical form
(showing the lines `--fix` would write), so violations surface
immediately rather than in review.

## Source-Level Only, Never a Wire Format

Alphabetical order is a *source-level* rule. Cases are numbered by their
alphabetical position internally, so adding one renumbers everything
after it. Serialized values must therefore always carry case **names**,
not numbers. At the Component Model boundary the WIT file's declared order
governs the ABI, and the compiler maps between the two.
