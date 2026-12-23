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

- **Ordering is never yours to choose.** Product fields, union
  variants, declarations in a file, dispatch arms — everything whose
  order carries no meaning must be in alphabetical order, enforced by
  the compiler. (Where order *does* carry meaning — call operands, list
  elements — it is never touched.)
- **Formatting is part of the language.** There is one canonical
  layout, `canon check --fix` produces it mechanically, and a file that
  deviates from it does not compile. There is no style guide because
  there is nothing left to have an opinion about.
- **Every call has one spelling.** `B(a)`, `a.B()`, and `a -> B` would
  be three ways to write one call, so the formatter rewrites them all to
  the canonical form: values flow through pipes, literals are born in
  the parens — except an FFI binding call (`request.path()`), whose
  camelCase name has no PascalCase constructor to pipe through, so the
  dot survives as the one spelling for *that* call. See
  [Expressions and Dispatch](./spec/expressions.md).
- **One construct per job.** There is no `if`/`else` *and* `match` —
  there is dispatch. No `while` *and* `for` *and* recursion — there are
  collection operations and recursion.

The payoff compounds: two programmers writing the same program produce
the **same bytes**. A diff shows exactly the lines whose meaning
changed. "Moved a declaration" disappears as a category of change, and
so does every argument it used to start.

## Types Are the Only Names

A variable named `userList` that holds a map, a function named
`validate` that also saves, a parameter named `data`: names lie; types
don't. So Canon keeps only the names the compiler can check — **type
names** — and removes every other kind:

- **No local variables.** Values thread through the `->` pipe. To name
  an intermediate value, give it a *type* — the name is then checked,
  not decorative.
- **No parameter names.** A function's input is a product of types, and
  the body refers to each value by its type. Two inputs of the same
  type must be told apart by a newtype (`OtherUser = User`) — and that
  newtype documents *why* there are two.
- **No function names.** Every callable is a constructor, named after
  the type it produces. An operation that gives a value back changed —
  a command — is named by the **message** it takes: inserting into a
  `Map` is `map -> insert(Key("k") * Value("v"))`, with `Insert = Key *
  Value` a type of its own. The naming treadmill — `fromX`, `toX`,
  `parseX`, `tryX` — disappears because there is nothing left to name,
  and a message is data: it can be logged, stored, and replayed.
- **No comments.** If code needs explaining, the fix is a better type,
  not prose the compiler can't check and the next edit won't update.

One consequence deserves its own line: **conversion is construction.**
Turning a value into a `T` is spelled by constructing a `T` —
`String(42)`, `Int("42")?` — because that is what it is. And when a type
declares its own validating constructor, invalid values of it cannot
exist: callers are forced through the validation by the type system,
which is Canon's entire encapsulation story.

## Say What, Not How

An algorithm is a choice too. Ask ten programmers to sort a list and you
get ten loops, each one to be read, trusted and maintained. What they
agree on is what a sorted list *is*. So a Canon constructor may leave its
body out and state its **laws**:

```canon
Percent = Int

Int => Option<Percent>

Percent -> ge(0) = True()
Percent -> le(100) = True()
```

A type name in an equation stands for any value of that type. The
compiler finds a body that obeys the equations, or refuses the file. The
reviewer reads two lines that say what a percentage is, and there is no
test of the bounds to get wrong.

- **A law is Canon.** It uses the types, the pipes and the equations the
  rest of the language does. There is no proof language beside it.
- **A test is the same equation about one value.** The laws say what
  holds for all, and a few examples check that the laws mean what you
  think.
- **The standard library is the proof of use.** None of its constructors
  has a body: `sort` says that the result ascends and that ties keep
  their order, `Map` says what each operation does to its list of
  entries, and neither mentions a midpoint or a rotation.

This has limits, and they are part of the design. About half of the
standard library's laws leave the compiler something to find. The others
are definitions, which say the answer outright because no shorter law is
known. A law the compiler cannot solve is an error, never a guess. And a
body found is only as right as its law: [Laws](./reference/laws.md) says
what is proved, what is tested and what is trusted.

## Branching Is Dispatch

Canon has exactly one way to make a decision: pipe a union value into
one handler per variant. The handlers must cover every variant, in the
union's order, with no wildcard — adding a variant breaks every
dispatch that forgot it, at compile time.

