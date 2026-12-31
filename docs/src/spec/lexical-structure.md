# Lexical Structure

Canon source is UTF-8 text: names, literals, signs and a few words.

## Names

A name starts with a capital: `[A-Z][A-Za-z0-9]*`. Every name is the name
of a type. There are no variables, no parameters and no functions to
name, so there is no second kind of name and no second case.

A name of **one letter** (`T`, `K`) stands for any type
([Types § Any Type](./types.md#any-type)). A name the library uses for an
operation, such as `Length` or `Sorted`, is taken.

A name may stand behind its folder, `user.Id`, where a file has
[two of that name](./modules.md#imports).

## Words and Signs

| Word | Meaning |
|---|---|
| `when` | the case in which a law holds |
| `where` | the condition a type or a passage sets |
| `then` | one after the other, for texts and lists |
| `without` | a table less one of its rows |
| `old`, `new` | the world before and after |
| `with` | a table with one more row |
| `from` | the module an import takes its names from |

The signs:

- `->` from this to that: a passage
- `=` is, or is one of
- `&` and
- `|` or
- `!` touches the world
- `X(Y)` the X of Y
- `+`, `-`, `*` arithmetic
- `<`, `<=`, `>`, `>=`, `!=` comparison

There is no `if`, `else`, `match`, `while`, `for`, `return`, `async`,
`await`, `pub`, or `mod`. The absences are deliberate;
[The Philosophy](../philosophy.md) lists what replaces each.

## Literals

| Literal | Example | Type |
|---|---|---|
| Integer | `123`, `-7` | `Int` |
| Float | `1.5`, `1e-6` | `Float` |
| [Measure](./numerics.md#units) | `10 $`, `0.5 kg`, `3 €` | the type that declares the unit |
| Text | `"abc"`, `"{Name} is {Age}"` | `Text` |
| JSON object or array | `{"a":1}`, `[1,2]` | `Json` |
| HTML element | `<div>{X}</div>` | `Html` |

Texts, JSON and HTML may have [holes](./expressions.md#holes).

## Text Escapes

| Sequence | Meaning |
|---|---|
| `\\` | backslash |
| `\"` | double quote |
| `\n` | newline (LF) |
| `\r` | carriage return |
| `\t` | horizontal tab |
| `\0` | null byte |
| `\uNNNN` | Unicode scalar (4 hex digits) |
| `{{` and `}}` | a real brace |

Any other escape is a **compile error**. A text stands on one line.

A `Text` is a byte sequence interpreted as UTF-8. `ByteAt(Text & 1)` is
its first byte, not its first character, and `Nothing` past either end.
Texts compare with the same signs as numbers. Their order is byte-wise
lexicographic, shorter first on a shared prefix (`"app" < "apple"`): the
order the compiler enforces on declarations.

## No Comments

There is no comment syntax: `//`, `/* */` and `#` are **errors** with a
source position. Laws and [examples](./passages.md#examples) say what a
comment would; prose belongs outside the source file.

## Lines and Layout

- A declaration starts at the margin. The laws of a passage stand under
  it, two spaces in, one per line.
- A law too wide for 100 columns continues on lines set further in.
- Layout is **canonical**: `canon check --fix` defines the one accepted
  form, and `canon check` and `canon run` refuse a file that deviates
  from it. It also sorts everything the [ordering rules](./ordering.md)
  cover.

One group holds one sign or word: `A & B | C` is refused, and
`(A & B) | C` says which. Arithmetic binds as usual, `*` before `+` and
`-`, and all of it before comparisons.
