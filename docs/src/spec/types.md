# Types

Every user-declared Canon type is built by composing a small algebra
over a minimal core. The algebra has three operators, `+` (union), `*`
(product), and `^` (repetition), and two identities.

## The Core

- **`Unit`**: the type with exactly one value; the multiplicative
  identity (`T * Unit == T`).
- **`Never`**: the type with zero values; the additive identity
  (`T + Never == T`).

Together with `+` and `*` these form a type **semiring**, but the
algebra doesn't reach every primitive: `Bool`, `Int`, `Float`, and
`String` are opaque, compiler-supplied types, not composed from `Unit`.
`False` and `True` are `Bool`'s two built-in variants. `Byte` is an
ordinary stdlib newtype of `Int` (`Byte = Int`), used where a value
should read as a one-character `String` (`String(Byte(65))` is `"A"`).

## Unions (`+`)

`A + B` is a value of `A` **or** `B`:

```canon
Ord = Equal
  + Greater
  + Less
```

Variants must be listed in [alphabetical order](./ordering.md). There is
no `enum` keyword. Branching on a union is [dispatch](./expressions.md#dispatch).

## Products (`*`)

`A * B` is a value with an `A` **and** a `B`:

```canon
Birthday = String

User = Birthday * Username

Username = String
```

- Components must be in alphabetical order.
- Components must be **distinct types**: `(User * User)` is a compile
  error. Disambiguate with a newtype (`OtherUser = User`).
- A component is accessed by its type name: `user.Birthday`.
- For repeated or anonymous components (from `^N`), access is by
  1-based position: `byte.1`, `byte.2`.
- **Construction is positionless.** A value binds to the field whose
  type it is, not to the slot it is written in, so
  `User(Username("ada") * Birthday("..."))` and
  `User(Birthday("...") * Username("ada"))` build the same value -- position
  never carries meaning. Because the components are distinct types, each
  value's type selects its field; `canon check --fix` canonicalises the written
  order alphabetically when every input carries its type syntactically
  (a tagged construction, a typed reference). Where two fields share an
  underlying type (`Key = String` and `Value = String` in
  `Node = Height * Key * Left * Right * Value`), tag the values with the newtype --
  `Node(Key("k") * Value("v") * ...)` -- so each still selects its field.
  When types alone cannot decide -- two untagged values competing for
  fields that share an underlying type -- the construction is a
  **compile error** naming the fields to tag: written order never
  silently carries the meaning. A single untagged value stays legal
  when its field is forced (every other same-base field is already
  bound by an exact match).
- **A product piped into its own type is rebuilt.** `scan -> Scan(Prev("q"))`
  is `scan` with its `Prev` replaced and every other field kept: each value
  replaces the field its type selects, by the same rule as construction. A
  value that selects no field, or two values selecting one, is a compile
  error.

## Newtypes

`A = B` (single named type on the right) declares a **newtype**: a
distinct type that wraps `B`. Formally it is a 1-component product, and
the field-access rule applies uniformly:

```canon
Greeting = String

Stdout => Run {
    Greeting("hi").String -> print(Stdout)
    Ok()
}
```

Rules:

- **Operation inheritance.** Functions whose input product mentions `B`
  accept an `A` through the alias chain (`Greeting("hi") -> print(Stdout)`).
  A family member declared on `A` shadows the inherited one. An
  inherited operation is `B`'s, result included: `Unix -> remainder(60)`
  is an `Int`, and a relabel (`-> Second`) names it again.
- **Substitutability.** A value of `A` may be passed where `B` is
  expected, without unwrapping. The reverse also holds at construction:
  `A(b)` wraps a `B`.
- **Distinctness.** For product-membership and disambiguation purposes,
  `A` and `B` are different types.
- **Multi-step chains** unwrap one step at a time: with `A = B` and
  `B = C`, reach the bottom via `aValue.B.C`.

## Repetition (`^N`)

`T^N` is the N-fold product `T * T * ... * T`, accessed positionally
(`rgb.1`, `rgb.2`): the exponent of the semiring reading -- sums,
products, exponents. There is no `T^*`: an unbounded sequence is a
`List<T>`.

A repetition is a type of its own at the top of a definition:

```canon
Channel = Int

Rgb = Channel^3
```

`Rgb(2 * 5 * 8)` builds one, the values filling `.1`, `.2`, `.3` in
the order written, and a body over an `Rgb` reads them back as `Rgb.1`
… `Rgb.3` (`.4` is a checker error). Position *is* the identity of a
component, so a repetition is exempt from by-type construction and from
alphabetical ordering, and `Rgb(255 * 0 * 128)` is as readable as its
domain. Use it where order is the honest semantic -- colour channels,
coordinates (`Point = Float^2`), address octets; where components mean
different things, name them (`User = Birthday * Username`). Nested
inside a product or a union a repetition has no name to construct or
read through, so `Pixel = Channel^3 * Alpha` is an error: give the
repetition its own name and use that.

The same shape is a **constructor input**: `ord = Int^2 => Order` binds two
positional `Int` components, reached as `Int.1` / `Int.2` in the body
(a bare `Int` reference is an error), and bound positionally at call
sites (`3 -> ord(5)`: the receiver is `.1`). See [Functions § The
Binding Rule](./functions.md#the-binding-rule) and the stdlib's `ord`
for the reference use. A count below 2 is an error either way: `T^1`
is a plain `T`.

`List<T>` is itself compiler-supplied, not derived from `T^*` --
`List(...)` is its value-level constructor, and `T` is any type: a
scalar, a string, a product, a union, another list. Its vocabulary
(`folded`, `first`, `at`, `joined`, `length`, `take`,
`skip`, `reverse`, `sort`, `append` and `filter`, and `List((T) => U { … })`) is listed on the
[Builtins](../reference/builtins.md) page. Indexing is **1-based** everywhere
(`list -> at(1)` is the first element, `string -> byteAt(1)` the first
byte): one origin, matching positional product access `.1`.

## Generics

Types may be parameterized with angle brackets. For the
compiler-supplied types (`List<T>`, `Option<T>`, `Result<T, E>`,
`Future<T>`, `Stream<T>`), type arguments are the one thing the
compiler fills in from a call site's declared argument types
(`List(1 * 2) -> List(f)` instantiates `T = Int`) — signatures
themselves are always written in full ([No Signature
Inference](#no-signature-inference) is about signatures, not type
arguments).

User declarations take parameters the same way, on both typedefs and
constructor arrows:

```canon
Box<T> = T

Same<T> = T

<T>(T) => Same<T> {
    T
}

Stdout => Run {
    Box(42)
        -> String
        -> print(Stdout)
    Same("echo") -> print(Stdout)
    Ok()
}
```

- Parameters are PascalCase (a `<` followed by a lowercase letter opens
  an HTML literal), pairwise distinct, and may not shadow a declared
  type.
- **Arguments are written where nothing else gives them.** A call
  takes its type arguments from the values it is handed — the value
  piped in and the arguments — by matching them against the callee's
  inputs through their aliases: `Box(42)` is a `Box<Int>`,
  `store -> insert("a" * 1)` binds `K` and `V` from `store`'s type,
  and `map -> length` reaches `length<K, V> = Map<K, V> => Int`, whose
  result carries no parameter at all. What the values cannot
  give is written, and written in full: a root with nothing handed
  (`Store<String, Int>()`) and every signature. Writing arguments the
  values give is an error — one spelling per call.
- **A family shares its parameter names.** Inside a generic body, a
  bare reference to a sibling declaration — the zero-data variant, a
  result newtype, the recursive call — resolves each of the sibling's
  parameters through the enclosing declaration's binding by name
  (`Rest<K, V> = Store<K, V>`; an insertion body writes `Store`,
  `Entry`, `Rest` bare).
- **A generic-typed value keeps its written name.** An input, an arm
  or a field of type `Map<String, Int>` is still named `Map` in the
  body, and a dispatch arm fills its arguments from the value it
  tests (`* Some<Value> { Value }` on an `Option<Value<String>>`).
- **Instantiation is expansion.** Each distinct application mints a
  concrete copy of the declaration (and, transitively, of everything
  it references) with the parameters substituted; the copy is ordinary
  Canon, checked in full — a generic body is checked through its
  instantiations, and codegen only ever sees concrete types. Two
  instantiations are two distinct types: `Store<String, Int>` and
  `Store<Int, String>` coexist with separate variants and layouts.

A bound requires a family member taking the argument at instantiation.
The prelude’s `<K: ord>` also requires a [total preorder](../reference/sorting.md).
Without a bound, each instantiation checks the operations used.

## Recursive Types

Recursive definitions are legal and **boxed automatically**:

```canon
Branch = Left * Right * Value

Left = Tree

Right = Tree

Tree = Branch + Leaf

Value = Int
```

There is no user-visible `Box<T>`; the compiler chooses the indirection.

The stdlib's `Map` and `Set` (`canon/Map`, `canon/Set`) are
recursive unions in exactly this shape -- `Map<K, V> = Empty +
Node<K, V>` with `Node<K, V> = Height * Key<K> * Left<K, V> *
Right<K, V> * Value<V>` and `Left<K, V> = Map<K, V>` (likewise
`Right`), a balanced binary tree -- and double as reference code for
the pattern.

## Validated Constructors

By default every type `T` has a total constructor `T(inner)`. A file may
replace it by declaring the **anonymous constructor arrow** for the
type:

```canon
Url = String

String => Result<Url, InvalidUrl> {
    String -> length -> gt(0) -> (
        * False { String -> InvalidUrl -> Err }
        * True { String -> Ok }
    )
}
```

(The named spelling `Url = (String) => …` repeats the name the
signature already carries; `canon check --fix` rewrites it to the arrow.)

- If a constructor is declared, it *is* the constructor; the implicit
  total one is gone.
- The signature is unconstrained: total (`=> Url`), fallible
  (`=> Result<Url, E>`), or optional (`=> Option<Url>`).
- Call sites keep ordinary constructor syntax (`Url("...")`), but the
  expression's type is the constructor's return type, so a fallible
  constructor forces `?` or dispatch at every use.
- A product's parts always build it, so a constructor cannot take
  exactly them: a product is checked from another type (`Draft =>
  Result<Row, E>`, `Draft = Low * Title`), or part by part.
- External callers cannot bypass it: only functions declared in the same
  file as the type may touch the raw inner representation. This is the
  language's entire encapsulation story; see
  [visibility](./modules.md#visibility).

## Conversions

**Conversion is construction.** There is no `parse` / `toString` /
`from` / `into` family -- converting a value to type `T` is spelled as
constructing a `T`, because it is one:

```canon
Stdout => Run {
    String(42) -> print(Stdout)
    Int("42")? -> print(Stdout)
    Int(2.9) -> print(Stdout)
    Byte(65)
        -> String
        -> print(Stdout)
    List(1 * 2)
        -> Json
        -> print(Stdout)
    Ok()
}
```

This prints `42` (decimal rendering; `String(2.5)` and `String(True())`
render the same way), `42` (parsing returns `Result<Int, MalformedInt>`,
unwrapped by `?`), `2` (a `Float` truncates toward zero), `A` (a `Byte`
renders as its character), and `[1,2]` (a list as a JSON array).

- Infallible conversions return the target type; the function's name
  *is* its return type, so it cannot lie about what it produces.
- Fallible conversions are [validated
  constructors](#validated-constructors) returning `Result<T, E>` --
  `Int(String)` forces `?` or dispatch exactly like `Url(String)`.
- `T(value)` and `value -> T` are the same declaration (the commutative
  call rule), so what Rust splits into `From` and `Into` is one
  function here.
- Ambiguity is resolved by newtypes: `String(42)` renders decimal
  digits, `String(Byte(42))` is the one-byte string `"*"` -- wrapping
  to mean the other thing is what newtypes are for.

User types opt in the same way the stdlib does: declare the anonymous
constructor arrow from the source type.
`Fahrenheit => Celsius { ... }` enables both `Celsius(f)` and
`f -> Celsius`.

### Reading and Writing JSON

A type's shape already says how it reads from JSON and writes to it,
because a type's name is its key. `json -> T` reads a `T` without a
`Json => T` of its own, returning `Result<T, MalformedJson>`, and
`t -> Encoded` (or a `{"t":T}` hole) writes one without a `T => Encoded`
of its own, when `T` is one of these:

| Shape | JSON |
|---|---|
| a product `A * B` | an object, each part under its type's name in snake case (`StopReason` is `"stop_reason"`) |
| `List<E>` | an array of `E` |
| a union `Clear + Toggle` | a variant carrying nothing as its name, `"clear"`; one carrying a value as an object of one key, `{"toggle":3}` for `Toggle = Int` |
| a newtype of `String`, `Int`, `Bool` or `Json` | a string, a number, `true`/`false`, or the value as it is |
| a newtype of `Option<T>`, as a product's part | its key, absent or `null` read as `None`, `None` written as `null` |

```canon
Age = Int

Greeting = String

Person = Age * Role * User

Role = Owner + Viewer

Stdout => Run {
    {"age":36,"role":"owner","user":"Ada"}
        -> Person?
        -> Greeting
        -> print(Stdout)
    Ok()
}

Person => Greeting {
    `hello {Person.User}`
}

User = String
```

A key the type's name cannot spell is declared beside the type, as the
constructor of the prelude's `JsonKey` whose body is the key:

```canon
FooBar = Bool

FooBar => JsonKey {
    "fooBar"
}
```

There is no annotation and no option: the key is a fact about the type,
the same for every product it is part of, and a discriminating field
(`"type": "text"`) is an ordinary part whose type is a union. Turning
the wire shape into a domain type is a conversion like any other,
`PersonDto => Result<Person, String>`. The loader writes each reader and
writer in Canon over the prelude's `Field`, `Elements`, `Decoded`,
`Number`, `Bool` and `Encoded`, so declaring `Json => T` or
`T => Encoded` yourself replaces it, wherever `T` is a part. A value read
for a type with a [validated constructor](#validated-constructors)
(`String => Result<Title, E>`, `Int => Option<Percent>`) goes through it,
and its refusal is the reader's `MalformedJson`. A part
`Key<String>`, a newtype of its one type parameter, is the type it is
given. A hole whose value has no writer, declared or derived, is a
checker error.

### Showing a Value

A union or product returned as the error of a `Result`, or held by one,
gets a `T => String` derived from its shape when it declares none, and
shows as Canon builds it:

```canon
Code = Int

Note = String

Stuck = Code * Note

Code => Result<Note, Stuck> {
    Code
        -> Stuck(Note("jam"))
        -> Err
}

Unit => Run {
    Code(7) -> Note?
    Ok()
}
```

This ends with `Stuck(Code(7) * Note("jam"))`, the `?` letting
`Err<Stuck>` out through the derived `Stuck => String`; a declared one
replaces it. A type holding a list or a generic gets none.

## Zero-Data Types

A type with no underlying data (`Unit`, `True`, `False`, a payload-less
variant) has exactly one value, produced with an empty argument list:
`True()`, `None()`. Calling a **data-carrying** constructor with no
arguments (`String()`, `User()`) is a compile error: absence belongs in
`Option<T>`, not in a default value.

Two escape hatches exist, both deliberate:

- `List()` is the **empty list** -- the type's zero value, and the base
  case that recursive builders grow from via `-> joined(...)` /
  `-> append(...)`.
- A type may declare its own nullary [validated
  constructor](#validated-constructors): `<K, V>(Unit) => Map<K, V> {
  Empty() }` in `canon/Map` makes `Map<String, Int>()` the empty map.

## No Signature Inference

Every signature is written explicitly: function signatures, lambda
signatures, and the dispatch arm types context doesn't already spell
(an arm in return position takes the enclosing declaration's written
return type -- [Expressions § Arm Types](./expressions.md#arm-types) --
which is propagation from a declared signature, not inference).
Declared signature and checked signature must match exactly. The rule
is about *signatures*, not about inference generally -- the compiler
infers plenty below the signature line (generic instantiation,
suspension and await points, boxing, argument-to-component binding,
imports), but never a type the writer should have declared.

## Dead Code

A **program's** declarations must be reachable from its entry point.
`canon check` walks the reference graph from the entry and reports
every unreachable type and function as a hard error:

```
error: `unused` is never used: dead code is not allowed to
accumulate; delete it or wire it into the program
```

Libraries are exempt: with no private visibility, every declaration in
a library *is* exported surface, so its dead code shows up downstream,
in the programs that stopped calling it.