This is not pattern matching bolted onto an expression language; it is
the algebra taken literally. A union is a sum, a handler group is a
product, and dispatch is the isomorphism between `(A + B) -> R` and
`(A -> R) * (B -> R)`. Even `Bool` is an ordinary union
(`False + True`), and `if` is just dispatch on it — which is why `if`
does not exist. The construct scales without help: an HTTP route table
is literal dispatch on the path, a web app's reducer is dispatch on the
message, so there is no router DSL and no state-machine library.

## Having a Value Is Having the Capability

Most languages answer "what can this function touch?" with nothing: any
line can open a socket, read a file, or check the clock. Canon answers
with the signature, because effects are **values**:

- Reaching the host requires its **capability**: the clock is a
  `SystemClock`, standard output a `Stdout`, the arguments an
  `Environment`. Only the entry receives them (`Stdout * SystemClock =>
  Run`) or a test, so every function that reads the clock says so in
  its signature, and a test that names none is pure.
- Dependencies thread explicitly. A function that queries a database
  takes the connection as an input; there are no globals, no
  singletons, no service locators, and no hidden filling-in of an
  omitted argument.
- Effects can leave **evidence**. A write returns a `Written` value; a
  downstream function that takes `Written` instead of `Path` demands
  proof the write happened — sequencing enforced by types, with no new
  machinery.

The guarantee survives compilation: a Canon program is a WebAssembly
component with **no ambient authority**: its world imports the
interfaces its entry receives and nothing else, so its reach is bounded
by the capabilities its host hands it. That makes even machine-generated code
safe to run — the sandbox is the type discipline, continued at the ABI.

## Async Is a Property of Types, Not Syntax

`async` and `await` are bookkeeping the compiler can do. In Canon,
whether a function suspends is *inferred*: a host binding whose
interface is asynchronous returns a `Future<T>`, and wherever a
`Future<T>` meets a position expecting `T`, the compiler inserts the
await and propagates suspension up the call graph. You write
straight-line pipes; there is no function coloring, no executor to
pick, and no keyword to forget. Concurrency is two combinators over the
futures you already have — `parallel` fans out, `race` returns the
winner and cancels the loser.

## The Structure Is the Declaration

Configuration files restate what a project's shape already says, so
Canon has none:

- **Imports the compiler writes.** Files are named after the type they
  declare (`http-server.can` ⇄ `HttpServer`), so a name from another
  folder needs only where it comes from — `Id <- user`, one line per
  name — and `canon check --fix` writes exactly those lines. A reader
  sees where every name comes from; no author chooses what to import.
- **No manifest.** A directory with `.can` files under `src/` is a
  package (its entry file found by shape, like the entry itself); a
  directory of packages is a workspace; a WIT file under `wit/` is an
  external import; a `<name>@<version>` entry of `src/` is a dependency,
  and its name is the version pin. There is no `canon.toml` and no
  lockfile, because the file tree already says everything they would.
- **No entry-point registration.** A program is whatever its types say
  it is: an arrow returning `Run` is a CLI command, an arrow returning
  `Response` is an HTTP service, a `Model => Html` view (with its init
  and update) is a browser app. Signatures select the world; nothing is
  named `main`.

## Small Decisions, Deliberately Strange

A few choices look wrong until the principle behind them is visible:

- **Indexing is 1-based**, everywhere: `at(1)` is the first element,
  `byteAt(1)` the first byte, `.1` the first positional field — one
  origin for every kind of access, and `substring(a * b)` is inclusive
  on both ends. There is no second convention to reconcile.
- **"Alphabetical" is byte-wise**, case-sensitively — the one ordering
  that needs no locale, no configuration, and no judgment.
- **Errors and absence are different things.** `Result` means *failed*,
  `Option` means *not there*; conflating them is how `null` happened.

## What Canon Refuses, and What Replaces It

| Removed | Replaced by |
|---|---|
| `if` / `else`, `match`, `switch` | dispatch on a union |
| `while`, `for` | collection operations and recursion |
| `let`, local variables | the `->` pipe and newtypes |
| parameter names | input products of distinct types |
| function names | constructors and messages |
| algorithms, where a law settles the answer | laws |
| comments | types and names the compiler checks |
| `import` / `use` | references resolved by file naming |
| package manifest, lockfile | directory structure (`src/`, `wit/`, `<name>@<version>`) |
| `async` / `await` | inferred suspension and auto-await |
| `null` | `Option<T>` |
| exceptions | `Result<T, E>` and `?` |
| style guides, formatter config | one canonical form, enforced at compile time |
| permission systems | capabilities as values |

Nothing on the left was forgotten; each was weighed and found to be a
choice the compiler could make better than a person. The
[Tour](./tour/hello.md) teaches what remains, a step at a time, running
in your browser.
