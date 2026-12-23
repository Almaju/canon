# Builtins

A handful of operations are compiler vocabulary rather than stdlib
declarations: the ones that are wasm numerics, linear-memory layout, or
a host boundary (the [minimal-primitives
doctrine](../spec/types-and-functions.md)). They have no prefix form — a builtin
is something a value is piped *into*, `x -> sum(1)`, never `sum(x, 1)` —
and because they are not declarations, the [generated API
reference](https://almaju.github.io/canon-packages/canon/api/) cannot list them. This page is that list.

Everything else — `and`/`or`/`not`, `ne`/`le`/`gt`/`ge`, `uppercased`,
`Map`, `Set`, JSON, HTML — is ordinary Canon in the [standard
library](./stdlib.md), written over these.

---

## Effects

| Builtin | Receiver | Result |
|---|---|---|
| `print` | `String`, `Int`, `Float`, `Bool` | `Unit` — writes the value and a newline to stdout |
| `eprint` | `String`, `Int`, `Float`, `Bool` | `Unit` — writes the value and a newline to stderr |

```canon
Stderr * Stdout => Run {
    "hello" -> print(Stdout)
    42 -> print(Stdout)
    True() -> print(Stdout)
    "a warning" -> eprint(Stderr)
    Ok()
}
```

A CLI program's `eprint` reaches `wasi:cli/stderr`; an HTTP service
and a web app have no separate error stream here, so theirs writes
where `print` does.

## Numbers

| Builtin | Receiver | Argument | Result |
|---|---|---|---|
| `sum` | `Int`, `Float` | same type | same type |
| `difference` | `Int`, `Float` | same type | same type |
| `product` | `Int`, `Float` | same type | same type |
| `quotient` | `Int`, `Float` | same type | same type (`Int` truncates toward zero) |
| `remainder` | `Int`, `Float` | same type | same type |
| `bitAnd`, `bitOr`, `bitXor` | `Int` | `Int` | `Int` |
| `shiftedLeft`, `shiftedRight` | `Int` | `Int` (the distance) | `Int` |
| `eq` | `Int`, `Float`, `String` | same type | `Bool` |
| `lt` | `Int`, `Float`, `String` | same type | `Bool` |

The receiver is the left operand: `10 -> difference(3)` is `7`,
`10 -> lt(3)` is `False()`. `eq` and `lt` are the two comparisons wasm
provides; the other four are one dispatch each in the stdlib
(`ne`, `le`, `gt`, `ge`), as are `and`, `or`, `not` on `Bool`. `eq` on
an `Option`, a `Result` or a `List` is stdlib Canon too: it compares
what they hold (`Some(1) -> eq(Some(1))` is `True()`). A product or a
union a program compares without an `eq = T^2 => Bool` of its own gets one
from the compiler, comparing it part by part.

```canon
Stdout => Run {
    10
        -> difference(3)
        -> product(2)
        -> print(Stdout)
    7
        -> remainder(4)
        -> eq(3)
        -> print(Stdout)
    2.5
        -> sum(0.25)
        -> print(Stdout)
    Ok()
}
```

An `Int` newtype keeps its name through arithmetic (`Count -> sum(1)`
is still a `Count`), which is what lets a constructor family keyed on
that type close a builtin chain.

## Lists and Strings

| Builtin | Argument | Result |
|---|---|---|
| `length` | — | `Int` |
| `first` | — | `Option<T>` |
| `at` | `Int` (1-based) | `Option<T>`; `None` out of range |
| `joined` | `List<T>` | the receiver followed by the argument |
| `folded` | `init * (Acc * T) => Acc { … }` | `Acc` |

A changed list is a list again: `list -> take(3)`.

| Builtin | Argument | Result |
|---|---|---|
| `skip` | `Int` | everything after the first *n* elements |
| `take` | `Int` | the first *n* elements |
| `append` | `T` | `List<T>` with the element at the end |
| `filter` | `(T) => Bool { … }` | the elements the lambda keeps |

`append` and `joined` are amortized constant time per element on the
latest version of a list, even with other allocations in between: when
a list has to be copied, the copy reserves as much room again behind
it, and the next list built from it fills that room in place. An older
version, or any other list, copies. A `String` grown by `joined` (or a
format string) behaves the same once it passes a kilobyte, so building
text piece by piece is linear, not quadratic.

A new list is built from another by constructing it. Each element of
`list -> List((T) => U { … })` comes from the lambda. This constructor
and `filter` use `folded` in the generated prelude. The [laws
of `reverse`](./laws.md) give a balanced recursion that
joins the right half before the left.

`list -> sort` orders the list by `ord`, keeping elements that compare
`Equal` in their original order. The prelude supplies `ord` for `Int`,
`String` and [`Float`](../spec/numerics.md#comparison), with NaNs last.
A custom comparison must give a total preorder.
The compiler builds the [stable sort from equations](./sorting.md).

```canon
Stdout => Run {
    List(3 * 1 * 2) -> reverse -> List((Int) => Int { Int -> product(10) }) -> at(1) -> (
        * None => Unit { "empty" -> print(Stdout) }
        * Some<Int> => Unit { Int -> print(Stdout) }
    )
    Ok()
}
```

`folded` is the reduction. Its argument is the initial accumulator and
a lambda over a product of the accumulator and one element; the
lambda's return type names the accumulator, which is how the two
components are told apart. An accumulator of the same underlying type
as the elements is a newtype, exactly as a product with two `Int`
fields would need:

```canon
Total = Int

Stdout => Run {
    List(1 * 2 * 3 * 4)
        -> folded(Total(0) * (Int * Total) => Total { Total -> sum(Int) })
        -> print(Stdout)
    Ok()
}
```

`first` and `at` hand an element back through `Option<T>`, so it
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
    Players() -> filter((Player) => Bool { Player.Score -> gt(4) }) -> first -> (
        * None => Unit { "nobody" -> print(Stdout) }
        * Some<Player> => Unit { Player.Name -> print(Stdout) }
    )
    Ok()
}
```

## Concurrency

| Builtin | Receiver | Argument | Result |
|---|---|---|---|
| `parallel` | `Future<A>` | `Future<A>` | both results, as a list |
| `race` | `Future<A>` | `Future<A>` | whichever finishes first |

Futures come from async bindings and never need naming — see
[Effects and Async](../spec/effects-and-async.md). Both combinators are
methods on the first future, `a -> parallel(b)`; there is no bare call
form. Each side is the call of a binding that gives a `Future`, as
`MonotonicClock -> Slept(1)` does: a value, a list, a function of your own
and `Fetched`, which waits for its answer, are refused.
