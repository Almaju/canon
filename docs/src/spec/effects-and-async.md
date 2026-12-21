# Effects and the Async Model

Canon has no effect annotations and no `async` / `await` keywords.
Both "what can this function touch?" and "can this function suspend?"
are answered by **types and inference**, never by syntax.

## Capabilities

Effects are values a function requires, and the host is the one thing a
value cannot be built from. Each WASI interface a program reaches is a
**capability**: a zero-data type its binding file names after the
interface (`Environment`, `Stdout`, `SystemClock`, `Client` for
`wasi:http/client`, …).
Every binding of the interface takes it first (`SystemClock => Now`),
and only the entry receives one:

```canon
Stamped = Unix

SystemClock => Stamped {
    SystemClock
        -> Unix
        -> Stamped
}

Stdout * SystemClock => Run {
    SystemClock
        -> Stamped
        -> Print(Stdout)
    Ok()
}
```

A capability's name is a value only where a parameter binds it, so a
declaration that reaches the host says so in its signature. The entry's
inputs are the program's authority: its world imports those interfaces
and no others. `Print` and `Eprint` write through theirs (`-> Print(Stdout)`,
`-> Eprint(Stderr)`); a test receives those it names (`Unit => X`: pure).
Files remain a gap: a `Path` still comes from a `String`, not a host
preopen.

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

The signature declares the requirement; the pipe shows the flow. There
is no inferred filling of an omitted argument from the enclosing scope:
it would make the call site's spelling optional (`Query()` and
`SqliteConnection -> Query` the same program), and `canon check --fix`,
being purely syntactic, could never canonicalise it. A call names every
value it consumes; an omitted argument is a missing-argument error.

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
Client * Stdout => Run {
    Url("https://example.com")?
        -> Fetched(Client)?
        -> Print(Stdout)
    Ok()
}
```

`Url` and `Fetched` return futures; the user writes a flat chain. The
two keywords other languages build their async story on do not exist in
the grammar. `Future<T>` appears in **binding signatures only**;
ordinary code consumes the unwrapped `T`.

Two precise consequences:

- **No function coloring.** `f(x)` is `f(x)`; the calling convention is
  decided at codegen from the suspending set, not at the source level.
- **No executor choice.** The runtime is the host's implementation of
  WASI Preview 3's async ABI, fixed by the Component Model, not
  selectable by libraries.

## Streams

A `Stream<String>` is a value that yields its chunks one pull at a time.
The chunks come from wherever the stream does: a host stream yields what
each host read returns — a chunk is not a line, and may end inside a
multi-byte character — and a list yields its elements.

```canon
Stdin * Stdout => Run {
    Stdin
        -> Read?
        -> Mapped((String) => Uppercased { String -> Uppercased })
        -> Printed(Stdout)?
    Ok()
}
```

Producers: `Stdin -> Read` and `file -> Read` (both `Result`s whose `Ok` is
the stream), `Request.body()` in an HTTP handler, `list -> Stream` over
a `List<String>`, and `seed -> Unfolded(lambda)`, which steps any value:
the lambda takes the seed and answers `Option<Step>`, `Step` a product
of the chunk and the next seed (told apart by their newtypes), and
`None` ends the stream —

```canon
Counter = Int

Line = String

Step = Counter * Line

Stdout => Run {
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
        -> Print(Stdout)
    Ok()
}
```

Consumers:
`-> First` pulls one chunk as an `Option<String>`; `-> Folded(init *
lambda)` pulls every chunk into an accumulator, as a list's `Folded`
does; `-> String` drains the rest into one string; `-> Printed(Stdout)?` writes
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
order; `a -> Race(b)` returns the first and cancels the loser. There is no
bare call form: `Parallel(a * b)` is a compile error. The auto-await
rule fires when the composed future is consumed, still with no keyword.

(The runtime fixtures exercise these through `Slept`, the binding to
`wasi:clocks`' asynchronous `wait-for`; `Parallel`/`Race` themselves
are the language surface.)

**Cancellation** has no primitive. It is a consequence of composition:
`Race` cancels its losing branch; a stream nothing pulls from is never
read. To abandon a future, stop using it.

## Where Async Is Visible

Three places, all diagnostic:

1. **Binding files**: `Future<T>` in a generated signature is the
   ground truth of "this interface suspends".
2. **Type errors**: pathological cases can surface `Future<T>` in a
   message before auto-await resolves it.
3. **`canon inspect`**: shows which functions the compiler marked
   suspending.

Day-to-day code sees none of it. See the [Async
chapter](../tour/async.md) for the working
introduction.
