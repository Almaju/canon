# The Philosophy

Most languages are designed by addition: a feature is useful, so it goes
in. Canon is designed by **subtraction**: a choice is discretionary, so
it goes out. Every idea on this page is an application of one rule —

> Wherever a choice is discretionary, the compiler removes the choice or
> enforces one answer.

## One Way to Do Everything

Give ten programmers a problem and most languages let them hand back
ten different-looking programs — braces here or there, `if` or `match`,
fields in whatever order they came to mind. None of those differences
mean anything. Canon deletes the noise at the root:

- **Ordering is never yours to choose.** The parts and cases of a type,
  the declarations of a file, the laws of a passage — everything whose
  order carries no meaning must be in alphabetical order, enforced by
  the compiler. (Where order *does* carry meaning — the elements of a
  list — it is never touched.)
- **Formatting is part of the language.** There is one canonical
  layout, `canon check --fix` produces it mechanically, and a file that
  deviates from it does not compile. There is no style guide because
  there is nothing left to have an opinion about.
- **One way to ask.** `X(Y)` is the X of Y: a part it has, what a passage
  gives for it, or the X of each of its items. There is no method call and
  no pipe beside it. See [Values and Holes](./spec/expressions.md).
- **One construct per job.** There is no `if`/`else` *and* `match` —
  there is one law per case. No `while` *and* `for` *and* recursion —
  there are collection operations and recursion.

The payoff compounds: two programmers writing the same program produce
the **same bytes**. A diff shows exactly the lines whose meaning
changed. "Moved a declaration" disappears as a category of change, and
so does every argument it used to start.

## Names the Compiler Checks

A variable named `userList` that holds a map, a parameter named `data`:
names lie; types don't. So Canon keeps one kind of name, the **type**, and
removes every other:

- **No local variables.** A name given to a value on a line is a type
  (`Total = Int("42") + 8`), so it is checked, not decorative.
- **No parameter names.** The header lists types, and the laws refer to
  each value by its type. Two inputs of the same type take two names
  (`Percent & Price -> Price`), which say *why* there are two, or are
  numbered (`Ticket 1 & Ticket 2`) when they play the same part.
- **No function names.** `Order -> Fee` is known by what it takes and what
  it gives, so the naming treadmill — `fromX`, `toX`, `parseX`, `tryX` —
  disappears. What turns a list into a list is named by its answer:
  `Sorted(List)`, `Reversed(List)`.
- **No comments.** If code needs explaining, the fix is a better type,
  not prose the compiler can't check and the next edit won't update.

One consequence deserves its own line: **conversion is asking.** Turning a
value into a `T` is spelled `T(…)` — `Text(42)`, `Int("42")` — because that
is what it is. And when a type states a condition (`Int where 0 <= Percent
<= 100`), values that break it cannot exist: every way to make one goes
through the condition, which is Canon's entire encapsulation story.

## Say What, Not How

An algorithm is a choice too. Ask ten programmers to sort a list and you
get ten loops, each one to be read, trusted and maintained. What they
agree on is what a sorted list *is*. So the lines under a header are
**laws**, which say what is true of the answer:

```canon
  Ascending(Sorted(List)) = True
  Ties(Tied = T & Sorted(List)) = Ties(Tied = T & List)
```

This is the library's `Sorted`, whole. A type name in a law stands for any
value of that type. The compiler finds a program that obeys the laws, or
refuses the file. The reviewer reads two lines that say what sorting is.

- **A line is true alone.** The lines have no order and no `else`: `Fee = 0
  when Total >= 100` holds whatever stands above it, so a diff of one line
  is a complete claim.
- **Every case has one answer.** Two lines that disagree, or a case nobody
  answers, are errors, told with the values that show it.
- **A test is the same equation about one value.** The laws say what
  holds for all, and a few examples check that the laws mean what you
  think.
- **The standard library is the proof of use.** `Sorted` says that the
  result ascends and that ties keep their order, `Map` says what each
  operation does to its list of entries, and neither mentions a midpoint or
  a rotation.

This has limits, and they are part of the design. About half of the
standard library's laws leave the compiler something to find. The others
are definitions, which say the answer outright because no shorter law is
known. A law the compiler cannot solve is an error, never a guess. And a
program found is only as right as its laws: [Laws](./reference/laws.md)
says what is proved, what is tested and what is trusted.

## Branching Is One Law per Case

Canon has exactly one way to make a decision: a law for each case, with
`when`. The laws must cover every case, exactly once — adding a case to a
type breaks every passage that forgot it, at compile time.

