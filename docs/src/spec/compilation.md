# Compilation and the ABI

This chapter describes what the compiler does with a checked program and
what the resulting artifact is. The pipeline is **source -> lexer ->
parser -> laws -> checker -> codegen**: the solver writes the bodies that
[laws](./functions.md#laws) define before the checker reads them. Codegen emits a WebAssembly core module
and wraps it into a **Component Model component** in-process:
`wasm-encoder` and `wit-component` produce the final `.wasm`, no
external toolchain is invoked, and `canon run` executes the result on an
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

The [entry-point rule](./functions.md#the-entry-point) selects the
world:

| Entry signature | World | Export |
|---|---|---|
| `Unit => Run` | `wasi:cli/command` | `wasi:cli/run.run` |
| `Request => Response` | `wasi:http/service` | `wasi:http/handler.handle` |
| `Model => Html` triple (+ `Unit => Init`, `Model * Msg => Model`) | browser ([web target](../reference/web-target.md)) | core module + JS host |

The CLI and HTTP entries are lifted async and block where they wait,
letting nested suspending calls yield through the canonical ABI. The web target emits a
plain core module, not a component (browsers instantiate core wasm
directly).

## Memory Model

Canon has **no garbage collector** and no user-visible memory
syntax. Every value lowers to one of two places:

| Source concept | Lowering |
|---|---|
| Scalar (`Int`, `Float`, `Bool`, erased newtypes of them) | wasm locals |
| Compound (`String`, `List`, product, union, recursive cell) | the **bump heap** |

The bump heap is an arena: allocation moves a pointer forward, nothing
is freed mid-run, and the whole heap is reclaimed when the instance
ends (a CLI run, one served HTTP connection). Recursive types are
boxed into it automatically -- there is no user-visible `Box<T>`.
There are no lifetimes, no `&`/`&mut`, no `Rc` in source, and no
program is ever rejected for memory reasons: every checked program
has a valid lowering. Values are immutable, so the arena model is
observationally equivalent to precise reclamation -- the trade is
peak memory during a run, not correctness.

## Binding Files

All interop happens at the Component Model boundary, declared in
**binding files**: the `main.can` of an interface's module in a
versioned package directory (`wasi/cli@0.3.3/environment/main.can`),
whose path spells the WIT interface -- no directive, no header. A binding is a
**string-anchored anonymous constructor**: an ordinary arrow whose body
is a single string literal naming the WIT fragment verbatim, minting a
result newtype per function so reference discovery resolves on the type
it constructs. Each takes the interface's **capability** first, the
zero-data type the file names after the interface, which only the entry
receives ([Capabilities](effects-and-async.md#capabilities)):

```canon
Environment = Unit

GetArguments = List<String>

Environment => GetArguments {
    "get-arguments"
}

GetEnvironment = List<GetEnvironmentItem>

GetEnvironmentItem = String^2

Environment => GetEnvironment {
    "get-environment"
}

GetInitialCwd = Option<String>

Environment => GetInitialCwd {
    "get-initial-cwd"
}
```

The loader lifts each constructor into an external function bound to
`<urn>#<fragment>`, deriving the URN from the file's vendored path. The
mint aliases the WIT return wholesale (`Option<String>`, a record's
product, `Unit` for a pure effect; a list of tuples whose parts share
one type names its element `Item`, the repetition `T^N`, since a
repetition only exists by name); a `result` return is the one
unwrapped shape -- the mint aliases the `ok` payload and the constructor
returns `Result<Mint, Err>`, so a wrapper's `?` still sees a `Result`.
The extern lowering resolves the alias chain to decode the return, and
call sites are ordinary construction (`Environment -> GetArguments -> Args`).

A resource's functions bind the same way, under their bare WIT name:
a constructor constructs the resource (`Unit => Counter {
"[constructor]counter" }`), a static is a function like any other, and
a method takes the resource handle as one more input (`Error => Trace {
"[method]error.trace" }`). Inputs are written alphabetically like every
product; the extern lowering passes them in the WIT's order.

One boundary remainder: a **camelCase body-less alias** whose first
input is a resource declared in the same file
(`method = (Request) => String`) survives in the hand-written
`wasi:http/types` binding file, whose calls the HTTP world emits
inline. The loader rewrites those to
`<urn>#[method]<resource>.<kebab-case-name>`. Any other camelCase
declaration -- in a binding file or anywhere else -- is a checker
error. Bound functions are first-class values like any other function.

Bindings are produced mechanically:

- `canon bindgen <wit-or-wasm>` emits one binding file per WIT
  interface (deterministic, alphabetical, `canon check --fix`-clean).
  Each interface is its own [module](./modules.md#imports), so
  names keep their WIT spelling: the two `now` functions of
  `wasi:clocks` both mint `Now`, imported as
  `Now <- wasi.clocks.monotonic-clock` or `Now <- wasi.clocks.system-clock`.
- `canon install` reads the WIT sources under the project's `wit/`
  directory and
  materializes bindings into `bindgen/` in the same versioned layout.
  Functions whose shape the codegen can't lower yet are **skipped with
  a printed reason**, never emitted broken.

## The WIT <-> Canon Mapping

| WIT | Canon |
|---|---|
| `bool` | `Bool` |
| `u8` ... `s64` | `Int` (declared WIT width honoured at the ABI) |
| `f32`, `f64` | `Float` |
| `char`, `string` | `String` |
| `list<T>` | `List<T>` |
| `option<T>` | `Option<T>` |
| `result<T, E>` | `Result<T, E>` |
| `result<T>` / bare `result` | `Result<T, Unit>` / `Result<Unit, Unit>` |
| `tuple<A, B>` | the product `A * B`, accessed positionally (`.1`, `.2`); a same-typed tuple collapses to `T^N` |
| `record { ... }` | product (fields alphabetical in source, WIT order at the ABI) |
| `variant` / `enum` | union |
| `flags` | product of `Bool` |
| `resource` | newtype over `Handle` (opaque) |
| `func` | body-less function |
| `async func` | body-less function returning `Future<T>` |
| `stream<T>` / `future<T>` | `Stream<T>` / `Future<T>` |

Identifier case converts mechanically: WIT `kebab-case` becomes
`camelCase` for functions and `PascalCase` for types
(`get-resolution` -> `getResolution`, `incoming-request` ->
`IncomingRequest`).

**Resources.** A WIT `resource` is modelled as `Foo = Handle`, where
`Handle` is a non-copyable, non-printable language primitive with
linear ownership: it can only be passed to binding functions and
dropped by going out of scope (the compiler emits the matching
`resource.drop`). WIT's `own<T>` / `borrow<T>` distinction is read off
the WIT and handled by the compiler; source never mentions it.

The resource's members become ordinary body-less functions: a
`[method]foo.bar` maps to a function whose first parameter is `Foo`
(the prefix is implicit), a `[static]foo.bar` to one with no `Handle`
parameter, and a `[constructor]foo` to one returning `Foo`.

## The Stdlib Layering

The shipped standard library demonstrates the intended architecture and
has no privileged mechanism:

- **generated bindings** (under the stdlib's `bindgen/`): raw,
  machine-produced from vendored WASI WIT, regenerated and never
  hand-edited;
- **curated wrappers** (`canon/...`): Canon stated by laws, presenting
  one primary type per file with capability discipline.

Idiomatic code imports only `canon/...`. A direct import of a raw
binding works (everything is public) but gives up the curated naming
and discipline.

## Inspecting the Pipeline

```sh
canon inspect tokens hello.can   # lexer output
canon inspect ast hello.can      # parser output
```

`inspect ast` is the fastest way to see how the parser understood a
Canon construct (dispatch, heap allocation, string handling, async
plumbing) before it reaches the checker or code generator.
