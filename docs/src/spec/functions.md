# Functions

## Declaration

Every callable is a **constructor**, named after the type it produces.
The declaration arrow is `=>`; writing `->` at a declaration site is a
parse error (`->` is the value-level pipe -- see
[Expressions](./expressions.md)). The anonymous form needs no name of
its own, because the return type *is* the name:

```text
Components => ReturnType {
    body
}
```

The components form a **product**: the input is a product type, written
with the same `*` used everywhere else. There are no commas, no
parameter names, no defaults:

```canon
Greeting = String

Line = String

Name = String

Greeting * Name => Line {
    Greeting -> Joined(Name)
}
```

The anonymous arrow is the **only** bodied declaration form. A named
declaration whose name is the constructed type is rewritten to it by
`canon check --fix` (`Url = (String) => Result<Url, InvalidUrl>` becomes
`String => Result<Url, InvalidUrl>`):

- A bodied declaration's name must be the **type it constructs**
  (modulo `Result`/`Option`/`Future` peeling and newtype chains);
  anything else (`Frobnicated = (Int) => Int`) is a checker error.
- An arrow that constructs one of its own inputs is a **command**, and
  takes exactly one other input, its **message**: a type declared for
  the operation, holding its arguments. `Insert = Key * Value` plus `Map * Insert => Map { ... }`. A
  message is a declared, non-primitive type that is not a part of the
  value it applies to (`Key` is a part of `Map`, so `Map * Key => Map` is
  an error); a message with no payload is a `Unit` newtype (`Clear =
  Unit`). Exact-name comparison only: a newtype input flowing into its
  base type's constructor (`Rest = Map` into a `Map` constructor) is a
  different type and an ordinary constructor.

The name must be PascalCase: a camelCase declaration is a checker error
everywhere except [binding files](./compilation.md).

- Components follow the [alphabetical rule](./ordering.md):
  `Greeting * Name => Line` is legal, `Name * Greeting => Line` is a
  compile error.
- Components must be distinct types ([Types §
  Products](./types.md#products)), each referenced in the body by **its
  type name**.
- A nullary constructor is `Unit => X`, called as `X()`.

## Commutative Calling

At the call site, **any component may pipe in on the left of `->`**;
the rest ride in the parentheses:

```text
Greeting("hi ") -> Line(Name("ada"))
Name("ada") -> Line(Greeting("hi "))
```

Both are the same call: the piped position is not privileged. For
arities above two, the remaining components are passed as a product
value:

```canon
0 -> Digits(Pos(1) * String)
```

### Applying a Message

A command is reached only through its message: the value pipes into the
message, and what rides in the parentheses builds it.

```text
Map<String, String>() -> Insert(Key("a") * Value("1")) -> Remove("a")
todos -> Clear
Node.Rest -> Insert(Insert)
```

`map -> Insert(…)` applies `Map * Insert => Map` to `map`, typed as the
command's return type. A value that already is the message passes
through, as in a recursive body. Constructing the receiver's type around the
message (`map -> Map(Insert(…))`) is an error: one spelling.

### The Binding Rule

Commutative calling is a *syntactic* freedom, never a semantic
ambiguity. Arguments (including the receiver) bind to components by:

1. **Exact type match binds first.** A value typed `OtherUser` binds
   only the `OtherUser` component.
2. **Substitutability resolves what remains.** A bare `User` flows into
   an alias-compatible slot (`OtherUser`) only when exactly one
   unfilled component accepts it. Compatibility runs along one alias
   chain: a newtype fills a slot of a type it wraps, and a base value a
   slot of its newtype, but a sibling (`Tag` for `Attr`, both `String`)
   fills neither.
3. **Anything else is a compile error.** If two same-typed bare values
   could each fill two alias-related slots, the call is ambiguous:
   write `alice -> Ord(OtherUser(bob))`, not `alice -> Ord(bob)`.

**Repeated components bind positionally.** For `User^2 => Merged`, the
piped value fills `.1` and the remaining arguments fill `.2` onward in
the order written; commutative reordering does not apply.

## Lambdas

One-off operations are lambda literals with a **full signature** (there
is no inference), passed wherever a matching function type is expected:

```canon
Numbers = List<Int>

Tripled = List<Int>

Numbers => Tripled {
    Numbers -> List((Int) => Int { Int -> Product(3) })
}
```

A lambda is a declaration with its parentheses kept and no top-level
name; its body reads the values around it by their type names.

### Function Types

A declaration takes a lambda through an input whose type is a
**function type**, named like any type: `Keep<T> = (T) => Bool`. A
lambda fills it by its signature, and piping a value into the input
applies it -- the value piped in is the function's first input, the
arguments its others:

```canon
Keep<T> = (T) => Bool

Threshold = Int

<T>(Keep<T> * List<T>) => List<T> {
    List
        -> Folded(
            List()
            * (List<T> * T) => List<T> {
                T -> Keep -> (
                    * False { List }
                    * True { List -> Append(T) }
                )
            }
        )
}

Threshold => Program {
    List(1 * 5 * 3 * 8)
        -> Keep((Int) => Bool { Int -> Gt(Threshold) })
        -> Length
        -> Print
    Ok()
}
```

`list -> Keep(…)` hands the lambda over and `T -> Keep` applies it;
`rest -> Keep(Keep)` passes it along. A function type's
only values are lambdas, and a lambda is only ever handed to a call: a
function type inside another type, a return type or a type argument is
a checker error, and so is a lambda nothing receives. The compiler
specializes each declaration for each lambda it is handed.

## Operations Have No Names

There is no trait system and no shape declaration: a body-less
signature is a function type, never a type family to implement. One
name shared across many receivers is a **result newtype plus a family
of anonymous arrows** -- `Length = Int` is declared by `Map`, `Set`,
`String`, and `List` alike, each contributing its own `… => Length`,
and the structural merge makes them one type. Literal holes convert
through such families too (`Encoded`, `Escaped`).

## The Entry Point

A module becomes a runnable program when **exactly one** anonymous
arrow returns a world type. Entries have no name: selection is by
signature ([Compilation § Worlds](./compilation.md#worlds)), and a
literal `main` is a checker error. The CLI entry `Unit => Program`
(`Program = Result<Unit, String>`) ends `Ok()`; an `Err` it ends on, or
that a `?` lets out, prints its message and exits 1. `Args()` reads
`argv` from any body, and `Exited(n)` exits with an exact code. The
HTTP entry is `Request => Response` or `Request => Result<Response, _>`.

The browser [web target](../reference/web-target.md) is selected by a
**triple**: `Model => Html` (the view, the sole one with a user-type
receiver), `Unit => Init` (`Init` a model-alias marker), and
`Model * Msg => Model` (the model's one command, `Msg` its message).

Rules the compiler enforces:

- Two arrows returning a world type: compile error (ambiguous
  entry). **Helpers must return ordinary data**, never `Response`.
- Mixed worlds in one module: compile error; a component exports
  exactly one world.
- Zero matches: the module is a library; built, a component exporting
  its constructors ([Publishing a library](../reference/deploying.md#publishing-a-library)).

Every result newtype `X = TestResult` with a `Unit => X` constructor is
a test under `canon test` ([Testing](../tour/testing.md)).

## Declaration Order

Declarations in a file are alphabetical, the entry exempt ([Ordering
Rules](./ordering.md)); unreachable ones are [dead
code](./types.md#dead-code), an error.