The condition names what is true rather than what was tested before it:
there is no "otherwise", so each line can be read, moved or deleted without
looking at the others. The construct scales without help: an HTTP route
table is a law per path, a web app's reducer a law per message, so there is
no router DSL and no state-machine library.

## A Header Says Everything That Can Happen

Most languages answer "what can this function touch?" with nothing: any
line can open a socket, read a file, or check the clock. Canon answers
with the header:

- **What it touches** stands after `!`: `Run -> 0 ! Clock & Output`. Only
  the entry receives those from the system, so every passage that reads the
  clock says so in its header, and one that says nothing only computes.
- **How it can fail** stands beside the answer:
  `Text -> Int | MalformedInt`. A refusal climbs by itself, and every
  header on its way lists it.
- **What it needs** is an input. A passage that queries a database takes
  the connection; there are no globals, no singletons, no service locators,
  and no hidden filling-in of what was left out.
- Changing the world is a law too, between before and after:
  `! new Output = old Output then "hello"`. The `!` in the margin marks
  the lines a review reads first.

The guarantee survives compilation: a Canon program is a WebAssembly
component with **no ambient authority**: its world imports the
interfaces its entry receives and nothing else, so its reach is bounded
by what its host hands it. That makes even machine-generated code
safe to run — the sandbox is the header, continued at the ABI.

## Waiting Is Inferred, Not Written

`async` and `await` are bookkeeping the compiler can do. In Canon,
whether a passage waits is *inferred*: it does when it asks for a host
function that waits, or for another passage that does, and the compiler
inserts the waiting where the answer is used. You write straight lines;
there is no function coloring, no executor to pick, and no keyword to
forget. Doing two things at once is two operations — `Parallel` gives both
answers, `Race` the first one, and cancels the other.

## The Structure Is the Declaration

Configuration files restate what a project's shape already says, so
Canon has none:

- **Imports the compiler writes.** Files are named after the type they
  declare (`http-server.can` ⇄ `HttpServer`), so a name from another
  folder needs only where it comes from — `Id & Name from user`, one line
  per module — and `canon check --fix` writes exactly those lines. A reader
  sees where every name comes from; no author chooses what to import.
- **No manifest.** A directory with `.can` files under `src/` is a
  package (its entry file found by shape, like the entry itself); a
  directory of packages is a workspace; a WIT file under `wit/` is an
  external import; a `<name>@<version>` entry of `src/` is a dependency,
  and its name is the version pin. There is no `canon.toml` and no
  lockfile, because the file tree already says everything they would.
- **No entry-point registration.** A program is whatever its types say
  it is: `Run -> 0` is a CLI command, `Request -> Response` an HTTP
  service, `Model -> Html` (with its start and its update) a browser app.
  Headers select the world; nothing is named `main`.

## Small Decisions, Deliberately Strange

A few choices look wrong until the principle behind them is visible:

- **Indexing is 1-based**, everywhere: `At(List & 1)` is the first element,
  `ByteAt(Text & 1)` the first byte, `Ticket 1` the first of two tickets —
  one origin for every kind of access, and `Substring` is inclusive
  on both ends. There is no second convention to reconcile.
- **"Alphabetical" is byte-wise**, case-sensitively — the one ordering
  that needs no locale, no configuration, and no judgment.
- **Errors and absence are different things.** A refusal has a name and
  climbs, `Nothing` means *not there* and is answered where it is met;
  conflating them is how `null` happened.
- **A type called `Sorted`.** An operation is named by its answer, never by
  a verb, so everything in a program is a thing that can be pointed at.

## What Canon Refuses, and What Replaces It

| Removed | Replaced by |
|---|---|
| `if` / `else`, `match`, `switch` | one law per case |
| `while`, `for` | collection operations and recursion |
| `let`, local variables, parameter names | the types of the values |
| function names | the types a passage goes between |
| `trait`, `impl` | a passage several types provide |
| algorithms, where a law settles the answer | laws |
| comments | types and names the compiler checks |
| hand-written imports | lines `canon check --fix` derives |
| package manifest, lockfile | directory structure (`src/`, `wit/`, `<name>@<version>`) |
| `async` / `await` | inferred waiting |
| `null` | `Nothing`, an answer the header lists |
| exceptions | refusals, which climb and are listed |
| style guides, formatter config | one canonical form, enforced at compile time |
| permission systems | what the header touches |

Nothing on the left was forgotten; each was weighed and found to be a
choice the compiler could make better than a person. The
[Tour](./tour/hello.md) teaches what remains, a step at a time, running
in your browser.
