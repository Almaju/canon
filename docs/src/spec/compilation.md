# Compilation and the ABI

This chapter describes what the compiler does with a checked program and
what the resulting artifact is. The pipeline is **source -> parser ->
laws -> checker -> codegen**: the solver writes the bodies that
[laws](./passages.md#laws) define before the checker reads them. Codegen emits a WebAssembly core module
and wraps it into a **Component Model component** in-process:
the compiler, written in Canon, writes the module, `wit-component` the
component, no external toolchain is invoked, and `canon run` executes the result on an
embedded wasmtime.

## Artifacts

```sh
$ canon build my-app
Compiled to: my-app/build/my-app.wasm
WIT world : my-app/build/my-app.wit
```

- **`.wasm`**: a WASI Preview 3 component. Its imports are standard
  `wasi:*` interfaces and nothing else.
- **`.wit`**: the component's world, a human- and tool-readable
  statement of everything it imports and exports.

The WASI rc version is embedded in every interface name, so components
either match their host exactly or fail loudly at instantiation.

## Worlds

[The entry](./passages.md#the-entry) selects the world:

| Entry | World | Export |
|---|---|---|
| `Run -> Nothing` | `wasi:cli/command` | `wasi:cli/run.run` |
| `Request -> Response` | `wasi:http/service` | `wasi:http/handler.handle` |
| a page: `Nothing -> Init`, `Model -> Html`, `Model & Msg -> Model` | browser ([web target](../reference/web-target.md)) | core module + JS host |

The CLI and HTTP entries are lifted async and block where they wait,
letting nested suspending calls yield through the canonical ABI. The web target emits a
plain core module, not a component (browsers instantiate core wasm
directly).

## Memory Model

Canon has **no garbage collector** and no user-visible memory
syntax. Every value lowers to one of two places:

| Source concept | Lowering |
|---|---|
| `Int`, `Float`, `Bool`, and types made of one of them | wasm locals |
| `Text`, `List`, a type with parts or cases | the **bump heap** |

The bump heap is an arena: allocation moves a pointer forward. A call
that touches nothing of the world and whose answer is an `Int`, `Float`,
`Bool` or `Byte` gives back all it allocated when it returns; one
answering a `Text`, a list of those four, or parts that are each one of
these, keeps only its answer, moved down to where the call began. The rest of the heap is reclaimed
when the instance ends (a CLI run, one served HTTP connection). Recursive types are
boxed into it automatically. There are no lifetimes and no references
in source, and no program is ever rejected for memory reasons: every checked program
has a valid lowering. Values are immutable, so nothing allocated before a call can point
into what the call allocated: giving it back is safe, and the arena
model is observationally equivalent to precise reclamation -- the trade
is peak memory during a run, not correctness.

## Binding Files

All interop happens at the Component Model boundary, declared in
**binding files**: the `main.can` of an interface's module in a
versioned package directory (`wasi/cli@0.3.3/environment/main.can`),
whose path spells the WIT interface -- no directive, no header. A binding
is a header followed by the name of the WIT function, verbatim, where laws
would be. Its first input is the interface itself, which only the entry
receives ([What Can Be Touched](./effects-and-async.md#what-can-be-touched)):

```canon
Environment = Nothing

Environment -> GetArguments
  "get-arguments"

Environment -> GetEnvironment
  "get-environment"

Environment -> GetInitialCwd
  "get-initial-cwd"

GetArguments = List(Text)
GetEnvironment = List(GetEnvironmentItem)
GetEnvironmentItem = Text 1 & Text 2
GetInitialCwd = Nothing | Text
```

The loader binds each to `<urn>#<name>`, the URN read off the file's path.
The answer is a type named after the function, made of what the WIT
returns; a list of tuples names its element `Item`. A `result` gives two
answers, the value and its refusal (`Fields -> Append | HeaderError`).
Asking one is asking any passage: `Args = GetArguments(Environment)`.

A resource's functions bind the same way: a constructor gives the
resource (`Nothing -> Fields`, `"[constructor]fields"`), a static is a
function like any other, and a method takes the resource as one more input
(`Fields -> Clone`, `"[method]fields.clone"`). Inputs are written in
alphabetical order; the compiler passes them in the WIT's order.

Bindings are produced mechanically:

- `canon bindgen <wit-or-wasm>` emits one binding file per WIT
  interface (deterministic, alphabetical, `canon check --fix`-clean).
  Each interface is its own [module](./modules.md#imports), so
  names keep their WIT spelling: the two `now` functions of
  `wasi:clocks` both give a `Now`, imported as
  `Now from wasi.clocks.monotonic-clock` or `Now from wasi.clocks.system-clock`.
- `canon install` reads the WIT sources under the project's `wit/`
  directory and
  materializes bindings into `bindgen/` in the same versioned layout.
  Functions whose shape the codegen can't lower yet are **skipped with
  a printed reason**, never emitted broken.

## The WIT Mapping

- `bool` is `Bool`; `u8` to `s64` are `Int`, the declared width honoured at
  the ABI; `f32` and `f64` are `Float`; `char` and `string` are `Text`.
- `list<t>` is `List(T)`, `option<t>` is `Nothing | T`, and
  `result<t, e>` is the answers `T | E`.
- A `tuple` has its parts in order (`Text 1 & Text 2` when they share a
  type).
- A `record` is a type with parts, a `variant` or an `enum` a type with
  cases, `flags` a part of `Bool` for each.
- A `resource` is a type made of `Handle`.
- A `func` is a binding, and an `async func` one whose answer is a
  `Future(T)`.
- `stream<t>` and `future<t>` are `Stream(T)` and `Future(T)`.

Names convert mechanically: WIT's `incoming-request` is `IncomingRequest`.

A `Handle` cannot be copied or shown: it can only be given to bindings, and
the compiler emits the matching `resource.drop` when it goes out of use.
WIT's `own<t>` and `borrow<t>` are read off the WIT; source never mentions
them.

## The Stdlib Layering

The shipped standard library demonstrates the intended architecture and
has no privileged mechanism:

- **generated bindings** (under the stdlib's `bindgen/`): raw,
  machine-produced from vendored WASI WIT, regenerated and never
  hand-edited;
- **curated wrappers** (`canon/...`): Canon stated by laws, one
  main type per file.

Idiomatic code imports only `canon/...`. A direct import of a raw
binding works (everything is public) but gives up the curated names.

## Inspecting the Pipeline

```sh
canon inspect hello.can
```

It prints what the file is read as, before it reaches the checker or the
code generator, packed on one line: each piece starts with the letter that
says what it is, a text with its length, and a list ends with `;`
(`Fee = Int` is `t3:Fee;f1:3:Int;;`).
