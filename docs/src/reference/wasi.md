# Using WASI Interfaces

Every Canon program is a WebAssembly component, so talking to the
outside world means importing **WIT interfaces**. Three layers are
involved; you normally only touch the top one.

## The layers

1. **The `canon` wrappers**: curated wrappers with Canon idioms
   (`Args(Environment)`, `Unix(Clock)`, `Exited(3)`). This is the layer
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
recognized by shape). The answer of each is a type named after the WIT
function, whose name stands verbatim under the header; its first input is
the interface itself:

```text
Environment = Nothing

Environment -> GetArguments
  "get-arguments"

GetArguments = List(Text)
```

Your code asks it like anything else, with what its entry received:
`GetArguments(Environment)`. `canon bindgen <wit-or-wasm> -o <dir>` does the
same one-shot, outside any project.

## Types

[The WIT Mapping](../spec/compilation.md#the-wit-mapping) lists what
each WIT type becomes. A record, enum, variant or flags type is a module of
its own: the folder named for it beside its interface's declares it with its
parts, named as the WIT names them. `wasi:clocks/system-clock`'s `instant` is
`Instant = Nanoseconds & Seconds` in `system-clock/instant/main.can`,
imported as `Instant from wasi.clocks.system-clock.instant`; its parts
are read through it (`Seconds(Now(Clock))`) and need no import.

An answer comes back whatever it nests. Async functions and shapes Canon
can't spell are **skipped with a reason** at install time, which `canon
install` prints; see [Known codegen gaps](codegen-gaps.md).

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
