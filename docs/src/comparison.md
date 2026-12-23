# Canon Next to Other Languages

How does Canon compare with the languages you already know? This page
puts numbers on it: how fast programs run, how long they take to
compile, how big they come out, and where they can run. Every figure
was measured the same day, on the same machine, with the programs
shown below. Benchmarks this small say little about real programs:
read them as orders of magnitude, not rankings.

**The machine:** a 4-core Intel Xeon at 2.30 GHz (a cloud VM), Linux.
**The versions:** Canon nightly (December 2026, release build), Rust
1.97, Go 1.24, GCC 13.3, Node.js 22, Bun, TypeScript 6.0, Python
3.13. Each time is the median of several runs of the whole process,
startup included.

## At a Glance

| | Canon | Rust | Go | C | TypeScript | Python |
|---|---|---|---|---|---|---|
| Compiles to | WebAssembly components | native, wasm | native, wasm | native, wasm | JavaScript | bytecode, interpreted |
| Runs on | any WASI 0.3 host, browsers | almost anywhere | major OSes, wasm | everywhere | JS engines | its interpreter |
| Memory | arena, freed when a run or request ends | ownership, no GC | garbage collected | manual | garbage collected | refcount + GC |
| Missing values | `Option` | `Option` | `nil` | `NULL` | `undefined`, `null` | `None` |
| Errors | `Result` and `?` | `Result` and `?` | returned `error` | return codes | exceptions | exceptions |
| Algorithms | written, or found from [laws](./reference/laws.md) | written | written | written | written | written |
| Formatting | part of the language | `rustfmt`, optional | `gofmt`, optional | none | Prettier, optional | Black, optional |
| Toolchain | one 41 MB binary, runtime included | rustup, ~700 MB | ~290 MB | system compiler | Node + `tsc` | interpreter |

The first column is the point of the language: Canon gives up the
breadth of targets for one — the WebAssembly component model — and
gives up every stylistic choice so that two programs doing the same
thing are the same text. See [The Philosophy](./philosophy.md).

## Run Time

### Recursion: `fib(40)`

The textbook doubly recursive Fibonacci: 330 million calls, no
allocation. It measures function calls and integer arithmetic.

```canon
Fib = Int

N = Int

N => Fib {
    N -> Lt(2) -> (
        * False { N -> Difference(1) -> Fib -> Sum(N -> Difference(2) -> Fib) }
        * True { N }
    )
}

Stdout => Run {
    N(40)
        -> Fib
        -> Print(Stdout)
    Ok()
}
```

| Language | Time |
|---|---|
| C (`gcc -O2`) | 0.18 s |
| Rust (`rustc -O`) | 0.25 s |
| Go | 0.46 s |
| **Canon** (`canon run fib.wasm`) | **0.72 s** |
| TypeScript (Bun) | 0.85 s |
| JavaScript (Node.js) | 0.95 s |
| Python | 10.6 s |

Canon runs as WebAssembly on wasmtime, so its time includes compiling
the module to machine code at startup. It lands between the native
compilers and the JavaScript JITs, and about fifteen times faster than
CPython.

### Lists: ten million elements

Build a list of ten million integers one element at a time, triple
each, keep the even ones, and sum them. It measures allocation and the
list operations.

```canon
Count = Int

Filled = List<Int>

Step = Count * Filled

Total = Int

Step => Filled {
    Step.Count -> Gt(10000000) -> (
        * False { Step.Count -> Sum(1) -> Step(Step.Filled -> Append(Step.Count)) -> Filled }
        * True { Step.Filled }
    )
}

Stdout => Run {
    Count(1)
        -> Step(List() -> Filled)
        -> Filled
        -> List((Int) => Int { Int -> Product(3) })
        -> Filter((Int) => Bool { Int -> Remainder(2) -> Eq(0) })
        -> Folded(Total(0) * (Int * Total) => Total { Total -> Sum(Int) })
        -> Print(Stdout)
    Ok()
}
```

