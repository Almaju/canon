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
| Conditions joined by `&` or `\|`, and the cases of a set | alphabetical |
| Values given by name (`From = 1 & To = 5`) | alphabetical, by name |
| Laws of a passage | those that touch the world, then the others, each alphabetical |
| Examples of a test file | alphabetical, after the declarations |

A name may be read before the condition that says what it is, since each
condition is true alone: `Byte != 65 & ByteAt(Text & 1) = Byte`.

One deliberate non-rule: **what is given without a name, and what `then` joins, keep the
order written**. In `Order(3 & 5)` and `1 then 2 then 3` the order is
meaning. Where it would silently decide which value is which, the program
is refused and asks for [names](./expressions.md#naming-what-is-given).

## One Way to Write a Value

- A comparison starts with what is asked, not with the constant
  (`Bill < 100 $`), and a chain rises (`3 <= Age < 18`).
- An amount is written in the largest unit that counts it whole, a unit
  declared with its decimals always does: `1 min`, not `60 s`, but `90 s`.
  When none does, it is in the smallest one: `2.5 €`.
- A `Float` is written plainly, `1500.0`, and with an exponent below
  `1e-6` or from `1e21` on.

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
