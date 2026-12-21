# Packages

The prelude — the bundled `canon` package the [Standard
Library](./stdlib.md) page describes — is what every program sees by
name. Everything else is a package: a `<name>@<version>` entry of `src/` written by
[`canon add`](../getting-started/building-and-running.md#add-a-dependency),
reached by name like anything else once it is there, and invisible
until then.

The packages a program can live without — API clients (`anthropic`,
`openai`, `github`, `slack`, `stripe`), databases (`postgres`, `redis`,
`sqlite`), formats (`markdown`, `encoding`, `rust`) and utilities
(`ansi`, `prng`, `router`, `ui`) — live in
[canon-packages](https://github.com/Almaju/canon-packages), one folder
each, released by its own tag. [The package
index](https://almaju.github.io/canon-packages/) lists every one with
its version, install command and an example, built from those folders:

```sh
canon add https://github.com/Almaju/canon-packages//postgres@v0.1.0
```

The line between the two is one rule: the prelude holds the
language's own types and one wrapper per WASI interface (arguments and
environment, files, HTTP, clocks, randomness); everything else is a
package, one per need. A name the program uses but nothing declares is
looked up among those packages, and the checker answers with the
command that adds the one declaring it:

```text
error: unknown type `Styled` in constructor — the package `ansi` declares it: `canon add https://github.com/Almaju/canon-packages//ansi@v0.1.0`
```

Each one is a component too, for a program not written in Canon: its
constructors exported as the WIT interface `canon:<name>/<name>`
([Publishing a library](./deploying.md#publishing-a-library)), pushed
to `ghcr.io` with every release:

```sh
wkg oci pull ghcr.io/almaju/canon-packages/ansi:0.1.0 -o ansi.wasm
```

Imports name the package, not where it came from (`Rows <- postgres`),
so a program that vendored one of these when it shipped with the
toolchain (`canon add canon/postgres`) keeps working as it is. Adding it
again takes the command above; `canon add canon/postgres` now answers
with it.

One package still ships with the toolchain: `canon/sandbox`, the WIT of
`canon:sandbox/command`, which `canon run` serves itself — a WebAssembly
engine cannot run inside WebAssembly.

```sh
canon add canon/sandbox
```

`Base64(text) -> Compiled?` compiles a component — WASI 0.3 or 0.2 —
once. A `wasi:cli` command runs with `compiled -> Ran(args)?` as often as
the program likes, each run a fresh instance whose `Output` is its
`ExitCode` and its `Stdout`. A library's function is called with
`compiled -> Called(Arguments(json) * Function(name))?`: the name as its
WIT names it (`greeting-from-name`), the arguments a JSON array read
against its parameter types, the result back as JSON. A record is an
object of its fields, a list or tuple an array, an enum case a string, a
variant case `{"case": payload}`, an option `null` or its value, a
result `{"ok": …}` or `{"error": …}`.

A run or call has nothing of the host but outgoing HTTP: no files,
sockets or environment, only the arguments given (as `get-arguments`
returns them). Its limits are fixed: 256 MiB of memory, 4 MiB of
output, thirty seconds, a 64 MiB stack. A trap, the time running out or
too much output is the run's `Err`, never the caller's; text that is not
a component is `Compiled`'s. WASI 0.2 carries no exit code but success
or failure, so a 0.2 command exits 0 or 1. A stock `wasmtime run` does
not know the interface, so a program built on it runs under `canon run`.

```text
Base64 <- sandbox.canon.sandbox.command
Compiled <- sandbox.canon.sandbox.command
Ran <- sandbox.canon.sandbox.command

Stdout => Run {
    File("rule.b64")
        -> Read?
        -> String
        -> Base64
        -> Compiled?
        -> Ran(List("rule" * "src/main.py")) -> (
        * Err<String> => Unit { String -> Print(Stdout) }
        * Ok<Ran> => Unit { Ran.Output.Stdout -> Print(Stdout) }
    )
    Ok()
}
```
