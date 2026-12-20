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

A call applies one PascalCase name to an input product. `Name(a * b)`,
`a.Name(b)`, and `a -> Name(b)` denote the *same* call (the receiver is
one component like any other -- [Commutative
Calling](./functions.md#commutative-calling)), so `canon check --fix`
rewrites them to one canonical form, backstopped by the checker.

**Values flow through pipes; literals are born in the parens:**

```text
Greeting("hi")                    # not  "hi" -> Greeting
Name("toto") -> Display          # the construction flows into the next step
value -> Person(30)              # a computed value pipes; the literal rides
list -> Take(n)                  # computed values always pipe
```

The full rule, case by case:

- **A computed first input pipes**, and the rest ride in the parens:
  `B(A)` with a computed `A` becomes `A -> B`.
- **A lone scalar literal never pipes into a construction** --
  `"hi" -> Greeting` is rewritten to `Greeting("hi")`, `42 -> Show` to
  `Show(42)`. A chain then *starts* with that construction and
  *continues* with `->`: `Path("./data.json") -> File -> Read? -> String`.
- **Wrapping a literal in its own primitive constructor is ceremony** --
  `Int(3)`, `String("foo")`, `Float(1.5)` unwrap to the bare literal.
  Cross-kind construction (`String(42)` decimal rendering, `Int("42")`
  parsing) is a real conversion and stays.
- **Builtins keep the pipe** -- `Sum`, `Print`, `Joined`, and the rest of
  the [builtin vocabulary](../reference/builtins.md) have no prefix call
  form, so `1 -> Sum(2)` and `"hello" -> Print` stay pipes.
- **Zero-input calls stay prefix** -- `Now()`, `Map<String, Int>()`, `None()`.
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

  The same `* X` opens a dispatch arm only in the parenthesis that
  follows `->` directly, never in an argument list.
- **`List(...)` keeps its elements**: `List(1 * 2 * 3)` is left as
  written.
- **Operand order is never reordered** ([Ordering
  Rules](./ordering.md#where-it-applies)): the pipe receiver is the first
  operand (`0 -> Difference(5)` is -5) and literal operands keep their
  written order. Only an all-computed input list, where every operand
  carries its type syntactically, is sorted before the first pipes.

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

Evaluation order *among sibling operands* of one call or product
construction is chosen by the compiler, never by the writer, so a
`--fix` sort never changes what a program does. Effects that must
happen in order belong in a pipeline or on separate lines.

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

The parentheses group the arms; they declare no arguments.

Rules:

- Each arm is a lambda whose single parameter is one variant type; arms
  are separated by `*`. The leading `*` on the first arm is optional.
  `Unit` and a product have no variants to branch on; only a
  [binding dispatch](#binding-dispatch) takes them.
- Arms must appear in the union's **variant order** (alphabetical), and
  every variant must be handled; there is no wildcard arm.
- Dispatch is an expression; all arms must produce the same type.

### Arm Types

- **In return position** -- the last expression of a function, lambda,
  or arm body -- **arms elide their type** and take the enclosing
  declaration's return type. An annotation restating it is a format
  error (`--fix` strips it), and one restating it through an alias chain
  (`=> Unit` inside a `Unit => Program` entry) is a checker error.
- **Anywhere else** -- a non-final body line, mid-chain -- the arm
  spells its type: `* Pattern => Type { … }`; an elided arm there is a
  checker error.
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

A variant with no payload (`True`, `None`) binds nothing.

Dispatch also follows newtype alias chains: given
`MessageContent = Option<Content>`, a `MessageContent` value dispatches
on `(None, Some<Content>)` directly.

**Shadowing.** Inside the arm body a binding shadows any outer
component of the same type name: over a `Result<String, E>`, `String`
in the `Ok<String>` arm is the payload. To use both, give the outer one
a newtype before dispatching.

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


### Binding Dispatch

A dispatch with a **single arm naming the scrutinee's own type** always
matches and binds the scrutinee, evaluated once, under that name: the
one way to use a computed value twice.

```canon
Unit => Program {
    3 -> Sum(4) -> (
        * Int => Unit {
            Int
                -> String
                -> Print
            Int
                -> Product(Int)
                -> String
                -> Print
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
  would let more than one continue: with `Error => String`, an
  `Err<Error>` leaves `Unit => Program` as `Err<String>`. A declaration
  returning `Result<Notes, Error>` still lets `Ok<Execute>` continue,
  whatever `Execute => Notes` there is.
- **Exactly one variant continues.** When the return type can receive
  all but one, that one continues. When it can receive every variant,
  the next step decides: the one variant whose payload it takes
  continues (at the end of a body, the body's type is the next step; a
  statement's dropped value takes only `Unit`).
- Anything else — two variants left over, or nothing to decide between
  them — is a checker error: dispatch on the value instead.

```canon
Unit => Program {
    Path("notes.txt")
        -> File
        -> Read?
        -> String
        -> Print
    Ok()
}
```

Here `Err<IoError>` leaves into `Program`'s `Err<String>`, and
`Ok<Read>`, which `Program` cannot receive, continues. The same `?` in a
declaration returning `Option<T>` is an error. A `?` cannot leave a
lambda.

## Literals With Holes

Three literal forms carry interpolation — the backtick **format
string**, the **JSON** literal, and the **HTML** literal. They share one
rule set:

- A hole `{...}` holds an arbitrary Canon expression, converted through
  the family named for the target: `-> String` in a format string,
  `-> Encoded` (`Encoded = Json`) in JSON, `-> Escaped` (`Escaped = Html`)
  in HTML.
- `{{` and `}}` escape literal braces.
- Literal holes (`{42}`, `{"a"}`) fold to static text at parse time.
- **The literal is the only spelling of a static document**: feeding
  `Json("…")` or `Html("…")` a static string the literal can express is
  a checker error; those constructors are for strings built at runtime.
- **Holes break like code**: past the width limit a hole opens onto its
  own indented lines, the braces glued to the text around them:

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

`canon check --fix` folds a `Joined` chain containing literal text into
a format string (`"<" -> Joined(x) -> Joined(">")` becomes `` `<{x}>` ``);
an all-computed chain keeps the pipe, since `Joined` is also list
concatenation. A backtick string with no holes becomes a plain one.
``\` `` escapes a backtick; `\n` / `\t` / `\\` / `\u….` work as in a
double-quoted string, and a format string may span source lines.

A format string needs no prelude, so it works in every world.

### JSON Literals

Object and array literals produce `Json` values (`Json = String`).

```canon
Label = Json

Int => Label {
    {"answer":Int,"doubled":Int -> Product(2),"ok":True()}
}
```

A fully static literal is a constant and works in every world. Layout
is canonical: no spaces after `:` or `,`. A `Float` member renders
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

Holes work in attribute values too (`<button data-msg="{Msg}">`).
`Html = String` is a prelude type, and HTML literals power the [web
target](../reference/web-target.md)'s view.
