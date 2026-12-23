# Numerics

Canon has two numeric primitives, and both are exactly their wasm
type: `Int` is a two's-complement **i64**, `Float` is an IEEE 754
**binary64** (f64). There are no other widths — no `u8`, no `i32`, no
`f32` — because a second width is a second spelling for a number.
Where a narrower value has meaning, it is a newtype carrying intent,
not storage: `Byte = Int` ranges over `0..=255` by construction, and
the WIT boundary widens (`u8`/`s32`/`bool` sign- or zero-extend to
i64, `f32` promotes to f64) on the way in.

The arithmetic vocabulary is five result-type nouns, spelled the same
for both types:

| Pipe | wasm (`Int`) | wasm (`Float`) |
|---|---|---|
| `sum` | `i64.add` | `f64.add` |
| `difference` | `i64.sub` | `f64.sub` |
| `product` | `i64.mul` | `f64.mul` |
| `quotient` | `i64.div_s` | `f64.div` |
| `remainder` | `i64.rem_s` | `a - trunc(a/b) * b` |

`Float` has no remainder instruction in wasm; the computed form's sign
follows the dividend. Operands never mix: `Int -> sum(Float)` is a
type error, and the conversion is always written out.

## Bits

`Int` also has the wasm bitwise instructions, for the code that reads
and writes binary formats (a hash, a wire protocol):

| Pipe | wasm |
|---|---|
| `bitAnd` | `i64.and` |
| `bitOr` | `i64.or` |
| `bitXor` | `i64.xor` |
| `shiftedLeft` | `i64.shl` |
| `shiftedRight` | `i64.shr_s` |

`shiftedRight` is arithmetic: it keeps the sign and rounds toward
minus infinity, where `quotient` by the same power of two truncates
toward zero. Both shifts take the distance modulo 64, as wasm does.
`Float` has none of them.

## Overflow and Division

`Int` arithmetic **wraps** on overflow, silently, exactly as the wasm
instructions do — `9223372036854775807 -> sum(1)` is the minimum
`Int`. Wrapping is the honest description of the machine; a checked
variant is a `Result`-returning stdlib function, not a second
arithmetic.

Two `Int` operations **trap** (the program aborts, the component's
post-return never runs): `quotient`/`remainder` by zero, and
`quotient` of the minimum `Int` by `-1` (the one overflow wasm refuses
to wrap). A program that cannot rule out a zero divisor guards with
dispatch — the checker does not track value ranges.

`Float` never traps: division by zero is `±Inf`, and every undefined
form (`0.0 -> quotient(0.0)`, `Inf -> difference(Inf)`) is `NaN`,
per IEEE 754.

## Comparison

The only builtin predicates are `eq` and `lt` — the two wasm
comparisons (`i64.eq`/`i64.lt_s`, `f64.eq`/`f64.lt`). Everything else
(`ne`, `le`, `gt`, `ge`, `maximum`, `minimum`) is pure Canon in the
stdlib, one dispatch over the base pair, and `le`/`ge` is the one
spelling — there is no `lte`/`gte`.

Each is declared over a **repeated input** (`gt = Int^2 => Bool`, reached as
`Int.1` / `Int.2`), because operand position is meaning: `a -> gt(b)`
must be `a > b`, and the receiver is `.1`. That is the spelling
[Functions § The Binding Rule](./functions.md#the-binding-rule)
prescribes when order is the honest semantic — a two-component product
of a type and a newtype of it would instead invite binding by type,
which for an operator is exactly wrong.

For `Float`, `x -> eq(x) -> not` detects NaN. [`ord`](../reference/sorting.md)
ties signed zeros and groups NaNs after positive infinity. Map lookup
and set insertion use `ord`. Set membership and removal use `eq`.

## Conversion

Every conversion is an explicit construction; none is inserted by the
compiler.

- `Int -> Float` (`f64.convert_i64_s`) is exact up to 2^53 and rounds
  to nearest beyond it.
- `Float -> Int` (`i64.trunc_f64_s`) truncates toward zero — and
  **traps** on `NaN`, `±Inf`, or a magnitude outside `Int`'s range.
  A boundary that cannot rule those out converts through a validating
  stdlib constructor instead of the primitive cast.
- `String(n)` renders either type; a `Float` renders as the shortest
  decimal that reads back as the same number (`2.5 -> String` is
  `"2.5"`, `2.0 -> String` is `"2"`), and JSON encoding renders
  `NaN`/`±Inf` as `null` (JSON has no spelling for them).
- `Int(s)` parses: it is the stdlib's validated constructor,
  `String => Result<Int, MalformedInt>`, so every caller handles the
  failure with `?` or dispatch.

## Literals

An `Int` literal is a decimal digit run; a `Float` literal carries a
decimal point (`1.5`). There is no hex, octal, binary, exponent, or
underscore form — a base is presentation, and presentation is the
formatter's job, not the writer's. Negative values are constructed
(`0 -> difference(5)`, or parsing a `-`-prefixed string); the grammar has no
unary minus.
