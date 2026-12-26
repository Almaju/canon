# The World and Waiting

Two questions matter when reading a passage: what can it touch, and can it
wait? The header answers the first. Nobody has to ask the second: the
compiler works it out.

## The Header Says What It Touches

What a passage touches stands after `!` in its header, and each line that
touches it starts with `!`:

```canon
Greeted = Nothing
Name = Text

Name -> Greeted ! Output
  ! new Output = old Output then "hello, {Name}"

Run -> 0 ! Output
  ! Greeted(Name = "ada")
```

- A passage that asks another that touches something touches it too, and
  its header says so. One without `!` only computes.
- The compiler holds the two together: a line that touches the world
  without `!` is refused, a `!` on a line that only computes is refused,
  and so is touching what the header leaves out.
- Lines that act come first, so a review sees them together.

`new Output = old Output then X` is a law about the screen before and
after: what was there stays, and X comes next, on a line of its own. X may
be a text, a number, a `Bool`, JSON or HTML. What must appear in order goes
in one line, joined by `then`. `Errors` is the error output, written the
same way.

## What Can Be Touched

Each WASI interface a program reaches has a name: `Output`, `Errors`,
`Input`, `Environment`, `Exit`, `Clock`, `MonotonicClock`, `Random`,
`Client` for the network. The system gives them to the entry, and to
nothing else: what `Run` lists after `!` is the whole authority of the
program, and its component imports those interfaces and no others. A
passage gets one from whoever asks it.

One that only reads takes the thing as an input:

```canon
Clock -> Stamped
  ! Stamped = Unix(Clock)

Run -> 0 ! Clock & Output
  ! new Output = old Output then Stamped(Clock)

Stamped = Unix
```

`Clock -> Stamped` shows where its answer comes from. A test receives what
its header names in the same way.

Files remain a gap: a `Path` still comes from a `Text`, not from what the
host opened for the program, and the header does not say that a file is
read.

## Places

A **place** is a type whose value outlives the program. One passage says
where it is kept, a JSON file in the folder the program runs in:
`Todos -> Place`. What [answers a request](#addresses) names it after `!`,
and its laws say what it holds before (`old`) and after (`new`):

```canon
Delete("/todos/{Id(Todo)}") -> 204 | 404 | 500 ! Todos
  ! new Todos = old Todos without old Todo

Get("/todos") -> (200 & Todos) | 500 ! Todos

Id = Text

Put("/todos/{Id(Todo)}/done") -> (200 & new Todo) | 404 | 409 | 500 ! Todos
  ! new Todo = old Todo with Done when old State = Open
  409 when old State = Done

State = Done | Open
Title = Text where 1 <= Length(Title) <= 100
Todo = Id & State & Title
Todos = (Id -> Todo)

Todos -> Place
  Place = "todos.json"
```

- `Todos = (Id -> Todo)` is a **table**: one `Todo` for each `Id`. It is
  empty until something is written; any other place needs its file first.
- `with` changes the parts it names and keeps the others. `without` takes
  a row away. What no line changes stays as it was.
- A line without `!` changes nothing: it is a fact the change must keep,
  such as `Worth(new Accounts) = Worth(old Accounts)`.
- Requests that change one place take turns, so none of them is lost.
- One request changes one place. What must change together is one type.
- The conditions of the types hold in the file too: a place that cannot be
  read as its type answers `500`, and is left as it is.

Places are for addresses only: a `Run` reads and writes a `File`.

## Addresses

An **address** is a passage from a method and a path to a status:
`Delete`, `Get`, `Patch`, `Post` or `Put`. The addresses of a module are an
[HTTP service](./passages.md#the-entry).

- A hole in the path is an input. `{Name}` is that part of the path, read
  as a `Name`. `{Id(Todo)}` is the `Id` of a row, and the `Todo` is that
  row. A plain word wins over a hole: `/hello/world` before
  `/hello/{Name}`.
- The other inputs are read from the body, a JSON object: `Post("/todos") &
  Title` takes `{"title":"Buy milk"}`.
- The answer is a status alone, or with what is sent: `200 & Todos`. JSON,
  HTML and texts are sent with their own content type. A refused status
  has no body.

The header lists every status that can be answered, and no other. Besides
those the laws give, three come by themselves:

| Status | When |
|---|---|
| `400` | the body cannot be read as what the header asks |
| `404` | no such row, or a part of the path cannot be read |
| `500` | the place cannot be read or written |

An address nobody wrote answers `404`. For the rest of HTTP, such as
headers, write [`Request -> Response`](../reference/stdlib.md#http-server-request-response).

## Waiting Is Inferred

A passage **waits** if it asks for a host function that waits, reads a
[stream](#streams), or asks another passage that waits. The compiler
computes this over the whole program, and inserts the waiting where the
answer is used:

```canon
Run -> 0 | 1 ! Client & Output
  ! new Output = old Output then Fetched(Url("https://example.com"))
```

- **No function coloring.** A passage that waits is asked as any other. If
  one starts to wait tomorrow, nothing that asks it changes.
- **No executor to choose.** The runtime is the host's implementation of
  WASI Preview 3's async ABI, fixed by the Component Model.

`Future(T)`, the type of an answer that is not there yet, appears only in
[binding files](./compilation.md#binding-files). `canon inspect` shows
which passages the compiler marked as waiting.

## Streams

A `Stream(Text)` is a text that comes in pieces, one at a time, as they are
asked for. A piece of `Read(Input)` or of a file is whatever the host read
at once: it is not a line, and may end inside a multi-byte character.

```canon
Run -> 0 | 1 ! Input & Output
  ! new Output
    = old Output then Printed(Stream = Mapped(Read(Input) & (Text -> Text = Uppercased(Text))))
```

This program never holds more than one piece, because `Printed` writes each
as it comes.

A stream comes from `Read(Input)`, `Read(File)`, the `Chunks` of a request,
a list (`Stream = ("a" then "b")`), or from a value that is stepped until
it gives `Nothing`:

```canon
Counter = Int
Line = Text

Run -> 0 ! Output
  ! new Output
    = old Output
        then Text(
               Taken(
                 Unfolded(
                   Counter = 1
                   & (Counter -> Step | Nothing = Step(Counter = Counter + 1 & Line = "{Counter} "))
                 )
                 & 3
               )
             )

Step = Counter & Line
```

- `First(Stream)` takes one piece, or `Nothing` at the end.
- `Folded(Stream & Start & …)` goes through all of them.
- `Text(Stream)` puts the rest together.
- `Mapped(Stream & …)` changes each piece, and `Taken(Stream & 3)` stops
  after three.
- A response whose body is `Chunks` is sent piece by piece.

Nothing is read until something asks, and a stream nobody asks is never
read. A `Stream` of anything but `Text` is refused: see the
[codegen gaps](../reference/codegen-gaps.md).

## Two at Once

Two host calls that wait run at once when they are asked together:

```canon
Run -> 0 ! MonotonicClock & Output
  ! new Output = old Output then Length(Parallel(Slept(Duration = 1) & Slept(Duration = 2)))
```

`Parallel(A & B)` waits for both and gives a list, A's answer first.
`Race(A & B)` gives the first answer and cancels the other. Each side is
the call of a host function that waits, as `Slept` is; anything else is
refused. There is nothing else to cancel: what nobody asks for never runs.
