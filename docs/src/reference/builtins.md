# Builtins

A handful of operations are compiler vocabulary rather than stdlib
declarations: the ones that are wasm numerics, linear-memory layout, or
a host boundary (the [minimal-primitives
doctrine](../spec/types-only.md)). They have no prefix form — a builtin
is something a value is piped *into*, `x -> Sum(1)`, never `Sum(x, 1)` —
and because they are not declarations, the [generated API
reference](https://almaju.github.io/canon-packages/canon/api/) cannot list them. This page is that list.

Everything else — `And`/`Or`/`Not`, `Ne`/`Le`/`Gt`/`Ge`, `Uppercased`,
`Map`, `Set`, JSON, HTML — is ordinary Canon in the [standard
library](./stdlib.md), written over these.

---

## Effects

| Builtin | Receiver | Result |
|---|---|---|
| `Print` | `String`, `Int`, `Float`, `Bool` | `Unit` — writes the value and a newline to stdout |
| `Eprint` | `String`, `Int`, `Float`, `Bool` | `Unit` — writes the value and a newline to stderr |

```canon
Stderr * Stdout => Run {
    "hello" -> Print(Stdout)
    42 -> Print(Stdout)
    True() -> Print(Stdout)
    "a warning" -> Eprint(Stderr)
    Ok()
}
```

A CLI program's `Eprint` reaches `wasi:cli/stderr`; an HTTP service
and a web app have no separate error stream here, so theirs writes
where `Print` does.

## Numbers

| Builtin | Receiver | Argument | Result |
|---|---|---|---|
| `Sum` | `Int`, `Float` | same type | same type |
| `Difference` | `Int`, `Float` | same type | same type |
| `Product` | `Int`, `Float` | same type | same type |
| `Quotient` | `Int`, `Float` | same type | same type (`Int` truncates toward zero) |
| `Remainder` | `Int`, `Float` | same type | same type |
| `BitAnd`, `BitOr`, `BitXor` | `Int` | `Int` | `Int` |
| `ShiftedLeft`, `ShiftedRight` | `Int` | `Int` (the distance) | `Int` |
| `Eq` | `Int`, `Float`, `String` | same type | `Bool` |
| `Lt` | `Int`, `Float`, `String` | same type | `Bool` |

The receiver is the left operand: `10 -> Difference(3)` is `7`,
`10 -> Lt(3)` is `False()`. `Eq` and `Lt` are the two comparisons wasm
provides; the other four are one dispatch each in the stdlib
(`Ne`, `Le`, `Gt`, `Ge`), as are `And`, `Or`, `Not` on `Bool`. `Eq` on
an `Option`, a `Result` or a `List` is stdlib Canon too: it compares
what they hold (`Some(1) -> Eq(Some(1))` is `True()`). A product or a
union a program compares without a `T^2 => Eq` of its own gets one
from the compiler, comparing it part by part.

```canon
Stdout => Run {
    10
        -> Difference(3)
        -> Product(2)
        -> Print(Stdout)
    7
        -> Remainder(4)
        -> Eq(3)
        -> Print(Stdout)
    2.5
        -> Sum(0.25)
        -> Print(Stdout)
    Ok()
}
```

An `Int` newtype keeps its name through arithmetic (`Count -> Sum(1)`
is still a `Count`), which is what lets a constructor family keyed on
that type close a builtin chain.

## Lists and Strings

| Builtin | Argument | Result |
|---|---|---|
| `Length` | — | `Int` |
| `First` | — | `Option<T>` |
| `At` | `Int` (1-based) | `Option<T>`; `None` out of range |
| `Joined` | `List<T>` | the receiver followed by the argument |
| `Folded` | `init * (Acc * T) => Acc { … }` | `Acc` |

Changing a list is a command, piped into it: `list -> Take(3)`.

| Command | Message | Result |
|---|---|---|
| `Skip` | `Int` | everything after the first *n* elements |
| `Take` | `Int` | the first *n* elements |
| `Append` | `T` | `List<T>` with the element at the end |
| `Filter` | `(T) => Bool { … }` | the elements the lambda keeps |

`Append` and `Joined` are amortized constant time per element on the
latest version of a list, even with other allocations in between: when
a list has to be copied, the copy reserves as much room again behind
it, and the next list built from it fills that room in place. An older
version, or any other list, copies. A `String` grown by `Joined` (or a
format string) behaves the same once it passes a kilobyte, so building
text piece by piece is linear, not quadratic.

A new list is built from another by constructing it. Each element of
`list -> List((T) => U { … })` comes from the lambda. This constructor
and `Filter` use `Folded` in the generated prelude. The [equations
for `Reverse`](./prelude-equations.md) give a balanced recursion that
joins the right half before the left.

`list -> Sort` orders the list by `Ord`, keeping elements that compare
`Equal` in their original order. The prelude supplies `Ord` for `Int`
and `String`. A custom comparison must give a total preorder.
[`Float` has no such comparison](../spec/numerics.md#comparison).
The compiler builds the [stable sort from equations](./sorting.md).

```canon
Stdout => Run {
    List(3 * 1 * 2) -> Reverse -> List((Int) => Int { Int -> Product(10) }) -> At(1) -> (
        * None => Unit { "empty" -> Print(Stdout) }
        * Some<Int> => Unit { Int -> Print(Stdout) }
    )
    Ok()
}
```

`Folded` is the reduction. Its argument is the initial accumulator and
a lambda over a product of the accumulator and one element; the
lambda's return type names the accumulator, which is how the two
components are told apart. An accumulator of the same underlying type
as the elements is a newtype, exactly as a product with two `Int`
fields would need:

```canon
Total = Int

Stdout => Run {
    List(1 * 2 * 3 * 4)
        -> Folded(Total(0) * (Int * Total) => Total { Total -> Sum(Int) })
        -> Print(Stdout)
    Ok()
}
```

`First` and `At` hand an element back through `Option<T>`, so it
reaches the value level through `?` or a `Some<T>` arm — including a
product's fields:

```canon
Name = String

Player = Name * Score

Players = List<Player>

Score = Int

Unit => Players {
    List(Name("ada") -> Player(Score(3)) * Name("bob") -> Player(Score(5)))
}

Stdout => Run {
    Players() -> Filter((Player) => Bool { Player.Score -> Gt(4) }) -> First -> (
        * None => Unit { "nobody" -> Print(Stdout) }
        * Some<Player> => Unit { Player.Name -> Print(Stdout) }
    )
    Ok()
}
```

## Concurrency

| Builtin | Receiver | Argument | Result |
|---|---|---|---|
| `Parallel` | `Future<A>` | `Future<B>` | both results, as a list |
| `Race` | `Future<A>` | `Future<A>` | whichever finishes first |

Futures come from async bindings and never need naming — see
[Effects and Async](../spec/effects-and-async.md). Both combinators are
methods on the first future, `a -> Parallel(b)`; there is no bare call
form.
