# Effects and the Async Model

Canon has no effect annotations, no capability tokens, and no `async` /
`await` keywords. Both "what can this function touch?" and "can this
function suspend?" are answered by **types and inference**, never by
syntax.

## Effects Are Values

There is no separate capability system; effects emerge from the values a
function requires. A function that reads a file needs a `File`; a `File`
can only be constructed from a `Path`; a `Path` from a `String`. Holding
the value *is* the permission:

```canon
Unit => Program {
    Path("./data.json")
        -> File
        -> Read?
        -> String
        -> Print
    Ok()
}
```

When a function performs an effect, the value carrying that effect
appears in its signature:

```canon
Database = Int

DbError = String

Saved = Unit

User = String

Database * User => Result<Saved, DbError> {
    Unit() -> Ok
}
```

There is no other way to reach the effect. No globals, no singletons,
no ambient authority. The one exception is deliberate:
`Print = (String) => Unit` writes to stdout with no token, lowered
against `wasi:cli/stdout`.

## Dependencies Thread Explicitly

A value carrying an effect appears in the signature of every function
that touches it, **and at every call site that passes it on**:

```canon
Main = Query

Query = String

SqliteConnection = Int

SqliteConnection => Main {
    SqliteConnection -> Query
}

SqliteConnection => Query {
    "SELECT 1"
}
```

A call names every value it consumes: an omitted argument is a
missing-argument error, even when exactly one in-scope value matches.

## Suspension Is Inferred

A function is **suspending** if any of the following holds:

1. It is a body-less declaration in a [binding file](./compilation.md#binding-files)
   whose WIT entry is `async func`; the mechanical mapping gives it a
   `Future<T>` return type.
2. Its body consumes a `Future<T>` or iterates a `Stream<T>`.
3. It transitively calls a suspending function.

The compiler computes this set bottom-up over the call graph and lifts
affected functions as `async func(...)` in the emitted component world.
The entry point is lifted **async** and blocks where it waits, so
suspension anywhere beneath it yields to the host instead of trapping.

## Auto-Await

Wherever a `Future<T>` value is used in a position that expects `T`
(as a method receiver, as the operand of `?`, or as an argument whose
declared parameter type is `T`), the checker inserts the await:

```canon
Unit => Program {
    Url("https://example.com")?
        -> Fetched?
        -> Print
    Ok()
}
```

`Url` and `Fetched` return futures; the chain stays flat. `Future<T>`
appears in **binding signatures only**. There is no function coloring
(the calling convention follows the suspending set) and no executor
choice (the host's WASI Preview 3 async ABI is the runtime).

## Streams

A `Stream<String>` is a value that yields its chunks one pull at a time.
The chunks come from wherever the stream does: a host stream yields what
each host read returns — a chunk is not a line, and may end inside a
multi-byte character — and a list yields its elements.

```canon
Unit => Program {
    Stdin()?
        -> Mapped((String) => Uppercased { String -> Uppercased })
        -> Printed?
    Ok()
}
```

Producers: `Stdin()` and `file -> Read` (both `Result`s whose `Ok` is
the stream), `Request.body()` in an HTTP handler, `list -> Stream` over
a `List<String>`, and `seed -> Unfolded(lambda)`, which steps any value:
the lambda takes the seed and answers `Option<Step>`, `Step` a product
of the chunk and the next seed (told apart by their newtypes), and
`None` ends the stream —

```canon
Counter = Int

Line = String

Step = Counter * Line

Unit => Program {
    Counter(1)
        -> Unfolded(
            (Counter) => Option<Step> {
                Line(`{Counter}`)
                    -> Step(Counter -> Sum(1) -> Counter)
                    -> Some
            }
        )
        -> Take(3)
        -> String
        -> Print
    Ok()
}
```

Consumers:
`-> First` pulls one chunk as an `Option<String>`; `-> Folded(init *
lambda)` pulls every chunk into an accumulator, as a list's `Folded`
does; `-> String` drains the rest into one string; `-> Printed?` writes
each chunk to standard output as it is pulled, so the filter above
never holds more than one chunk; and an HTTP handler's
`Response(Chunks * Headers * Status)`, `Chunks = Stream<String>`,
sends each chunk as the response body as it is pulled. Transforms:
`-> Mapped(lambda)` applies the lambda to each chunk as it is pulled
and `-> Take(n)` stops after `n` chunks. Nothing is read until a
consumer pulls, and a stream nothing pulls from is never read; the
host's handles are dropped when the stream ends. `Stream<T>` for any
other `T` is a checker error — see the [codegen
gaps](../reference/codegen-gaps.md).

## Concurrency

Fan-out is expressed as combinators over the futures themselves, not
keywords: the same pipe shape as every other Canon call:

```
Parallel = <T>(Future<T> * Future<T>) => Future<List<T>>
Race     = <T>(Future<T> * Future<T>) => Future<T>
```

`a -> Parallel(b)` awaits both and returns results in receiver-then-argument
order; `a -> Race(b)` returns the first and cancels the loser.
`Parallel(a * b)` is a compile error.

**Cancellation** has no primitive: `Race` cancels its losing branch, and
a future nothing uses is abandoned. The [Async chapter](../tour/async.md)
is the working introduction.
