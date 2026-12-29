# Types

Every type a program declares is built from two signs, `|` (or) and `&`
(and), over a few types the compiler supplies.

## The Core

- `Int`, `Float` and `Text` are opaque, compiler-supplied types.
- `Bool` is the choice `False | True`.
- `Nothing` holds nothing. It says that a passage takes nothing
  (`Nothing -> Notes`), or that an answer may be missing
  (`Text -> Size | Nothing`).
- `List(T)` is a sequence of values of one type, and `Stream(Text)` a
  [text that comes in pieces](./effects-and-async.md#streams).
- `Byte = Int` is an ordinary library type, used where a number should
  read as a character: `Text(Byte = 65)` is `"A"`.

## Choices (`|`)

`A | B` is an `A` **or** a `B`:

```canon
Sign = Negative | Positive | Zero
```

A case is a type of its own (`Branch | Leaf`, with
`Branch = Left & Right & Value`), or holds nothing and is just named, as
`Zero` is. Cases are listed [alphabetically](./ordering.md). A passage
says what each case gives with
[one law per case](./passages.md#every-case-has-one-answer).

A case may name the choice it is one of: in `Expr = Lit | Neg`,
`Neg = Expr`. `Expr = Neg(…)` is then the case, `Expr(Neg)` what it holds,
and a bare `Neg` where an `Expr` goes is refused.

## Parts (`&`)

`A & B` is an `A` **and** a `B`:

```canon
Birthday = Text
User = Birthday & Username
Username = Text
```

- Parts are listed alphabetically.
- A part is read by its type: `Username(User)` is the username of the
  user. On a list, it reads the part of each item: `Username(Users)`.
- **A value is made by naming its parts**:
  `User(Birthday = "1815-12-10" & Username = "ada")`. A value that
  already has the type of a part goes in as it is, `User(Birthday & Username)`.
  Place never carries meaning: a value left bare that could be two parts
  is refused.
- **A value given to its own type is rebuilt.**
  `Scan(Scan & Prev = "q")` is the same `Scan` with another `Prev`.
  It is the one way to say it: `canon check --fix` removes the parts that
  are only copied, as in `Scan(Next(Scan) & Prev = "q")`.
- **Several of one type** are numbered: `Rgb = Channel 1 & Channel 2 & Channel 3`,
  made by `Rgb(2 & 5 & 8)` and read by `Channel(Rgb) 3`. This is the one
  shape where order is the meaning. Where the parts mean different
  things, give them names. Inside a larger type, such a group needs a
  name of its own.

## Names

`Username = Text` declares a type of its own:

- A `Username` goes wherever a `Text` is expected, and what a `Text` can
  do it can do. The result is a `Text`'s: `Unix + 60` is an `Int`.
- A `Text` becomes a `Username` only through `=`, on a line
  (`Username = "ada"`) or where it is given
  (`Greeting(Username = "ada")`), or by asking for it (`Username("ada")`).
  `=` only names the value; where a `Text -> Username` is written, asking
  goes through it.
- `Birthday` and `Username` are different types, though both are texts.

A name may stand for a passage: `Test(T) = (T -> Bool)`
([Passages as Values](./passages.md#passages-as-values)).

## Conditions

`where` says which values belong to a type:

```canon
Int -> Percent | Nothing

Percent = Int where 0 <= Percent <= 100
```

- `Percent(150)` is `Nothing`, and whoever asks says what happens then.
  The passage needs no law: the condition is the law.
- A `Text` says its shape: `Scheme = Text where Scheme = ("http" | "https")`,
  beside the header `Text -> Scheme | Nothing`
  ([The Shape of a Text](../reference/laws.md#the-shape-of-a-text)).
- Nothing goes around it: a passage that gives a `Percent` from something
  else asks for it, `Percent(Int)`.
- The condition may join several facts with `&`, and speak of the whole
  value: `Map` asks for `Ascending(Keys(Map))`.
- When the refusal should say why, write the passage with its cases, and
  a header that names it: `Text -> Url | InvalidUrl`.
- Parts always make the whole, so a passage cannot take exactly the parts
  of what it answers. Check a value of parts from another type
  (`Draft -> Range | Reversed`, `Draft = High & Low`), or check each part.

This is the language's entire encapsulation story: there is no `private`.

## Conversions

**Asking for a type is converting to it.** There is no `parse`,
`toString`, `from` or `into`:

```canon
Run -> Nothing | Text ! Output
  ! new Output
    = old Output then Text(42) then Int("42") then Int(2.9) then Text(Byte = 65) then Json(1 then 2)
```

This prints `42`, `42`, `2` (a `Float` truncates toward zero), `A` (a
`Byte` shows as its character) and `[1,2]`. `Text -> Int | MalformedInt`
may refuse, so `Run` may answer a `Text`.

A program adds its own the same way: `Fahrenheit -> Celsius` is all it
takes to write `Celsius(Fahrenheit)`. When a conversion has two meanings,
a name picks one, as `Byte` does.

### Reading and Writing JSON

A type's shape already says how it reads from JSON and writes to it,
because a type's name is its key. `T(Json)` reads one, and may refuse
with `MalformedJson`; `Encoded(T)`, or a hole in a JSON literal, writes
one. Neither needs a passage when `T` is one of these:

| Shape | JSON |
|---|---|
| parts `A & B` | an object, each part under its type's name in snake case (`StopReason` is `"stop_reason"`) |
| `List(E)` | an array of `E` |
| a choice between `Clear` and `Toggle` | a case holding nothing as its name, `"clear"`; one holding a value as an object of one key, `{"toggle":3}` for `Toggle = Int` |
| a name for `Text`, `Int`, `Bool` or `Json` | a string, a number, `true`/`false`, or the value as it is |
| a part that may be `Nothing` | its key, absent or `null` read as `Nothing`, `Nothing` written as `null` |

```canon
Age = Int
Greeting = Text
Person = Age & Role & User

Person -> Greeting
  Greeting = "hello {User(Person)}"

Role = Owner | Viewer

Run -> Nothing | Text ! Output
  ! new Output = old Output then Greeting(Person({"age":36,"role":"owner","user":"Ada"}))

User = Text
```

A key the type's name cannot spell is declared beside the type:

```canon
FooBar = Bool

FooBar -> JsonKey
  JsonKey = "fooBar"
```

There is no annotation and no option: the key is a fact about the type,
the same everywhere it is a part. Writing `Json -> T` or `T -> Encoded`
yourself replaces the derived one, wherever `T` is a part. A value read
for a type with a [condition](#conditions) goes through it, and its
refusal is the reader's `MalformedJson`. A hole whose value has no
writer, declared or derived, is refused.

### Showing a Value

A choice or a value of parts that ends a program as its refusal is shown
as Canon would build it, unless it has a `T -> Text` of its own. One
holding a list has none.

## Any Type

A name of one letter stands for any type, in a type and in a header:

```canon
Box(T) = T

List(T) -> Mirrored(T)
  Mirrored(List 1 then List 2) = Mirrored(List 2) then Mirrored(List 1)
  Mirrored(List()) = List()
  Mirrored(List(T)) = List(T)

Mirrored(T) = List(T)
```

- What the letters stand for is found from the values given:
  `Box(42)` is a `Box(Int)`. Where no value says it, it is written:
  `Map(Text & Int)()` is an empty map from texts to numbers.
- `where Order(T)` in a header asks for types that a passage orders
  ([Bounds](./passages.md#bounds)).
- Under the header, the type is written bare: `List` is the `List(T)` of
  the header.
- Each use makes a copy with its types filled in, checked in full. Two
  uses are two types: `Box(Int)` is not `Box(Text)`.

## Types That Contain Themselves

They are legal, and **boxed automatically**:

```canon
Branch = Left & Right & Value
Left = Tree
Right = Tree
Tree = Branch | Leaf
Value = Int
```

The library's `Map` and `Set` have exactly this shape, and serve as
reference code for the pattern.

## Empty Values

A case that holds nothing is a value by its name: `Zero`, `Leaf`, `True`.
`List()` is the empty list. A type may say what it gives from `Nothing`:
with `Nothing -> Notes`, `Notes()` is that value. Asking a type that
holds something for a value out of nothing (`Text()`, `User()`) is
refused: absence is written `Nothing`, not a default.

## Headers Are Always Written

Every header is written in full: its inputs, all its answers, what it
touches. The compiler finds plenty below that line (what the letters
stand for, which part a value is, what waits, the imports), but never
something the reader of the header should have known.

## Nothing Unused

Every declaration of a **program** must be reachable from its entry. An
unused type or passage is an error:

```text
`Unused` is never used: use it or delete it
```

A library is exempt: everything in it is there to be used by others.
