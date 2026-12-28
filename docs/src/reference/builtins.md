# Builtins

A handful of operations belong to the compiler rather than to the
library: the ones that are WebAssembly's own arithmetic, the layout of
texts and lists in memory, or the host. Because no file declares them, the
[generated API reference](https://almaju.github.io/canon-packages/canon/api/)
cannot list them. This page is that list.

Everything else (`Uppercased`, `Sorted`, `Map`, `Set`, JSON, HTML) is
ordinary Canon in the [standard library](./stdlib.md), written over these.

---

## Numbers

| Written | Gives |
|---|---|
| `A + B`, `A - B`, `A * B` | an `Int` or a `Float`, as both sides are |
| `Quotient(A & B)` | the division; of two `Int`, truncated toward zero |
| `Remainder(A & B)` | what the division leaves |
| `A = B`, `A < B` | a `Bool`, for two numbers or two texts |
| `BitAnd(A & B)`, `BitOr(A & B)`, `BitXor(A & B)` | an `Int` |
| `ShiftedLeft(A & B)`, `ShiftedRight(A & B)` | A moved by B bits |

```canon
Run -> 0 ! Output
  ! new Output = old Output then (10 - 3) * 2 then (Remainder(7 & 4) = 3) then 2.5 + 0.25
```

This prints `14`, `True` and `2.75`. The library writes `<=`, `>`, `>=` and
`!=` over `<` and `=`. Two lists, or two values that may be `Nothing`, are
equal when what they hold is; two values with parts, part by part, unless
the program says how with a `Ticket 1 & Ticket 2 -> Same`.

Arithmetic gives a number: `Count + 1` is an `Int`, and so is `Byte + 1`.
A measure stays one: `Price + 1 €` is counted in euros.

## Texts and Lists

| Written | Gives |
|---|---|
| `Length(List)` | an `Int` |
| `First(List)` | the first element, or `Nothing` |
| `At(List & 2)` | the second element, or `Nothing` past the end |
| `Skipped(List & 2)` | everything after the first two |
| `Taken(List & 2)` | the first two |
| `List 1 then List 2` | one list |
| `Folded(List & Start & …)` | one value, going through the list |
| `ByteAt(Text & 1)` | the first byte of a text, or `Nothing` |
| `Substring(Text & From = 1 & To = 5)` | the first five bytes |

`Length` and `then` read texts as well. Positions start at 1.

A list that grows at its end costs the same per element however long it is:
when it has to be copied, the copy reserves as much room again behind it. An
older version of the list, or any other, is copied. A text grown by `then`
or by holes behaves the same once it passes a kilobyte, so building one
piece by piece is linear.

`Folded` takes the list, what to start from, and what each element does to
it:

```canon
Run -> 0 ! Output
  ! new Output
    = old Output
        then Folded((1 then 2 then 3 then 4) & Total = 0 & (Int & Total -> Total = Total + Int))

Total = Int
```

It prints `10`. What is carried along needs a type of its own, here
`Total`, to be told from the element.

`Filtered(List & Test = …)`, `Sorted(List)`, `Reversed(List)` and a passage
asked of each element are library Canon, defined [by
laws](./laws.md):

```canon
Name = Text

Nothing -> Players
  Players = Player(Name = "ada" & Score = 3) then Player(Name = "bob" & Score = 5)

Player = Name & Score
Players = List(Player)

Run -> 0 | 1 ! Output
  ! new Output
    = old Output
        then Name(
               Required(
                 First(Filtered(Players() & Test = (Player -> Bool = Score(Player) > 4)))
                 & "nobody"
               )
             )

Score = Int
```

## Streams

`Mapped(Stream & …)` changes each piece of a [stream](../spec/effects-and-async.md#streams)
as it comes, and `Unfolded(Start & …)` makes one out of steps. `First`,
`Folded` and `Taken` read streams too.

## The World

| Written | Does |
|---|---|
| `! new Output = old Output then X` | writes X and a line end to the output |
| `! new Errors = old Errors then X` | the same to the error output |
| `Parallel(A & B)` | asks both at once, gives both answers as a list |
| `Race(A & B)` | asks both at once, gives the first answer |

An HTTP service and a page have no separate error output here: theirs goes
where `Output` does. The two sides of `Parallel` and `Race` are calls of
host functions that wait, as `Slept(Duration = 1)` is; anything else is
refused ([Two at Once](../spec/effects-and-async.md#two-at-once)).
