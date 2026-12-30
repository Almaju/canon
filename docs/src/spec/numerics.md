# Numerics

Canon has two numeric primitives, and both are exactly their wasm
type: `Int` is a two's-complement **i64**, `Float` is an IEEE 754
**binary64** (f64). There are no other widths — no `u8`, no `i32`, no
`f32` — because a second width is a second spelling for a number.
Where a narrower value has meaning, it is a name carrying intent,
not storage: `Byte = Int` ranges over `0..=255` by construction, and
the WIT boundary widens (`u8`/`s32`/`bool` sign- or zero-extend to
i64, `f32` promotes to f64) on the way in.

Three operations are signs, the others are names:

| Written | wasm (`Int`) | wasm (`Float`) |
|---|---|---|
| `A + B` | `i64.add` | `f64.add` |
| `A - B` | `i64.sub` | `f64.sub` |
| `A * B` | `i64.mul` | `f64.mul` |
| `Quotient(A & B)` | `i64.div_s`, or `Nothing` | `f64.div` |
| `Remainder(A & B)` | `i64.rem_s`, or `Nothing` | `a - trunc(a/b) * b` |

`Quotient(20 & 4)` is `5`: here, and in every operation over two values of
one type, the first comes first. `Float` has no remainder instruction in
wasm; the sign of the computed form follows the first number. The two
types never mix: `Int + Float` is refused, and the conversion is always
written out.

## Bits

`Int` also has the wasm bitwise instructions, for the code that reads
and writes binary formats (a hash, a wire protocol):

| Written | wasm |
|---|---|
| `BitAnd(A & B)` | `i64.and` |
| `BitOr(A & B)` | `i64.or` |
| `BitXor(A & B)` | `i64.xor` |
| `ShiftedLeft(A & B)` | `i64.shl` |
| `ShiftedRight(A & B)` | `i64.shr_s` |

`ShiftedRight` is arithmetic: it keeps the sign and rounds toward
minus infinity, where `Quotient` by the same power of two truncates
toward zero. Both shifts take the distance modulo 64, as wasm does.
`Float` has none of them.

## Units

A type over `Int` may declare the unit its values are written in, and how
many of what it counts one holds:

```canon
Euros = Int where 1 € = 100
```

`2.50 €` is then a `Euros` that holds 250: another way to write a value of
the type, nothing more. A unit is a sign (`€`, `$`, `%`) or a word in
lowercase, one space after its number. A type may declare several, one
held by another: `where 1 min = 60 s & 1 s = 1000000000`.

A value is shown as short as it can be: `2.5 €`. Declared with its decimals,
`1.00 € = 100`, it is shown with all of them: `2.50 €`.

The library declares these:

| Unit | Type | Counted in |
|---|---|---|
| `$` | `Dollars` | cents |
| `kg` | `Mass` | grams |
| `%` | `Share` | hundredths of a percent |
| `s`, `min` | `Duration` | nanoseconds |

```canon
Fee = Dollars

Mass -> Fee | TooHeavy
  Fee = 10 $ when Mass <= 0.5 kg
  Fee = 90 % * 25.50 $ when 0.5 kg < Mass <= 20 kg
  TooHeavy when Mass > 20 kg
```

- A type that declares a unit does not mix: `10 $ + 5 kg` is refused, and
  so is `Mass > 20`, which forgets the unit. The quotient by one unit is
  the plain number: `Quotient(Mass & 1 kg)`.
- A share of a measure is that measure, rounded to the nearest it counts:
  `90 % * 10.05 $` is `9.05 $`. Two measures are not multiplied, and the
  quotient of two is a plain number.
- `0.001 $` is refused: it is finer than a cent.
- A text shows the unit (`99.99 $`), and JSON holds the number alone
  (`99.99`), in the largest unit that holds 1, 10, 100 and so on. Where
  there is none (`1 dozen = 12`), the type writes its own `-> Text`.

## Overflow and Division

`Int` arithmetic **wraps** on overflow, silently, exactly as the wasm
instructions do: `9223372036854775807 + 1` is the smallest `Int`.
Wrapping is the honest description of the machine; a checked variant is a
library passage that may refuse, not a second arithmetic.

`Quotient` and `Remainder` of two `Int` may be `Nothing`, as `At` may:
there is no division by zero. They are an `Int` where the divisor cannot
be zero: it is a number written there (`Quotient(Total & 12)`), or the
case has checked it.

```canon
Average = Int
Count = Int

Count & Total -> Average | Nothing
  Average = Quotient(Total & Count) when Count != 0
  Nothing when Count = 0

Total = Int
```

One division of `Int` still **traps** (the program aborts, the
component's post-return never runs): `Quotient` of the smallest `Int` by
`-1`, the one overflow wasm refuses to wrap.

`Float` never traps: division by zero is infinite, and every undefined
form (`Quotient(0.0 & 0.0)`) is `NaN`, per IEEE 754.

## Comparison

`=`, `!=`, `<`, `<=`, `>` and `>=` compare two values of one type. `=` and
`<` are wasm's (`i64.eq`/`i64.lt_s`, `f64.eq`/`f64.lt`); the others,
`Maximum` and `Minimum` are Canon in the library, over those two. A
comparison may hold two signs: `0 <= Percent <= 100`. A range has no other
form: `--fix` writes `Percent >= 0 & Percent <= 100` that way.

For `Float`, `Float != Float` detects NaN. The library's
[`Order`](../reference/sorting.md) ties signed zeros and groups NaNs after
positive infinity. Looking up in a map and adding to a set use `Order`.
Asking whether a set holds a value, and removing one, use `=`.

## Conversion

Every conversion is written; none is inserted by the compiler.

- `Float(Int)` (`f64.convert_i64_s`) is exact up to 2^53 and rounds
  to nearest beyond it.
- `Int(Float)` (`i64.trunc_f64_s`) truncates toward zero, and
  **traps** on `NaN`, an infinity, or a magnitude outside `Int`'s range.
- `Text(Int)` and `Text(Float)` show either type; a `Float` shows as the
  shortest decimal that reads back as the same number (`2.5` is `"2.5"`,
  `2.0` is `"2"`), and JSON writes `NaN` and the infinities as `null`
  (it has no spelling for them).
- `Int(Text)` reads: `Text -> Int | MalformedInt`, so every caller
  either says what a refusal gives or lets it climb.

## Literals

An `Int` literal is a run of decimal digits, with a `-` in front for a
negative one. A `Float` literal carries a decimal point, an exponent, or
both (`1.5`, `1e-6`). There is no hex, octal, binary, or underscore form:
a base is presentation, and presentation is not the writer's job.
