# Deploying Canon Components

`canon build` produces a standard **WASI Preview 3 component**.
Deployment is whatever your component host does with a `.wasm` file;
Canon has no runtime of its own to ship.

## Build output

```sh
$ canon build my-app
Compiled to: my-app/build/my-app.wasm
WIT world : my-app/build/my-app.wit
```

The `.wit` sidecar documents the component's world. Feed it to
`wasm-tools`, `wit-bindgen`, or a host's tooling to see exactly what
the component imports and exports.

## The two worlds

| Your entry | World | Exports |
|---|---|---|
| `Unit => Program` | `wasi:cli/command` | `wasi:cli/run@0.3.3` |
| `Request => Response` | `wasi:http/service` | `wasi:http/handler@0.3.3#handle` |

## Running on the embedded host

`canon run` embeds wasmtime with the standard WASI 0.3 linkers:

```sh
canon run my-app                      # CLI world: runs to completion
canon run my-app                      # HTTP world: serves on 127.0.0.1:8080
canon run my-app --addr 0.0.0.0:9000  # HTTP world: explicit address
canon run my-app/build/my-app.wasm    # a built component: runs without compiling
```

Exit codes are real: a guest `3 -> Exited` terminates the process
with status 3, and `canon test` exits nonzero on failure. Both are
safe to wire into CI and shell scripts.

## Running on other hosts

The component targets WASI `0.3.3` and uses only the component
model's default async ABI, so a stock host runs it as is — wasmtime
51 or later, default flags:

```sh
wasmtime run --dir . my-app/build/my-app.wasm   # CLI world
wasmtime serve my-app/build/my-app.wasm         # HTTP world
```

Every import is a standard `wasi:*` interface — cli, clocks, random,
files, the HTTP client and the HTTP handler surface — so a component
runs on any host that provides them. File access goes through
`wasi:filesystem` preopens: an absolute path opens under the preopen
named `/`, a relative one under `.` (`canon run` offers both); another
host decides what a component may see.

## Publishing a library

A package with no entry is a library, and `canon build` makes it a
component that exports its constructors as one WIT interface,
`canon:<package>/<package>`, for any language with a component host to
call. Every constructor declared at the top of the package's `src/`
(not in a subfolder, not a test) exports when its inputs and result
have a WIT shape: `Int` is `s64`, `Float` `f64`, `Bool` `bool`, `String`
(and `Json`, `Html`) `string`; `List`, `Option` and `Result` are
`list`, `option` and `result`; a product is a `record` whose fields are
named after their types, a union an `enum` (a `variant` where a variant
carries a payload), a repetition a `tuple`; a newtype is its underlying
type. A constructor is named after the type it constructs and its
inputs after their types. Where that name is taken, by a type of the
interface or by another member of a constructor family, the constructor
is named after its inputs too. One that may block (it reaches a
binding, `Print`, `Parallel` or `Race`) is an `async func`:

```text
Styled = String

String * Style => Styled {
    `\u001B[{Style -> Sgr -> String}m{String}\u001B[0m`
}
```

```wit
package canon:ansi;

interface ansi {
  enum style { black, blue, bold, … }
  styled: func(%string: string, style: style) -> string;
}
```

A constructor whose input or result has no WIT shape (a resource
handle such as a `Socket`, a `Map`, a function, a recursive type) is
left out, and `canon build` names it in a note. `canon run` has nothing
to run in a library.

A Canon library other languages consume is just its component, and
the component ecosystem already has a publisher: `wkg`, from
[wasm-pkg-tools](https://github.com/bytecodealliance/wasm-pkg-tools).
`canon publish` builds the target and hands the artifact to `wkg oci
push` — the compiler carries no registry client of its own:

```sh
canon publish ghcr.io/you/my-lib:1.0.0 my-lib
```

Any OCI registry works (ghcr.io, Docker Hub, …); credentials are
`wkg`'s business (`wkg config`, or your existing `docker login`). If
`wkg` is not on `PATH`, `canon publish` says so and points at the
install (`cargo install wkg`, or a release binary).

Canon-to-Canon source libraries need none of this: a library is a
directory of `.can` files. Copy it to `src/<name>@<version>/`, or pin
its repository there with `canon add <git-url>@<tag>`, and references
resolve automatically — the entry is the whole declaration.

## Version pinning

The WASI version is embedded in every interface name, so a
component either matches its host exactly or fails loudly at
instantiation. No silent skew. When the vendored WIT is bumped
(`packages/canon/wit/wasi/`), rebuild and redeploy.
