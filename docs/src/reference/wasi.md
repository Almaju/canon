# Using WASI Interfaces

Every Canon program is a WebAssembly component, so talking to the
outside world means importing **WIT interfaces**. Three layers are
involved; you normally only touch the top one.

## The layers

1. **The `canon` wrappers**: curated wrappers with Canon idioms
   (`Environment -> Args`, `SystemClock -> Unix`, `Exit -> Exited(1)`). This is the layer
   programs reach -- referencing a name like `Args` resolves to it
   automatically. See the [Standard Library](./stdlib.md).
2. **The `wasi/...` bindings**: machine-generated, one file per WIT
   interface, produced by `canon install` from vendored WIT. The
   stdlib wrappers consume these; user packages can too.
3. **The WIT itself**: the contract any component-model host
   understands.

There is no privileged mechanism for the stdlib: it vendors its WIT
sources under its `wit/` directory and runs the same `canon install`
any package would.

## Declaring imports with `wit/`

There is no manifest — putting a WIT source under the project's `wit/`
directory *is* the import declaration. Every immediate entry of `wit/`
is one source: a `.wit` file or a directory of them. (A `.wasm`
component is reported as skipped until the composition pipeline lands.)

```text
my-app/
  src/main.can
  wit/
    wasi/          # a directory of .wit files
      random.wit
```

Then materialize the bindings:

```sh
canon install          # writes bindgen/wasi/<pkg>@<version>/<interface>/main.can
```

(`canon build`, `run`, `check`, and `test` do this automatically when
the bindings are missing or stale.)

A dependency carries the WIT its own bindings import: `canon add`
vendors its `wit/` beside its sources, and `canon install` writes those
bindings into the dependency's own `bindgen/`, so its sources import
them by the path they use in its repository, and a program built on it
imports the dependency's interfaces. A dependency may also ship a
component that exports them, under `components/`: the build links it in
and the interface stops being an import. The `sqlite` package brings
`spin:sqlite` with a SQLite built for WASI: a database is a file in the
program's directory, under `canon run` or a stock `wasmtime run --dir .`.

Each generated file is pure source, no header. The versioned directory
name carries the interface's package and version, and the loader
derives each declaration's binding from the path (a binding file is
recognized by shape). Every WIT function mints a result newtype named
after it and declares an anonymous constructor whose string body is
the WIT function name verbatim, taking first the interface's capability
(the type the file names after the interface):

```canon
Environment = Unit

GetArguments = List<String>

Environment => GetArguments {
    "get-arguments"
}
```

Your code calls the constructor like any other, piping in the
capability its entry received: `Environment -> GetArguments`. `canon bindgen <wit-or-wasm> -o <dir>` does the same one-shot,
outside any project.

## Type mapping

| WIT | Canon |
|---|---|
| `bool` | `Bool` |
| integers (`u8`...`s64`) | `Int` (the compiler honours the exact WIT width at the ABI) |
| `f32`/`f64` | `Float` |
| `string` | `String` |
| `list<T>` | `List<T>` |
| `option<T>` | `Option<T>` |
| `result<O, E>` | `Result<O, E>` |
| `record` | a product of per-field newtypes |
| `enum` / `variant` | a union |
| `resource` | a `Handle` newtype (opaque); its constructor, statics and methods bind under their bare names, a method taking the handle as an input |

A record, enum, variant or flags type is a module of its own: the
folder named for it beside its interface's declares it with its parts,
named as the WIT names them. `wasi:clocks/system-clock`'s `instant` is
`Instant = Nanoseconds * Seconds` in `system-clock/instant/main.can`,
imported as `Instant <- wasi.clocks.system-clock.instant`; its fields
are read through it (`Now.Instant.Seconds`) and need no import.

A result comes back whatever it nests: the compiler reads it from the
WIT into Canon's own layout. Async functions and shapes Canon can't
spell (streams and futures outside the fused bindings) are **skipped
with a reason** at install time, and so are a function taking a
parameter the compiler can't pass (a record, option or variant, a list
of narrow elements) and a function whose binding would construct a name
another one already does (`[method]a.close` and `[method]b.close`). The
skip list is printed by `canon install`; see
[Known codegen gaps](codegen-gaps.md).

## What the compiled component imports

`canon build` writes a `.wit` file next to the `.wasm` describing the
world your component implements. Imports of the standard WASI 0.3
interfaces are fulfilled by any WASI 0.3 host; `canon run` fulfils
them with the embedded wasmtime. Anything else the component imports
(an installed package like `wasi:config`) is the composing host's job.

Every import is the interface exactly as the WIT under `wit/` declares
it, so the component links against any component exporting that
interface. A binding naming a function no WIT declares is a checker
error.
