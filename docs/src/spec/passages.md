# Passages

A passage says what goes from one thing to another. It has a header, and
under it the laws that say what its answer is:

```canon
Bill = Int

Bill & Weight -> Fee | TooHeavy
  Fee = 0 when Bill >= 100 & Weight <= 30
  Fee = 10 when Bill < 100 & Weight <= 30
  TooHeavy = "{Weight} kg is over 30" when Weight > 30

Fee = Int
TooHeavy = Text
Weight = Int
```

## Headers

A header has up to four parts, in this order:

`Inputs -> Answers ! World where Bounds`

- **Inputs** are joined by `&`, listed
  [alphabetically](./ordering.md). `Nothing` says there is none.
- **Answers** are joined by `|`. The answer asked for comes first, then
  its refusals, alphabetically. `Nothing` among them says the answer may
  be missing.
- **World** names [what the passage touches](./effects-and-async.md).
- **Bounds** say what the letters stand for ([Bounds](#bounds)).

A passage has no name. It is asked for by its answer: `Fee(Bill & Weight)`.
Several passages may give one type from different things: `Text` comes from
an `Int`, a `Float` and a `Bool`. There is one passage from given inputs
to a given answer, each being a type of [its folder](./modules.md#files-and-modules).

A header alone, without laws, is a promise that something else settles:
the [condition](./types.md#conditions) of the type
(`Int -> Percent | Nothing`), or the laws of another passage.

### Two of One Type

An input is known by its type, so each appears once. Two things that mean
different things get two names (`Destination & Origin`). Two that really
are of one kind are numbered, and so is every mention of them:

```canon
Id = Text
Priority = Int
Ticket = Id & Priority

Ticket 1 & Ticket 2 -> Order
  Order = Order(Priority(Ticket 1) & Priority(Ticket 2))
```

## Laws

A law is a line that is **true on its own**, whatever the other lines
say. It has one of these forms:

- `Fee = 10` says what the answer is, always;
- `Fee = 10 when …` says it in a case;
- `Fee(Bill = 0 & Weight) = 0` says it for inputs of a given shape;
- `Percent <= 100` states a fact about the answer;
- `Word = Trimmed(Text)` gives a value [a name](./expressions.md#a-name-on-a-line).

Lines have no order; `canon check --fix` sorts them.

When the laws say the answer case by case, the compiler has nothing to
find. When they say what is true of it and not how to get it, as the laws
of `Sorted` do, it finds a program that obeys them, and what it finds is
checked and compiled like the rest. When no program follows, when several
answers would obey, or when it cannot read a law, the file is refused.
[Laws](../reference/laws.md) lists the kinds it reads.

## Cases

`when` is the only branching there is. A condition compares values, and
joins comparisons with `&` and `|`:

- `Level = Warn` and `Shade = (Dark | Mid)`: which case of a choice it is;
- `Route = "/notes"`, `Int > 100`: what a text or a number is;
- `Route != ("/notes" | "/new")`: any other text;
- `Size(Text) = Nothing`: whether an answer is missing or refused, and
  which refusal it is.

**In the case it names, the value is known by that name.** Under
`when Size(Text) = Size`, `Size` is the size that was found; under
`when Tree = Branch`, `Branch` is the branch. One name cannot be two values
of a law:

```canon
Branch = Left & Right & Value
Left = Tree
Right = Tree
Total = Int
Tree = Branch | Leaf

Tree -> Total
  Total = 0 when Tree = Leaf
  Total = Total(Left(Branch)) + Total(Right(Branch)) + Value(Branch) when Tree = Branch

Value = Int
```

### Every Case Has One Answer

The compiler tries every case the conditions tell apart. One without an
answer is an error that shows it (``no answer when `Int = 100` ``), and so
are two lines that disagree:

```text
two answers when `101 <= Int <= 199`: `Size = "big"` and `Size = "small"`
```

There is no `else` and no line for "the rest", because such a line would
not be true alone. Adding a case to a choice breaks every passage that
forgets it.

A value may be put in several cases by one line, never by saying nothing:
a case that should be missing says `Nothing when …`.

## Refusals

An answer that is refused or missing **climbs**: a passage that asks for
it, and does not say what it gives then, answers the same refusal. Its
header must list it:

```canon
Config = Json

File -> Config | IoError | MalformedJson ! Disk
  ! Config = Json(Text(Read(File)))
```

`Read(File)` may give an `IoError` and `Json(Text)` a `MalformedJson`.
Nothing marks the places: the header lists both.

- A line **stops** a refusal by naming it: `Shown = "?" when Int(Text) = MalformedInt`.
- A line that only passes one on is refused: it climbs by itself.
- A refusal that no line gives, and that nothing asked there may give, is
  not in the header.
- For `Run`, a refusal is the `Text`: it is [shown](./types.md#showing-a-value) on
  the error output, and the program exits with 1.
- `Required(X & "why")` turns a missing `X` into a refusal that says why.
- A passage written [as a value](#passages-as-values) has nowhere to send
  a refusal: it says what it gives.

Missing and refused are different answers: `Nothing` says there is none,
`MalformedInt` says something went wrong.

## Operations

When a passage gives a type back, or a `Bool` or an `Int` that many
others also give, its types cannot say what it does. Its answer then has
a name of its own, a noun or a participle:

```canon
List(T) -> Mirrored(T)
  Mirrored(List 1 then List 2) = Mirrored(List 2) then Mirrored(List 1)
  Mirrored(List()) = List()
  Mirrored(List(T)) = List(T)

Mirrored(T) = List(T)
```

A `Mirrored(T)` is a `List(T)`, so it goes wherever a list does:
`First(Mirrored(List))`. Several types may provide one operation:
`Length` is defined for `Text`, `List`, `Map` and `Set`. The library's
operations are taken: a program cannot declare a type `Length` with
another meaning, nor a `Text -> Length` of its own. For the same reason
no passage goes from a type to one of its parts: `Fee(Order)` already
reads the `Fee` of an `Order`.

### Bounds

An operation over [any type](./types.md#any-type) may ask for another one:

```canon
Large = Bool
Side = Int
Size = Int
Square = Side

Square -> Size
  Size = Side(Square) * Side(Square)

T -> Large where Size(T)
  Large = (Size(T) > 5)

T -> Size
```

`T -> Size` says that a size can be asked of some types, `Square -> Size`
provides it, and `where Size(T)` asks for it. The library's `Order` works
this way: `Ticket 1 & Ticket 2 -> Order` makes a list of tickets sortable.
What other languages call traits is only this.

### Messages

A passage may also give back the type it takes when its other input is a
value of its own, stored, logged and replayed. That input is its
**message**:

```canon
Clear = Nothing

Clear & Todos -> Todos
  Todos = Skipped(Todos & Length(Todos))

Put = Text

Put & Todos -> Todos
  Todos = Todos then Put

Todos = List(Text)
```

`Todos(Put = "read" & Todos)` applies one. It takes exactly one message,
which has a name and is not a part of the value it applies to. A web
app's update is written this way.

## Passages as Values

What keeps some items of a list takes a question, asked of each item by
the name of its type:

```canon
Limit = Int

Run -> Nothing ! Output
  ! new Output = old Output then Json(Filtered((1 then 5 then 3 then 8) & Int < Limit))
  Limit = 4
```

It reads the values around it by their names, as `Limit` here. Two
questions joined, and an equality whose left is a name, stand in
parentheses: `Filtered(Todos & (Done(Todo) | Id(Todo) = 1))`.

The question is a passage from the item to a `Bool`, whose header is
understood. Any other passage is written with its header in full, in
parentheses: one that gives something else than a `Bool`, that calls its
item by another name, or that has several laws, on lines of their own as
under any header:

```canon
Keep(T) = (T -> Bool)

Keep(T) & List(T) -> Kept(T)
  Kept = Folded(
    List
    & List(T)()
    & (List(T) & T -> List(T)
        List = List then T when Keep(T)
        List = List when Keep(T) = False
      )
  )

Kept(T) = List(T)
```

`Keep(T) = (T -> Bool)` names the kind of passage, and `Keep(T)` under the
header asks it. A passage is only ever given: one kept in a list, answered
by another or held in a type is refused. The compiler makes a copy of the
taker for each passage given, so none exists at run time.

Most of the time none is needed: a passage written for one value
[works on a list](./expressions.md#asking-xy).

## The Entry

A program starts at the one passage whose header is a kind of program:

| Header | World | Export |
|---|---|---|
| `Run -> Nothing ! …` | `wasi:cli/command` | `wasi:cli/run.run` |
| `Request -> Response` | `wasi:http/service` | `wasi:http/handler.handle` |
| `Get("/…") -> 200 & …` | the same | the same |

```canon
Run -> Nothing ! Environment & Output
  ! new Output = old Output then Length(Args())
```

- A program in which nothing can go wrong is `Run -> Nothing`. One that can
  fail is `Run -> Nothing | Text`: the text says why, and the system receives
  the exit code 1 in place of 0.
- What `Run` lists after `!` is [what it receives](./effects-and-async.md)
  from the system. An exact exit code is `Exited(3)`, which touches `Exit`.
- A [page in the browser](../reference/web-target.md) is three passages:
  `Model -> Html` draws it, `Nothing -> Init` starts it, and
  `Message & Model -> Model` changes it.
- The [addresses](./effects-and-async.md#addresses) of a module make one
  service together.
- Two other entries in one module are refused, and so are two kinds of program:
  a component is one of them.
- Without an entry the module is a library: built, it is a component
  [exporting its passages](../reference/deploying.md#publishing-a-library).

## Examples

A line at the margin that starts with a value is an **example**:

```text
Shout("hi") = "hi!"
Length("hi") < 3
```

It lives in a file named `*_test.can`, where [`canon test`](../tour/testing.md)
runs it and `canon doc` shows it. In any other file nothing would run it,
so it is refused.
