# Standard Library

The standard library is embedded in the compiler: nothing to install,
nothing to import — referencing a stdlib type by name (`File`, `Now`,
`Random`) loads its module automatically, and a name that clashes with
one of your own types is a compile error.

Each file states [laws](./laws.md), and the compiler finds the programs of
about half of them, [stable sorting](./sorting.md) and the balancing of
`Map` among them. The others are definitions.
For wrappers over standard WASI interfaces, see
[Using WASI Interfaces](./wasi.md).

Every name `canon` declares is in scope without an import. Your own
package may declare the same name, and an import line then says which is
meant ([imports](../spec/modules.md#imports)).
The complete set, internal helpers included, is the index of the
[generated API reference](https://almaju.github.io/canon-packages/canon/api/), which `canon doc`
derives from the stdlib source itself and therefore cannot drift from
it. This page is the prose the generator has no way to write.

---

## Clocks and Randomness

```canon
Run -> Nothing ! Clock & MonotonicClock & Output & Random
  ! new Output
    = old Output then Mark(MonotonicClock) then GetRandomU64(Random) then Now(Unix(Clock))
```

`Mark` reads the monotonic clock, in nanoseconds. `GetRandomU64` draws from
the WASI CSPRNG. `Unix(Clock)` is the wall clock in seconds, and `Now` the
RFC 3339 text of it, formatted by a calendar written in Canon.
`Slept(Duration = 1000000)` waits that many nanoseconds, with
`! MonotonicClock` in the header.

## Dates: `Date`, `Weekday`, `Hour`, `Minute`, `Second`

```canon
Run -> Nothing ! Clock & Output
  ! new Output
    = old Output then Year(Date(Unix(Clock))) then Weekday(Unix(Clock)) then Hour(Unix(Clock))
```

`Date(Unix)` is a `Civil`, made of a `Day`, a `Month` and a `Year` of the
proleptic Gregorian calendar. `Weekday` is ISO — Monday is `1`, Sunday is
`7`. `Hour`, `Minute` and `Second` are the time of day, in UTC like
everything else here.

## The Environment: `Args`, `Cwd`, `EnvironmentVariable`

```canon
Run -> Nothing | Text ! Environment & Output
  ! new Output
    = old Output
        then Length(Args(Environment))
        then Required(EnvironmentVariable("HOME") & "HOME is not set")
```

`EnvironmentVariable("HOME")` is the variable's value, or `Nothing` when it
is unset. `Cwd(Environment)` may be `Nothing` too.

## Standard Input: `Input`

```canon
Run -> Nothing | Text ! Input & Output
  ! new Output = old Output then Length(Lines(Text(Read(Input))))
```

`Read(Input)` is a `Stream(Text)`, pulled a chunk at a time, and `Text(…)`
drains it to its end. `First`, `Folded`, `Mapped` and `Taken` work on the
chunks as they arrive, and `Printed(Stream)` writes them out as they come —
see [Streams](../spec/effects-and-async.md#streams).

## Files: `File`, `Folder`, `Path`, `Contents`, `IoError`

```canon
Run -> Nothing | Text ! Disk & Output
  ! new Output
    = old Output
        then Text(Read(File = Written(Contents = "hello from canon" & Path = "/tmp/greeting.txt")))
```

```text
Contents & Path -> Written | IoError ! Disk
File -> Read | IoError ! Disk
Folder -> Listed | IoError ! Disk
Listed = Files & Folders
```

`Read(File)` opens the file and gives its contents as a `Stream(Text)`. An
`IoError` is the `error-code` case of `wasi:filesystem`, `no-entry` for a
missing file, and a relative path is relative to the working directory.
A stream is read once: the checker refuses a second read of the same
`Read`, or one inside a passage run for each item of a list, which would
find nothing left. `Text(Read)` once gives the whole text to use again.
`Written(Contents & Path)` creates or truncates, and gives the path back, so
a write leads straight into a read, as above. `Listed(Folder)` holds the
`Files` and the `Folders` of a folder, each the folder's path, `/`, then the
entry's name, in alphabetical order. Anything that is neither a regular
file nor a folder (a symbolic link, a device) is left out.

## Map and Set

Sorted, immutable collections in **pure Canon** — each operation stated by
what it does to the list of entries
([a view of a type](./laws.md#a-view-of-a-type)), for any key that has an
`Order`. A `Map` is a balanced tree, so finding, inserting or removing a key
walks one path from the root, not every key. Whatever the insertion order,
the entries are in the order of their keys (of course they are).

```canon
Ages = Map(Text & Int)

Nothing -> Ages
  Ages = Inserted(Key = "bob" & Inserted(Key = "ada" & Map(Text & Int)() & Value = 36) & Value = 41)

Run -> Nothing | Text ! Output
  ! new Output
    = old Output
        then Json(Keys(Ages()))
        then Required(Value(Key = "ada" & Ages()) & "absent")
        then Length(Added(Added(Set(Text)() & "b") & "b"))
```

- `Map`: `Inserted(Key & Map & Value)`, `Removed(K & Map)`,
  `Contains(Key & Map)`, `Value(Key & Map)` or `Nothing`, `Keys`, `Values`,
  `Length`.
- `Set`: `Added(Set & T)`, `Removed(Set & T)`, `Contains(Set & T)`,
  `Length`, and `Items`, its members in order.

The empty collection is the one place where the types are written
(`Map(Text & Int)()`); everything after takes them from the value it is
given. Both double as reference code for [types that contain
themselves](../spec/types.md#types-that-contain-themselves).

## Conversions: `Int`, `Byte`, `Lowercased`, `Uppercased`

`Text(42)` is `"42"`, which `Int` reads back as `42`. `Text(2.5)` is the
shortest decimal that reads back as the same `Float`, never in exponent
notation, with `NaN`, `Inf` and `-Inf` spelled so. A hole in a text converts
the same way. The other direction may refuse: `Text -> Int | MalformedInt`.

`Byte` picks the character reading: `Text(Byte = 42)` is `"*"` — a name for
the other meaning is what names are for. `Uppercased` and `Lowercased`
map ASCII case.

## Cutting Texts: `Substring`, `Split`, `Lines`, `Trimmed`

```canon
Run -> Nothing ! Output
  ! new Output
    = old Output
        then Substring("canonical" & From = 1 & To = 5)
        then Length(Split(Separator = "," & "a,b,c"))
        then Trimmed("  # title  ")
```

This prints `canon`, `3` and `# title`. `Substring` counts from 1 and
includes both ends; a bound past either end keeps what lies inside the text.

`Split` cuts a text at every `Separator`: two in a row leave an empty
element, and a text without any is a list of one. `Lines` is `Split` at
`"\n"`. Both are linear, since a `Substring` is a view of the bytes it cuts.
`Trimmed` drops the spaces, tabs, carriage returns and newlines at both ends.

## Searching: `StartsWith`, `EndsWith`, `Contains`

`StartsWith("canon" & "can")`, `EndsWith` and `Contains` say whether the
second text is found in the first, comparing bytes in place, and allocating
nothing.

## HTTP Client: `Url`, `Fetched`

```canon
Run -> Nothing | Text ! Client & Output
  ! new Output
    = old Output
        then Fetched(Url("https://example.com"))
        then Fetched(
               Body = "{{\"q\":1}}"
               & Method = "POST"
               & RequestHeaders = "content-type: application/json"
               & Url("https://example.com/search")
             )
```

`Url(Text)` refuses what is no address (scheme, non-empty host).
`Fetched(Url)` is a GET; with more given it takes the `Method`, the
`RequestHeaders` as `name: value` lines, and the `Body`. HTTP and HTTPS both
work. A 2xx answers with the response body; any other status is the
`HttpError` (`HTTP 404: …`, the body after the colon), and a transport
failure is `transport error-code NN: …` with the `wasi:http` `error-code`
case number. A service fetches the same way, with `Request -> Response !
Client`, so a webhook can call another before it answers.

## TCP: `Host`, `Port`, `Socket`

```canon
Run -> Nothing | Text ! Network & Output
  ! new Output
    = old Output
        then Received(Socket(Bytes = "PING\r\n" & Socket(Host = "localhost" & Port = 6379)))
```

`Socket(Host & Port)` looks the host up — a name or an IPv4 address — and
connects to its first IPv4 address, which touches the `Network`.
`Socket(Bytes & Socket)` writes every byte and gives the socket back.
`Received(Socket)` is what has arrived, up to 64 KiB, as a `Text` (read with
`ByteAt`, build with `Text(Byte)`). A protocol's framing is ordinary Canon:
read again until a message is whole. Every failure is the `SocketError`,
named as `wasi:sockets` names it (`connection-refused`,
`name-unresolvable`), and `closed` once the peer has closed.

## HTTP Server: `Request`, `Response`

A service is usually written as its
[addresses](../spec/effects-and-async.md#addresses), such as
`Get("/todos") -> (200 & Todos) | 500 ! Todos`. `Request -> Response` is the
form below them, where a program reads and sends everything itself:

```canon
Request -> Response
  Response = Response(
    Body = "hello {Header(Request & "authorization")}"
    & Headers(Headers() & "content-type" & "text/plain")
    & Status = 200
  )
    when Header(Request & "authorization") != Nothing
  Response = Response(Body = "who?" & Headers() & Status = 401)
    when Header(Request & "authorization") = Nothing
```

`Request -> Response` makes the program a service. `Method(Request)` is the
method (`"GET"`, …), `Path(Request)` the path with its query, or `Nothing`,
and `Header(Request & "…")` the first value of that header, or `Nothing`.
`Text(Chunks(Request))` is the whole body. A response is made of a `Body`,
`Headers` and a `Status`: `Headers()` is none, and
`Headers(Headers() & "content-type" & "text/plain")` adds one.

`Chunks` is a `Stream(Text)`: the body of a request as it arrives, and in
place of the `Body`, a response sent piece by piece as it is made:

```canon
Request -> Response
  Response = Response(
    Chunks = Mapped(Chunks(Request) & (Text -> Text = Uppercased(Text)))
    & Headers()
    & Status = 200
  )
```

## `Json`

A `Json` is a text in JSON. Objects and arrays are written as they are:

```canon
Int -> Labeled
  Labeled = {"answer":Int,"doubled":Int * 2,"ok":True}

Labeled = Json

Run -> Nothing | Text ! Output
  ! new Output = old Output then Encoded(42) then Json("a" then "b") then Labeled(42)
```

- A member that is not JSON's own is a value of Canon, encoded as it is
  shown. `NaN` and the infinities become `null`.
- `Json(List)` encodes each element: `Json("a" then "b")` is `["a","b"]`.
- `Json(Text)` checks a text made at run time, and refuses it with
  `MalformedJson`.
- A whole type is read and written by its shape: `Person(Json)` and
  `Encoded(Person)` go to and from `{"age":…,"role":…,"user":…}`, see
  [Reading and Writing JSON](../spec/types.md#reading-and-writing-json).
  Underneath are `Field(Json & "key")` (the raw text of an object's field),
  `Elements(Json)` (the raw text of each value of an array), `Decoded(Json)`
  (what a JSON string says), `Number(Json)` and `Bool(Json)`.