| Language | Time | Peak memory |
|---|---|---|
| Rust (`Vec`, iterators) | 0.10 s | 155 MB |
| **Canon** | **0.53 s** | **721 MB** |
| Go (slices, `append`) | 0.92 s | 384 MB |
| JavaScript (Node.js arrays) | 0.92 s | 410 MB |
| Python (lists, generators) | 1.54 s | 393 MB |

The memory column is the honest cost of Canon's memory model today: a
run allocates from an arena that is only reclaimed when the run (or the
HTTP request) ends, so every intermediate list stays alive until then.
A short-lived command or request handler never notices; a long-running
loop over large data does.

### Strings: a million pieces

Build one string out of a million numbers, each followed by a comma
(6.9 MB of text), by appending to it piece by piece. It measures string
concatenation.

```canon
Count = Int

Step = Count * Text

Text = String

Step => Text {
    Step.Count -> Gt(1000000) -> (
        * False { Step.Count -> Sum(1) -> Step(Text(`{Step.Text}{Step.Count},`)) -> Text }
        * True { Step.Text }
    )
}

Stdout => Run {
    Count(1)
        -> Step(Text(""))
        -> Text
        -> Length
        -> Print(Stdout)
    Ok()
}
```

| Language | Time |
|---|---|
| Rust (`String`, `write!`) | 0.02 s |
| **Canon** | **0.07 s** |
| Go (`[]byte`, `strconv.AppendInt`) | 0.11 s |
| Python (`+=` on a local) | 0.11 s |
| JavaScript (Node.js `+=`) | 0.16 s |

A string that has to be copied to grow takes as much room again
behind it, as a list does, so the next pieces land in place and the
whole build stays linear.

## Compile Time

| Program | Canon | Rust (`-O`) | Go | C (`-O2`) | TypeScript (`tsc`) |
|---|---|---|---|---|---|
| hello world | 0.17 s | 0.11 s | 0.05 s | 0.08 s | 1.1 s |
| `fib` above | 0.17 s | 0.13 s | 0.05 s | 0.08 s | 1.0 s |
| this documentation site (~950 lines of its own, four packages) | 2.6 s | | | | |
| Canon's own compiler (16 000 lines) | 10.5 s | | | | |

Go's figures are with a warm build cache (a cold one takes 4 s for
hello world). A Canon build checks and formats the whole program —
formatting is a compiler phase — then generates code with the Canon
compiler written in Canon, which is still young: the last row is the
compiler compiling itself, and the slowest part of the toolchain today.

## Output Size

| Program | Canon (`.wasm`) | C | Go | Rust | Rust, stripped |
|---|---|---|---|---|---|
| hello world | 11 KB | 16 KB | 2.2 MB | 4.4 MB | 340 KB |
| `fib` above | 11 KB | 16 KB | 2.2 MB | 4.4 MB | 340 KB |
| this documentation site | 320 KB | | | | |

A Canon component carries no runtime of its own — no garbage collector,
no standard library it does not call — so small programs stay a few
kilobytes. The host (`canon run`, `wasmtime`, a browser) brings the
rest.

## Targets

Canon has one target: a WebAssembly **component**. Where a component
can run, a Canon program can run.

- **The command line** — `canon run`, or any WASI 0.3 host such as
  `wasmtime`, on Linux, macOS and Windows.
- **HTTP services** — a `Request => Response` program is a standard
  `wasi:http` component, deployable on any host that serves one. See
  [Deploying](./reference/deploying.md).
- **The browser** — the [web target](./reference/web-target.md)
  compiles an Elm-style app to a component with a small JavaScript
  host; this site is one.

What it does not do: native executables, embedded devices without a
WebAssembly runtime, or calling into C libraries directly. A library
written in another language joins a Canon program as another component,
through its WIT interface — see [WASI Interfaces](./reference/wasi.md).
