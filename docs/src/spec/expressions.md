# Expressions and Dispatch

## Precedence

Type-level, tightest first:

1. `T^N`: postfix repetition
2. `T<...>`: generic application
3. `*`: product
4. `+`: union

So `A + B * C^3` parses as `A + (B * (C^3))`.

Expression-level, tightest first:

1. `.`: field access (and FFI binding calls — the one place `.`
   still executes, because camelCase means *foreign*)
2. `()`: application
3. `?`: postfix propagation
4. `*`: value-level product (only inside a constructor argument)

So `user.Birthday.String?` is `((user.Birthday).String)?`.

## Construction vs Observation

Field names and constructors are both PascalCase, so the dot syntax
needs one disambiguation rule, and it is the parentheses:

- `user.Birthday`: **field access**, reads the `Birthday` component.
- `user.Birthday()`: **constructor call**, calls `Birthday` with `user`
  as the receiver, producing a new value.

`()` signals *producing*; its absence signals *observing*. In type
position (signatures, dispatch patterns) a bare PascalCase name is
always the type.

## Canonical Call Form

A call applies one PascalCase name to an input product. The three
spellings -- `Name(a * b)`, `a.Name(b)`, and `a -> Name(b)` -- denote the
*same* call. The receiver is not privileged: it is one component of the
input product like any other, and which component it is follows from its
type (see [Commutative Calling](functions.md)), not from where it was
written. Since the choice between them is discretionary, the compiler
picks one canonical form and `canon check --fix` rewrites the rest to it,
backstopped by the checker -- the same instrument that enforces
alphabetical ordering.

**Values flow through pipes; literals are born in the parens.**

The pipe carries a value that already exists -- a parameter reference, a
prior result. A scalar literal (string, int, float, backtick)
springs into existence at the call site, so it rides inside the call
instead of pretending to flow:

```text
Greeting("hi")                    # not  "hi" -> Greeting
Name("toto") -> Display          # the construction flows into the next step
value -> Person(30)              # a computed value pipes; the literal rides
list -> Take(n)                  # computed values always pipe
```

The full rule, case by case:

- **A computed first input pipes**, and the rest ride in the parens:
  `a -> Name(b)` reads as "apply `Name`, which already carries `b`, to
  `a`" -- a partial application fed the flowing value. `B(A)` with a
  computed `A` is never canonical: it becomes `A -> B`.
- **A lone scalar literal never pipes into a construction** --
  `"hi" -> Greeting` is rewritten to `Greeting("hi")`, `42 -> Show` to
  `Show(42)`. A chain then *starts* with that construction and
  *continues* with `->`: `Path("./data.json") -> File -> Read? -> String`.
- **Wrapping a literal in its own primitive constructor is ceremony** --
  `Int(3)`, `String("foo")`, `Float(1.5)` unwrap to the
  bare literal (which already desugars to exactly that construction),
  the same way a hole-less backtick string collapses to a plain one.
  Cross-kind construction (`String(42)` decimal rendering, `Int("42")`
  parsing) is a real conversion and stays.
- **Builtins keep the pipe** -- `Sum`, `Print`, `Joined`, and the rest of
  the compiler's builtin vocabulary are receiver-oriented machine
  operations, not constructions; they have no prefix call form, so
  `1 -> Sum(2)` and `"hello" -> Print(Stdout)` stay pipes. The set shrinks as
  builtins migrate to stdlib newtypes (`Maximum(3 * 5)` already
  constructs).
- **Zero-input calls stay prefix** -- `SystemClock -> Unix -> Now`, `Map<String, Int>()`, `None()`.
- **Lines hold 100 columns.** Past that, a chain breaks before each
  `->`, a call's arguments open onto their own lines, a lambda's body
  breaks like a declaration's, and a dispatch's arms each take a line.
  A lone literal never moves: there is nothing in it to break at.
