# Standard Library

The standard library is embedded in the compiler: nothing to install,
nothing to import — referencing a stdlib type by name (`File`, `Now`,
`Random`) loads its module automatically, and a name that clashes with
one of your own types is a compile error.

Each module exposes a single primary type, written in ordinary Canon
over [binding-file](../spec/compilation.md) declarations against
standard [WASI](https://github.com/WebAssembly/WASI) interfaces — see
[Using WASI Interfaces](./wasi.md) for the layering. Idiomatic code
only ever reaches the wrappers below.

Every type name `canon` declares is in scope without an import. A
declaration of the same name in a file's own folder shadows it there
([imports](../spec/modules.md#imports)).
The complete set, internal helpers included, is the index of the
[generated API reference](api/canon/index.html), which `canon doc`
derives from the stdlib source itself and therefore cannot drift from
it. This page is the prose the generator has no way to write.

---

## Clocks and Randomness

```canon
MonotonicClock * Random * Stdout * SystemClock => Run {
    MonotonicClock
        -> Mark
        -> Print(Stdout)
    Random
        -> GetRandomU64
        -> Print(Stdout)
    SystemClock
        -> Unix
        -> Now
        -> Print(Stdout)
    MonotonicClock -> Slept(1000000)
    Ok()
}
```

`MonotonicClock -> Mark` reads the monotonic clock (nanoseconds, an `Int` newtype, so
arithmetic and comparison work directly — the name is the WASI
interface's own `mark` type). `Random -> GetRandomU64` draws from the WASI CSPRNG.
`SystemClock -> Unix -> Now` is the RFC 3339 wall-clock time, formatted by a calendar
conversion written in pure Canon — the host provides only the `SystemClock -> Unix`
clock reading. `MonotonicClock -> Slept(nanoseconds)` waits on the monotonic clock; it is
asynchronous at the boundary, so `MonotonicClock -> Slept(1) -> Parallel(MonotonicClock -> Slept(2))` and
`-> Race(…)` compose it like any other future.

## Dates: `Date`, `Weekday`, `Hour`, `Minute`, `Second`

```canon
Ymd = String

Civil => Ymd {
    `{Civil.Year -> String}/{Civil.Month -> String}/{Civil.Day -> String}`
}

Stdout * SystemClock => Run {
    SystemClock
        -> Unix
        -> Date
        -> Ymd
        -> Print(Stdout)
    SystemClock
        -> Unix
        -> Weekday
        -> Print(Stdout)
    SystemClock
        -> Unix
        -> Hour
        -> Print(Stdout)
    Ok()
}
```

`unix -> Date` converts a Unix reading to a `Civil = Day * Month * Year`
product (proleptic Gregorian, the same pure-Canon conversion `SystemClock -> Unix -> Now`
formats with); declare a `Civil` receiver to read the parts back as
fields. `Weekday` is ISO — Monday is `1`, Sunday is `7`. `Hour` /
`Minute` / `Second` are the wall-clock time of day, in UTC like
everything else here.

## Environment: `EnvironmentVariable`

```canon
Environment * Stdout => Run {
    Environment
        -> EnvironmentVariable("HOME")
        -> Required("HOME is not set")?
        -> Print(Stdout)
    Ok()
}
```

`EnvironmentVariable(name)` is the variable's value, or `None` when it
is unset, read from `wasi:cli/environment`'s `get-environment`.

## Standard input: `Stdin`

```canon
Stdin * Stdout => Run {
    Stdin
        -> Read?
        -> String
        -> Lines
        -> Length
        -> Print(Stdout)
    Ok()
}
```

`Stdin -> Read` is standard input as a `Stream<String>` (`Stdin =
Stream<String>`), the `wasi:cli/stdin` stream pulled a chunk at a
time. `-> String` drains it to its end, so a filter is `Stdin -> Read? ->
String -> Lines -> …`; `-> First`, `-> Folded`, `-> Mapped` and
`-> Take` work on the chunks as they arrive, and `-> Printed(Stdout)?` writes
them to standard output (`Printed = Unit`, `wasi:cli/stdout`'s
`write-via-stream`) — see
[Streams](../spec/effects-and-async.md#streams).

## Files: `File`, `Folder`, `Path`, `Contents`, `IoError`

```canon
Stdout => Run {
    Contents("hello from canon")
        -> Written(Path("/tmp/greeting.txt"))?
        -> Path
        -> File
        -> Read?
        -> String
        -> Print(Stdout)
    Ok()
}
```

```text
File = String

Read = Stream<String>

File => Result<Read, IoError>

Written = Path

Contents * Path => Result<Written, IoError>

Folder = String

Listed = Files * Folders

Folder => Result<Listed, IoError>
```

`path -> File` names the file; `file -> Read?` opens it through
`wasi:filesystem` and hands back its contents as a `Stream<String>`,
which `-> String` drains whole (an `IoError` is the interface's
`error-code` case, `no-entry` for a missing file, and a relative path
is relative to the working directory);
`contents -> Written(path)?` creates or truncates and returns the path
as evidence — so a write chains straight into a re-open, as above.
`folder -> Listed?` reads a folder: its `Files` (a `List<File>`) and
its `Folders` (a `List<Folder>`), each the folder's path, `/`, then
the entry's name, in alphabetical order — so each entry pipes straight
back into `-> Read` or `-> Listed`. Anything that is neither a regular
file nor a folder (a symbolic link, a device) is left out.

## Map and Set

Sorted, immutable collections in **pure Canon** — recursive unions
walked by dispatch and recursion, generic over their keys and values
(`Map<K, V>`, `Set<T>`; inserting takes an `Ord` key). A `Map` is a
balanced tree, so finding, inserting or removing a key walks one path
from the root, not every key; its queries take an `Ord` key too. Every query is a constructor named after what it
produces and every command a message (`Insert`, `Remove`, `Add`);
iteration order is alphabetical by key, whatever the insertion order
(of course it is).

```canon
Stdout => Run {
    Map<String, String>()
        -> Insert(Key("b") * Value("2"))
        -> Insert(Key("a") * Value("1"))
        -> Keys
        -> Json
        -> Print(Stdout)
    Map<String, String>() -> Insert(Key("k") * Value("v")) -> Value("k") -> (
        * None => Unit { "absent" -> Print(Stdout) }
        * Some<Value> => Unit { Value -> Print(Stdout) }
    )
    Set<String>()
        -> Add("b")
        -> Add("a")
        -> Add("b")
        -> Length
        -> Print(Stdout)
    Ok()
}
```

Map: messages `Insert` (`= Key<K> * Value<V>`) and `Remove` (`= K`);
queries `Value` (lookup, `Option`), `Contains`, `Keys`, `Values`,
`Length`. Set: messages `Add` and `Remove` (both `= T`, `Remove`
shared with `Map`); queries `Contains`, `Length`, `Items` (members,
in order). The empty collection is the one place the type arguments
are written (`Map<String, Int>()`); every call after takes them from
the value it is handed. Both double as reference
code for [recursive types](../spec/types.md#recursive-types).

## Conversions: `Int`, `Byte`, `Case`

The infallible directions are pure Canon — `String(42)` is `"42"` by
digit recursion in `string.can`, `String(2.5)` is the shortest decimal
that reads back as the same `Float` (`float/`: Burger–Dybvig over a
bignum of 30-bit limbs; never exponent notation, `NaN`, `Inf`, `-Inf`
spelled so), and `String(True())` renders the same way (`Print` goes
through the same constructors); the fallible direction is a validated
constructor in pure Canon:

```text
Int = (String) => Result<Int, MalformedInt>
```

`Byte = Int` picks the character reading of `String(...)`:
`String(42)` is `"42"`, `String(Byte(42))` is `"*"` — wrapping to mean
the other thing is what newtypes are for. `Uppercased` / `Lowercased`
map ASCII case.

## Slicing: `From`, `To`

```canon
Stdout => Run {
    "canonical"
        -> Substring(From(1) * To(5))
        -> Print(Stdout)
    Ok()
}
```

`Substring`'s bounds are the `From` / `To` newtypes (both `= Int` —
same underlying type, so the values must be tagged), 1-based and
inclusive at both ends: this prints `canon`. A bound past either end keeps
what lies inside the string, so `Substring` never reads beyond it.

## Splitting: `Split`, `Lines`

```canon
Stdout => Run {
    "a,b,c"
        -> Split(Separator(","))
        -> Length
        -> Print(Stdout)
    Lines("first\nsecond") -> Reverse -> First -> (
        * None => Unit { "none" -> Print(Stdout) }
        * Some<String> => Unit { String -> Print(Stdout) }
    )
    Ok()
}
```

`Split` cuts a string at every occurrence of its `Separator` into a
`List<String>` (both `= String`, so the separator is tagged); adjacent
separators leave an empty element, and a string with no separator is a
one-element list. `Lines` is `Split` at `"\n"`. Both are pure Canon over
`ByteAt` and `Substring`, and linear: a `Substring` is a view of the
bytes it slices, and a list appended to where it ends grows in place,
so a split allocates each piece once and copies no text.

## Searching: `StartsWith`, `EndsWith`, `Contains`, `Trimmed`

```canon
Stdout => Run {
    Trimmed("  # title  ") -> (
        * Trimmed => Unit {
            Trimmed
                -> StartsWith("#")
                -> And(Trimmed -> EndsWith("title"))
                -> And(Trimmed -> Contains(" "))
                -> String
                -> Print(Stdout)
        }
    )
    Ok()
}
```

`text -> StartsWith(prefix)`, `EndsWith(suffix)` and `Contains(part)`
compare bytes in place, allocating nothing; a pattern longer than the
text is `False`. `Trimmed` drops the spaces, tabs, carriage returns and
newlines at both ends with one `Substring`. All four are pure Canon over
`ByteAt`, and `Split` finds its separators the same way.

## HTTP Client: `Url`, `Fetched`

```canon
Client * Stdout => Run {
    Url("https://example.com")?
        -> Fetched(Client)?
        -> Print(Stdout)
    Body("{\"q\":1}")
        -> Fetched(
            Client
            * Method("POST")
            * RequestHeaders("content-type: application/json")
            * Url("https://example.com/search")?
        )?
        -> Print(Stdout)
    Ok()
}
```

`Url(s)` validates (scheme, non-empty host). `url -> Fetched(Client)?` is a
GET; the five-input form takes the `Method`, the `RequestHeaders` as
`name: value` lines, and the `Body`. HTTP and HTTPS both work. A 2xx
answers with the response body; any other status is the `HttpError`
(`HTTP 404: …`, the body after the colon), and a transport failure is
`transport error-code NN: …` with the `wasi:http` `error-code` case
number. The request goes out through `wasi:http/client` — the
component imports the standard interface and any WASI HTTP host can
serve it — and the chain waits for the response. A `Client * Request =>
Response` handler fetches the same way, so a webhook can call another
service before it answers.

## TCP: `Host`, `Port`, `Socket`

```canon
Stdout => Run {
    Host("localhost")
        -> Socket(Port(6379))?
        -> Bytes("PING\r\n")?
        -> Received?
        -> Print(Stdout)
    Ok()
}
```

`host -> Socket(Port(n))?` looks the host up — a name or an IPv4
address — and connects to its first IPv4 address. `socket ->
Bytes(…)?` writes every byte and gives the socket back, so a chain
goes on; `socket -> Received?` is the bytes that have arrived,
up to 64 KiB, as a `String` (read with `ByteAt`, build with `Byte(n) ->
String`). A protocol's framing is ordinary Canon: read again until a
message is whole. Every failure is the `SocketError`, named as
`wasi:sockets` names it (`connection-refused`, `name-unresolvable`),
and `closed` once the peer has closed.

## HTTP Server: `Request`, `Response`

```canon
Request => Response {
    Request.header("authorization") -> (
        * None { Body("who?") -> Response(Headers() * Status(401)) }
        * Some<String> {
            Body(`hello {String}`)
                -> Response(Headers().set("content-type" * "text/plain") * Status(200))
        }
    )
}
```

A `Request => Response` entry is the HTTP handler. The request is read
through its bindings: `Request.method()` is the method (`"GET"`, …),
`Request.path()` the path with its query (`None` when the request
carries none), `Request.header(name)` the first value of that header (`None`
when absent), and `Request.body()` the body as a `Stream<String>`. A
response is `Response(Body * Headers * Status)`; `Headers()` starts
empty and `.set(name * value)` adds a header. A `Chunks` body
(`Chunks = Stream<String>`) in place of the `Body` streams the response
chunk by chunk as the handler produces it:

```canon
Request => Response {
    Request
        .body()
        -> Mapped((String) => String { String -> Uppercased })
        -> Chunks
        -> Response(Headers() * Status(200))
}
```

## `Json`

`Json = String`: JSON-encoded text. Object and array **literals are
first-class expressions**, part of the prelude — nothing to import:

```canon
Doc = String

Labeled = Json

Int => Labeled {
    {"answer":Int,"doubled":Int -> Product(2),"ok":True()}
}

Stdout => Run {
    Doc("[1, 2, 3]")
        -> Json?
        -> Print(Stdout)
    Encoded(42) -> Print(Stdout)
    {"a":1,"b":[true,false,null]} -> Print(Stdout)
    Labeled(42) -> Print(Stdout)
    Ok()
}
```

- **Static** literal members are baked into a constant at parse time
  and work in every world, including HTTP handlers.
- **Interpolated** members convert at runtime via `-> Encoded`
  (`Encoded = Json`, family members for `Bool`, `Float`, `Int`,
  `String`; newtype chains follow to their base member). `Float`
  renders its shortest round-trip decimal; `NaN` and the infinities
  render as `null`.
- A list is an array: `-> Json` encodes each element through
  `-> Encoded` (`List("a" * "b") -> Json` is `["a","b"]`).
- `Json("…")` validates a *runtime-built* string (full JSON grammar,
  pure Canon); feeding it a static literal the literal form can
  express is a checker error — the literal is the one spelling.
- Read and write a whole type by its shape — `json -> Person?` for
  `Person = Age * Role * User` reads `{"age":…,"role":…,"user":…}`,
  and `person -> Encoded` writes it back; `FooBar => JsonKey {
  "fooBar" }` names a key the type's name can't spell (see [Reading and
  Writing JSON](../spec/types.md#reading-and-writing-json)). Underneath are
  `json -> Field("key")` (the raw text of an object field),
  `json -> Elements` (an array's values, each one's raw text),
  `json -> Decoded` (a JSON string's contents, escapes handled),
  `json -> Number` (a number, as an `Int`) and `json -> Bool`.

## Prelude equations experiment

The toolchain build reads two small specifications in
`packages/canon/src/`. Only the prelude build reads `.eq` files.
Application code still uses ordinary Canon and `list -> Sort`.
Equations in `.can` files keep their existing test semantics.

In `ord.eq`, each equation says exactly when an output tag holds.

```text
Int^2 => Ord {
    Greater = Int.2 -> Lt(Int.1)
    Less = Int.1 -> Lt(Int.2)
}
```

There are three possible observations of the two strict comparisons.
For each row the build requires exactly one of `Less`, `Equal`, and
`Greater`. It checks inversion and transitivity of the induced
non-strict comparison. Three ranks cover every ordering of a triple,
assuming the primitive strict order on integers and strings. Adding
an unordered value exposes the problem with these equations on
`Float`. They would identify `1` with `NaN` and `NaN` with `0` while
still putting `1` after `0`.

In `sort.eq`, `List` denotes the input and `Sort` denotes the unknown output.

```text
<T: Ord>(List<T>) => Sort<T> {
    Sort -> Ascending = True()
    (Pivot<T>) => (Sort -> Ties(Pivot) = List -> Ties(Pivot))
}
```

- `Ascending` means each element is at most its successor.
  The experiment also understands `Descending`.
- For **every** pivot of type `T`, `Ties` selects the complete sequence
  of elements that compare `Equal` to that pivot. Equality here preserves
  each element and its position within the group. For tickets A, B, C
  with priorities 2, 1, 2, the only valid result is B, A, C.

For a total preorder, the groups partition the input. The first law
fixes the order of the groups and the second fixes their contents,
including duplicates. This characterizes a unique stable sort.
A user-defined `Ord` remains an assumption. The generic bound alone
checks availability of a constructor.

### What runs at build time

The search enumerates list expressions of up to eight nodes on small
inputs. The examples guide the search. A separate check admits only
plans it can justify by induction.

1. Below length two, return the input. Otherwise the two pieces must
   cover it in order without overlap. Recursive calls must shrink,
   and each piece must be ordered before the two cursors start.
2. Each step emits one head and advances that cursor. The checker
   enumerates the relative ranks of both heads and an arbitrary
   element of the opposite suffix. The emitted head must be no greater
   than any remaining element. A right head may cross only strictly
   greater left elements. With either side exhausted, append the other.
3. Of the accepted plans, the build prefers balanced recursion.
   The generated programs in Cargo's `OUT_DIR` use ordinary Canon.
   The emitter, cursor arithmetic and WebAssembly lowering are trusted.
   The checker establishes the abstract plan's obligations only.

The observations are part of this small build-time experiment. They
have no runtime representation. The generated `Sort<T>` alias preserves
the existing call syntax. A value carrying that name alone provides
no guarantee that a particular input was sorted.
