# Lexical Structure

Canon source is UTF-8 text. The lexer produces a token stream of
identifiers, literals, and punctuation. Everything the
language rejects at this level (comments, unknown escapes) is a lexer
error with a source span.

## Identifiers

Two identifier classes, distinguished by their first character:

| Class | Form | Used for |
|---|---|---|
| **PascalCase** | `[A-Z][A-Za-z0-9_]*` | types, constructors, variants -- every name in a Canon program |
| **camelCase** | `[a-z][A-Za-z0-9_]*` | foreign imports in [binding files](./compilation.md) |

The case split is load-bearing: in Canon, **the only names are type
names**, and type names are PascalCase. A camelCase declaration is a
**checker error** everywhere except one place: binding files (the FFI
boundary -- camelCase means exactly "this identifier is foreign").
`canon test` declarations are no exception -- a test is a result
newtype of `TestResult` named for what it asserts
(`SumAddsOperands = TestResult` plus its `Unit => SumAddsOperands`
constructor). There is no third class: no SCREAMING_CASE constants, no
leading underscores with special meaning.

## Keywords

There are none. Every word in a Canon program is an identifier; the
grammar is carried entirely by punctuation (`=`, `=>`, `->`, `<-`, `.`,
`?`, `+`, `*`, `^`, and the bracket pairs). One name is reserved without
being a keyword: no declaration may be named `Self` (the compiler uses
it internally to normalize constructors), exactly as an entry may not
be named `main`.

There is no `let`, `if`, `else`, `match`, `while`, `for`, `return`,
`async`, `await`, `pub`, `mod`, or `use` (an import is `Name <- path`
at the top of a file -- [Modules and Packages](./modules.md#imports)).
There is also no `extern` and no `bindings` keyword: the grammar has zero packaging or FFI vocabulary,
and a [binding file](./compilation.md) is recognized by its shape and
path alone. The absences are deliberate; [The Philosophy](../philosophy.md)
lists what replaces each.

## Literals

| Literal | Example | Desugars to |
|---|---|---|
| Integer | `123` | `Int(123)` |
| Float | `1.5` | `Float(1.5)` |
| String | `"abc"` | `String("abc")` |
| JSON object/array | `{"a":1}`, `[1,2]` | `Json` value ([Expressions](./expressions.md#json-literals)) |
| HTML element | `<div>{x}</div>` | `Html` value ([Expressions](./expressions.md#html-literals)) |

## String Escape Sequences

| Sequence | Meaning |
|---|---|
| `\\` | backslash |
| `\"` | double quote |
| `\n` | newline (LF) |
| `\r` | carriage return |
| `\t` | horizontal tab |
| `\0` | null byte |
| `\xNN` | ASCII byte by hex value (2 digits, `00`-`7F`; use `\u` for non-ASCII) |
| `\uNNNN` | Unicode scalar (4 hex digits) |
| `\UNNNNNNNN` | Unicode scalar (8 hex digits) |

An unrecognised escape (e.g. `\q`) is a **compile-time lexer error**, as
is a `\xNN` escape outside `00`-`7F` (a `String` is always valid UTF-8,
so a lone non-ASCII byte can't be spelled as a single escape).
There are no raw string literals.

A `String` is a byte sequence interpreted as UTF-8. Indexing (`byteAt`) yields
bytes, not code points, as an `Option<Byte>`: `None` past either end. Higher-level text operations are stdlib
constructors, not language built-ins.

Strings carry the same comparison surface as `Int` -- `eq`, `ne`, `lt`,
`le`, `gt`, `ge` -- one spelling for comparison regardless of type.
Order is byte-wise lexicographic, shorter-first on a shared prefix
(`"app" -> lt("apple")` is `True`): the same order the compiler
enforces on declarations, now available to programs.

## No Comments

There is no comment syntax. `//`, `/* */`, and `#` are all **lexer
errors** with a source span. Documentation belongs in types and names;
prose belongs outside the source file.

## Statement Separation and Layout

- A function body is a **newline-separated sequence of expressions**.
  There are no semicolons.
- An expression may span multiple lines when the continuation is
  syntactically unambiguous (e.g. a pipeline whose next line begins
  with `->`).
- Layout is **canonical**: `canon check --fix` defines the one accepted
  formatting, and `canon check` / `canon run` refuse files that deviate
  from it. Formatting is part of the language surface, not a style
  choice. The formatter also sorts everything the
  [ordering rules](./ordering.md) cover, so it is the auto-fixer as
  well as the pretty-printer.