- **A wide argument wraps, one component per line.** A `*`
  continuation may open a line inside a call's parentheses; the
  formatter puts it there when the single line would overflow, and
  leaves it inline when it fits. Each component is formatted as an
  expression of its own, so a chain or a lambda inside it breaks too:

  ```text
  Model.Jobs
      -> Model(
          Model.Resume
          * Model.Stage
          * Msg -> Payload -> WantedPlace
      )
  ```

  The same `* X` opens a dispatch arm, but the two never meet: arms are
  read from the parenthesis that follows `->` directly, never from an
  argument list. Without this, a product built from more than a few
  components had no multi-line spelling at all -- the one place line
  length was unbounded, which matters most where a model rebuild
  restates every component and the semantic diff between two arms is a
  single term.
- **`List(...)` keeps its elements** -- a list is an ordered sequence, not
  a subject-bearing call, so `List(1 * 2 * 3)` is left as written.
- **Operand order is positional and never reordered.** The pipe receiver
  is always the first operand (`0 -> Difference(5)` is -5), and literal
  operands keep their written order. Where written order would decide a
  binding -- two untagged values competing for slots that share an
  underlying type -- the construction is a compile error requiring the
  tags ([Types § Products](./types.md#products)), whether the slots are
  a product type's fields (`Node`'s `Key` and `Value`) or a
  constructor's input components (`Int * Width => Padded`, called as
  `5 -> Padded(Width(4))`). Where order genuinely *is* the meaning, the
  input is a repetition (`Int^2 => Gt`), which binds positionally and is
  exempt. So reshuffling accepted operands never changes meaning. Only an
  all-computed input list (where every operand carries its type
  syntactically) is sorted for determinism before the first pipes.

Because the spellings denote the same call, every rewrite is
semantics-preserving: the compiler treats a piped call to a type
constructor exactly as the prefix construction `Name(A * rest)`.

## Function Bodies

A body is a newline-separated sequence of expressions; the **last
expression is the return value**. Non-final expressions are evaluated
and discarded; they exist for effects and for `?` propagation. With no
local variables, the way a value threads through several operations is a
method chain:

```canon
Config = Json

File => Result<Config, IoError + MalformedJson> {
    File
        -> Read?
        -> String
        -> Json?
        -> Config
        -> Ok
}
```

## Evaluation Order

**Pipes sequence; operands don't.** The constructs whose order the
writer controls are the sequencing constructs:

- **Body lines** evaluate top to bottom.
- **Pipeline stages** evaluate strictly left to right: in
  `a -> F(b) -> G`, each stage runs only after its input completes.

Evaluation order *among sibling operands* of a single call or product
construction is the **canonical order** -- deterministic, chosen by
the compiler, never by the writer. This is the ordering rule applied
to time: operand order is not discretionary spelling (`canon check --fix`
may sort an all-computed operand list), so it cannot carry sequencing
intent either, and a `--fix` rewrite can never change what a program
does. Effects that must happen in a specific order belong in a
pipeline or on separate lines, never side by side in one argument
list.

`And` and `Or` on a `Bool` evaluate their argument only when the
receiver leaves the answer open: `False() -> And(x)` and `True() ->
Or(x)` never evaluate `x`. A chain of conditions costs only the
conditions it reaches.

## Dispatch

Dispatch is the language's only branching construct. The scrutinee (a
union value) **pipes into** the arm group with `->`; the arms are its
handlers:

```canon
Ord = Equal
  + Greater
  + Less

Sign = Negative
  + Positive
  + Zero

Ord => Sign {
    Ord -> (
        * Equal { Zero() }
        * Greater { Positive() }
        * Less { Negative() }
    )
}
```

The `->` is the same pipe that carries a value into a constructor: the
scrutinee flows into the dispatch. The parentheses group the arms -- they
isolate the match, they do not declare arguments. (The legacy spelling
`Ord.( ... )` has been retired -- it is now a parse error; `.` no longer
executes anything.)

Rules:

