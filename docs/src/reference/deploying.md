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
| `Run -> Nothing` | `wasi:cli/command` | `wasi:cli/run@0.3.3` |
| `Request -> Response` | `wasi:http/service` | `wasi:http/handler@0.3.3#handle` |

## Running on the embedded host

`canon run` embeds wasmtime with the standard WASI 0.3 linkers:

```sh
canon run my-app                      # CLI world: runs to completion
canon run my-app                      # HTTP world: serves on 127.0.0.1:8080
canon run my-app --addr 0.0.0.0:9000  # HTTP world: explicit address
canon run my-app/build/my-app.wasm    # a built component: runs without compiling
```

Exit codes are real: a guest `Exited(3)` terminates the process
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
component that exports its passages as one WIT interface,
`canon:<package>/<package>`, for any language with a component host to
call. Every passage declared at the top of the package's `src/`
(not in a subfolder, not a test) exports when its inputs and answers
have a WIT shape: `Int` is `s64`, `Float` `f64`, `Bool` `bool`, `Text`
(and `Json`, `Html`) `string`; `List` is `list`, an answer that may be
`Nothing` an `option`, one with a refusal a `result`; a type with parts is a
`record` whose fields are named after their types, one with cases an `enum`
(a `variant` where a case carries a value), several values of one type a
`tuple`; a name for another type is that type. A passage is named after the
type it gives and its inputs after their types. Where that name is taken,
the inputs are part of it too. One that may wait is an `async func`:

```text
Style & Text -> Styled
  Styled = "\u001B[{Sgr(Style)}m{Text}\u001B[0m"

Styled = Text
```

```wit
package canon:ansi;

interface ansi {
  enum style { black, blue, bold, … }
  styled: func(%string: string, style: style) -> string;
}
```

A passage with no WIT shape (over a resource such as a `Socket`, a `Map`,
another passage, a type that contains itself) is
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