- Each arm is a lambda whose single parameter is one variant type; arms
  are separated by `*`. The leading `*` on the first arm is optional.
  `Unit` and a product have no variants to branch on; only a
  [binding dispatch](#binding-dispatch) takes them.
- Arms must appear in the union's **variant order** (alphabetical), and
  every variant must be handled; there is no wildcard arm.
- Dispatch is an expression; all arms must produce the same type.

Algebraically, dispatch is the isomorphism

```
(A + B + C) -> R  ~=  (A -> R) * (B -> R) * (C -> R)
```

made literal: a sum value applied to a product of handlers.

### Arm Types

An arm's type is fully determined wherever the dispatch is a **return
value** -- the last expression of a function, lambda, or arm body --
so spelling it there is ceremony, and the elided form above
(`* Equal { … }`) is canonical:

- **In return position, arms elide their type**; each elided arm takes
  the enclosing declaration's return type. An explicit annotation that
  restates that type is a format error (`canon check --fix` strips it),
  and one that restates it *through an alias chain* (`=> Unit` inside a
  `Unit => Run` entry, `=> TestResult` inside a test newtype's
  constructor) is a checker error directing to the elided spelling --
  the same rule, backstopped where the purely syntactic formatter
  cannot see aliases.
- **Anywhere else** -- a dispatch on a non-final body line, or nested
  mid-chain -- there is no context type to elide into, so the arm
  spells its type: `* Pattern => Type { … }`. An elided arm outside
  return position is a checker error.
- An annotation that genuinely *differs* from the context type (an arm
  producing a compatible newtype) survives in either position.

### Payload Binding

When a variant carries data, the arm body sees the payload under a
name determined by the pattern:

- **Stdlib containers** (`Ok<T>`, `Err<E>`, `Some<T>`): write the type
  argument explicitly; it binds the *unwrapped* value.

```canon
Message = String

Outcome = Result<String, IoError>

Outcome => Message {
    Outcome -> (
        * Err<IoError> { IoError }
        * Ok<String> { String }
    )
}
```

- **User-defined variants** with their own definition (`Branch = Left *
  Right * Value`): write just the variant name; the matched value is in
  scope under that name, fields accessible through it.

A variant with no payload (`True`, `None`) binds nothing: its arm is
the whole of what it says, and a value of it is built as `True()`.

Dispatch also follows newtype alias chains: given
`MessageContent = Option<Content>`, a `MessageContent` value dispatches
on `(None, Some<Content>)` directly.

**Shadowing.** An arm binding is an ordinary lexical binding: inside
the arm body it shadows any outer component of the same type name. A
function that already has a `String` component and dispatches over a
`Result<String, E>` sees the *payload* as `String` inside the
`Ok<String>` arm. When both values are needed in the same arm,
disambiguate the outer one with a newtype alias before dispatching,
the same rule as same-typed parameters.

### Literal Dispatch

Dispatch extends to **equality dispatch on `String` and `Int`**
scrutinees: arms are literals, and the final arm is a **mandatory
catch-all** naming the scrutinee's type:

```canon
String => String {
    String -> (
        * "/notes" { "index" }
        * "/notes/1" { "note one" }
        * String { `not found: {String}` }
    )
}
```

Rules:

- The scrutinee must be `String` or `Int`, directly or through a
  newtype alias chain (`Path = String` dispatches with a `(Path)`
  catch-all).
- Literal arms can never be exhaustive, so **totality comes from the
  catch-all**: it is required, and it is always the last arm.
- An arm may match several literals, joined by the union's `+`:
  `* "Absolute" + "Abstract" { True() }` runs for either.
- Literal arms follow canonical order (alphabetical for strings,
  ascending for ints): the literals inside an arm, and the arms by their
  first literal. A literal appearing twice in a dispatch is a compile
  error. `canon check --fix` sorts both automatically.
- Inside every arm body (including literal arms) the scrutinee value is
  in scope under its type name, exactly like a bound payload.

Nested dispatch composes: dispatch on a union, then literal-dispatch
the payload inside an arm. This is the shape of every HTTP route table.

### Binding Dispatch

A dispatch with a **single arm naming the scrutinee's own type** always
matches: nothing is compared, and the arm binds the scrutinee under
that name for the body. With no local variables, this is the one way
to use a computed value twice -- the value gets a name the same way
every dispatch arm binds one, and the name is its type:

```canon
Stdout => Run {
    3 -> Sum(4) -> (
        * Int => Unit {
            Int
                -> String
                -> Print(Stdout)
            Int
                -> Product(Int)
                -> String
                -> Print(Stdout)
        }
    )
    Ok()
}
```

- Works on **any** scrutinee type: primitives, newtypes, products, and
  unions (`map -> ( * Map => Report { ... } )` binds the whole union
  value without dispatching its variants).
- The arm must name the scrutinee's type, directly or through its
  newtype alias chain; any other single-arm pattern is a checker
  error. A single *variant* arm is not a binding dispatch -- it falls
  under the union rules and fails exhaustiveness.
- The scrutinee is evaluated exactly once, before the body runs; inside
  the body it is in scope under the arm's pattern name, exactly like a
  literal dispatch's catch-all binding.

## The `?` Operator

Postfix `?` is a dispatch the types write for you. `x?` dispatches on
the union `x` carries; one variant continues down the chain with its
payload, and every other variant leaves the enclosing declaration as its
return value. Which is which is read off the types, never off names —
`Result` and `Option` are unions like any other:

- **A variant leaves when the return type can receive it**: the return
  type's union has a variant of the same name whose payload the leaving
  payload reaches along its alias chain (`Err<IoError>` leaves into
  `Err<String>`, since `IoError = String`), or names among an inline
  union's members (`Err<IoError>` leaves into `Err<IoError +
  MalformedJson>`: error unions widen without ceremony).
- **A variant without a payload also leaves through a constructor the
  return type declares from it**: with `None => Even { False() }`, a
  `None` leaves an `Even`-returning declaration as `False()`, so a
  lookup chain stays flat where it would otherwise nest a dispatch per
  step.
- **A payload the return type holds as another type leaves through the
  constructor between them**, when the variants that leave as they are
  would let more than one continue: with `Error => String`, declared or
  [derived](./types.md#showing-a-value), an `Err<Error>` leaves
  `Unit => Run` as `Err<String>`. A declaration
  returning `Result<Notes, Error>` still lets `Ok<Execute>` continue,
  whatever `Execute => Notes` there is. Under the same condition, a
  payload also leaves relabelled as a newtype of itself (`Err<String>`
  into `Err<MalformedJson>`, with `MalformedJson = String`, so
  `-> ByteAt(1) -> Required("empty")?` reports a missing byte as the
  declaration's own error), or as the whole return value through a
  constructor that builds exactly the return type from it: with
  `MalformedJson => Todos { List() -> Todos }`, `Load -> Json? ->
  Todos?` reads a list or falls back to an empty one.
- **Exactly one variant continues.** When the return type can receive
  all but one, that one continues. When it can receive every variant,
  the next step decides: the one variant whose payload it takes
  continues (at the end of a body, the body's type is the next step; a
  statement's dropped value takes only `Unit`).
- Anything else — two variants left over, or nothing to decide between
  them — is a checker error: dispatch on the value instead.

```canon
Stdout => Run {
    Path("notes.txt")
        -> File
        -> Read?
        -> String
        -> Print(Stdout)
    Ok()
}
```

Inside `Unit => Run` (`Run = Result<Unit, String>`), `Read?`
on a `Result<Read, IoError>` lets `Err<IoError>` leave — `Run` has
`Err<String>` — and `Ok<Read>` continue down the chain: `Run` has no
`Ok<Read>` to receive it. The same `?` in a declaration returning
`Option<T>` is an error: neither variant has a place to go.

`Option<T>` and `Result<T, E>` are deliberately distinct: `None` means
*absent*, `Err` means *failed*. A `?` cannot leave a lambda.

## Literals With Holes

Three literal forms carry interpolation — the backtick **format
string**, the **JSON** literal, and the **HTML** literal. They share one
rule set:

- A hole `{...}` holds an arbitrary Canon expression, converted through
  the family named for the target: `-> String` in a format string,
  `-> Encoded` (`Encoded = Json`) in JSON, `-> Escaped` (`Escaped = Html`)
  in HTML. A hole is a piped construction; interpolation is construction
  all the way down.
- `{{` and `}}` escape literal braces.
- Literal holes (`{42}`, `{"a"}`) fold to static text at parse time, so
  an all-constant literal costs one string constant at runtime.
- **The literal is the only spelling of a static document.** Feeding the
  validating `Json("…")` or `Html("…")` constructor a static string the
  literal form can already express is a checker error -- the parse can
  never fail, so the constructor would be a second way to write the
  literal. Those constructors are for strings built at runtime.
- **Holes break like code.** A hole whose expression would push its line
  past the width limit opens onto its own indented lines -- the braces
  stay glued to the surrounding text, which is content and never moves:

  ```text
  `<td>{
      1 -> Inline(String)
  }</td>`
  ```

  A bare reference (`{Model}`, `{Node.Rest}`) never breaks, and a hole
  inside an indented HTML literal indents from the markup around it, not
  from the code margin.

### Format Strings

Backticks are the opt-in: an ordinary double-quoted string stays inert,
where `{` is just a brace.

```canon
Greeting = String

Report = String

String => Greeting {
    `hello, {String}!`
}

Int => Report {
    `count is {Int}, doubled {Int -> Product(2)}`
}
```

A hole converts through `String` construction -- an `Int` renders as
decimal digits, a `String` passes through. This replaces hand-written
`Joined` chains, and the replacement is enforced: `canon check --fix`
folds a `Joined` chain containing literal text into a format string
(`"<" -> Joined(x) -> Joined(">")` becomes `` `<{x}>` ``). An
all-computed chain keeps the pipe -- `Joined` is also list
concatenation, and only literal text proves the chain builds a string.
A backtick string with no holes is rewritten to the plain-quoted form.
``\` `` escapes a backtick; `\n` / `\t` / `\\` / `\u….` work as in a
double-quoted string, and a format string may span source lines.

Unlike `Json` and `Html`, a format string needs no prelude -- `String`
construction is intrinsic -- so it works in every world, including
`wasi:http/service` handlers.

### JSON Literals

Object and array literals produce `Json` values. The compiler knows
`Json = String` intrinsically and the loader pulls in `canon/Json`
the moment a program uses its machinery (interpolation, the validating
constructor, or the `Encoded` family).

```canon
Label = Json

Int => Label {
    {"answer":Int,"doubled":Int -> Product(2),"ok":True()}
}
```

Static members (strings, numbers, `true`/`false`/`null`, nested static
literals) bake into a constant at parse time, so a fully static literal
imposes no imports and works in every world. Layout is canonical like
all Canon code: no spaces after `:` or `,`. A `Float` member renders
its shortest round-trip decimal; `NaN` and the infinities, which JSON
cannot spell, render as `null`.

### HTML Literals

An HTML literal starts at a `<` immediately followed by a lowercase tag
name -- a position where `<` is never valid Canon, since generic
arguments are PascalCase types -- and spans one root element, closing
tag included. Everything that is not a hole (attributes, quotes, nested
tags, comments, void elements) is raw markup.

```canon
Model = Int

Model => Html {
    <div>
        <h1>Counter</h1>
        <button data-msg="Increment">+</button>
        <span>{Model -> String}</span>
    </div>
}
```

The `Escaped` member selected by a hole's type escapes a `String` or
`Int` and passes an `Html` value through unchanged, so composing
literals never double-escapes:

```canon
Listing = Html

Row = Html

String => Listing {
    <ul>{String -> Row}</ul>
}

String => Row {
    <li>{String}</li>
}
```

Holes work in attribute values too (`<button data-msg="{Msg}">`). The
`ui` package's tag-newtype constructors (`Button`, `Div`, … `= Html`)
are for markup *computed* from values; static structure belongs in the
literal.
`Html` is a prelude type (`Html = String` intrinsically), and HTML
literals power the [web target](../reference/web-target.md)'s `view`.

## Operator and Sigil Glossary

| Symbol | Meaning |
|---|---|
| `+` | union (sum) |
| `*` | product (type-level and value-level) |
| `T^N` | fixed repetition |
| `<T>` | generic parameter |
| `.` | field access — reads a component (dot-*calls* survive only for camelCase FFI bindings) |
| `-> ( )` | dispatch: pipe the scrutinee into an arm group |
| `?` | dispatch where the types decide: one variant continues, the rest return |
| `"..."` | string literal |
| `` `...{expr}...` `` | format string (interpolating) |
| `{"k":v}` / `[v]` | JSON literal |
| `<tag>...</tag>` | HTML literal |
