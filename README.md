# Canon

Canon is a new programming language. The reference compiler emits **WebAssembly components** directly — every Canon program is a standard [WASI Preview 3](https://github.com/WebAssembly/WASI) component, runnable on any compliant host and automatically bound to the component-model ecosystem. The language itself presents a deliberately small surface area.

The guiding rule: wherever ordering is discretionary, the compiler enforces alphabetical order. The parts and cases of a type, the declarations of a file, the laws under a header, imports — all alphabetical. Ordering is never a meaningful change.

**Try it without installing anything:** the [guided tour](https://almaju.github.io/canon/doc/#hello) compiles and runs every example in your browser, and the [playground](https://almaju.github.io/canon/doc/#play) takes your own programs. The [docs site](https://almaju.github.io/canon/doc/) and the [language specification](https://almaju.github.io/canon/doc/#overview) (source under [`docs/src/spec/`](docs/src/spec/)) cover the rest.

---

## What It Looks Like

You write what is **true**, one line at a time: what things are, what goes
from one to another, and what is true of the result.

```canon
Fee = Int
Order = Total & Weight

Order -> Fee | TooHeavy
  Fee = 0 when Total(Order) >= 100 & Weight(Order) <= 30
  Fee = 10 when Total(Order) < 100 & Weight(Order) <= 30
  TooHeavy = "{Weight(Order)} kg is too heavy" when Weight(Order) > 30

Run -> 0 | 1 ! Output
  ! new Output = old Output then Fee(Order(Total = 80 & Weight = 3))

TooHeavy = Text
Total = Int
Weight = Int
```

`&` puts together and `|` chooses. `Order -> Fee | TooHeavy` has no name,
because its types say what it does: it gives the fee of an order, or refuses it.
Each line under it is a law, true alone, and every order must have exactly
one answer. Change `<= 30` to `<= 20` in the second law and the file is
refused, with the orders nobody answers.

There is no `if`/`else`, no loop, no local variable, no function to name
and no comment. There is no `main` keyword either: a program is what answers
`Run`, and lists after `!` what it touches (`Output`, `Clock`, … — one per
WASI interface it reaches). An HTTP service is a `Request -> Response`, and
the compiler emits a standard `wasi:http/service` component from it:

```canon
Request -> Response
  Response = Response(Body = "hello" & Headers() & Status = 200)
```

Imports are file-based and written by the compiler: a sibling's or the standard library's `Foo` needs nothing, and a name from another folder or a dependency (a `name@version` entry of `src/`) gets one line, `Foo from folder`, which `canon check --fix` writes.

### Say what, not how

A law need not give the answer. It may say something true of it, and the
compiler finds a program that obeys, or refuses the file:

```canon
Major = Int
Minor = Int
Patch = Int

Text -> Version | Nothing
  Version(Text(Version)) = Version

Version = Major & Minor & Patch

Version -> Text
  Text = "{Major(Version)}.{Minor(Version)}.{Patch(Version)}"
```

One law says how a `Version` is written, the other that reading it back
gives the same version. Nobody wrote the parser, and `Version("01.2.3")` is
`Nothing`. The whole standard library is written this way: about half of it is
found from laws like these, such as sorting, balanced maps and the JSON
reader, and the rest are definitions. The
[Laws page](docs/src/reference/laws.md) lists what the compiler can find,
what it proves and what it trusts.

An equation about one value is a test, and `canon test` runs it.

---

## On Authorship and AI

Canon's design is human work. The language — its philosophy, its type
algebra, the "wherever ordering is discretionary, enforce it" rule, the
types-first naming, capabilities, the whole small opinionated
surface — comes from one person's head. Those ideas are not
AI-generated.

AI was used, under supervision, as an implementation aid for the
*compiler*: a tool for turning already-decided designs into Rust, the
way one might use any other power tool. Every design decision was made,
reviewed, and owned by a human. The core is handmade; the AI helped pour
the concrete, not draw the blueprint.

I mention this deliberately. A language dismissed as "AI slop" would be
judged on its provenance rather than its ideas — and the ideas here are
genuinely mine. Judge them on their merits.

---

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/almaju/canon/main/install.sh | sh
```

The script downloads a prebuilt `canon` binary for your platform (macOS arm64/x86_64, Linux arm64/x86_64) and installs it to `~/.canon/bin/canon`. Add that directory to your PATH as instructed by the installer.

Pin to a specific version:

```sh
curl -fsSL https://raw.githubusercontent.com/almaju/canon/main/install.sh | sh -s vX.Y.Z
```

### Toolchains: stable and nightly

One install holds both channels, and switching is a single word — no config
file in your project, no separate "default" and "override" concepts:

```sh
canon use nightly            # this directory (and below) now uses nightly —
                             # installs it first if needed
cd ~ && canon use nightly    # run it in your home directory and it's global
canon use                    # show the active toolchain and why

canon nightly run app.can    # one command with nightly
canon stable test suite.can  # one command with stable
```

A bare `canon` resolves: explicit channel word → nearest `canon use` ancestor
→ `stable`. (Nightly is rebuilt on every push to `main`.)

Update the active toolchain in place, or pin a version:

```sh
canon upgrade            # update the active toolchain to its channel's latest
canon upgrade --check    # only check whether a newer stable release exists
curl -fsSL https://raw.githubusercontent.com/almaju/canon/main/install.sh | sh -s vX.Y.Z
```

> **Note:** no external toolchain is required — the compiler produces the final `.wasm` in-process and `canon run` executes it on the embedded wasmtime runtime.

---

## Usage

```sh
canon run hello.can              # compile and run
canon run --addr 127.0.0.1:8080 # serve an HTTP-entry program (default: 127.0.0.1:8080)
canon build hello.can            # compile to a WASM component (.wasm)
canon check hello.can            # check canonical form, sort order, and types
canon check --fix hello.can      # same, fixing what's mechanical in place first
canon test hello_test.can        # run its tests (`Shout("hi") = "hi!"`)
canon inspect ast hello.can      # print the parsed AST
canon inspect tokens hello.can   # print lexer tokens
canon bindgen file.wit          # generate Canon bindings from WIT
canon upgrade                   # update to the latest release
canon --version
canon help
```

A first program:

```sh
cat > hello.can <<'EOF'
Run -> 0 ! Output
  ! new Output = old Output then "hello"
EOF
canon run hello.can
```

---

## Repository Layout

| Path | Description |
|------|-------------|
| [`src/`](src/) | The `canon` compiler (lexer, parser, checker, law solver, codegen) |
| [`packages/canon/`](packages/canon/) | Standard library — the prelude, stated by laws over generated WASI bindings |
| [`docs/`](docs/) | Documentation site (a Canon web app; see `docs/src/`) |
| [`examples/`](examples/) | Example `.can` programs |
| [`tests/`](tests/) | Integration tests |
| [`editors/`](editors/) | Tree-sitter grammar, Zed extension, VS Code extension |

---

## Building from Source

For contributors. End users should install the prebuilt binary via the script above.

```sh
just build        # build a debug binary
just install      # build and install the release binary to ~/.cargo/bin/canon
just test         # run the test suite
just examples     # compile and run every example
just example hello  # run a single example by name
just ci           # run all CI checks locally
```

---

## Releases

Two channels, both driven by GitHub Actions — no manual version bumps, and
nothing is ever pushed to `main`:

- **nightly** — every push to `main` publishes a rolling `nightly` prerelease
  (the `nightly` workflow). Install it with
  `curl -fsSL https://raw.githubusercontent.com/almaju/canon/main/install.sh | CANON_CHANNEL=nightly sh`.
- **stable** — cut on demand: `Actions → promote → Run workflow` turns the
  current nightly into the next `vX.Y.Z` release (pick a patch/minor/major
  bump). This becomes the default install channel.

Both call the reusable `release.yml`, which cross-builds for macOS and Linux
and publishes the tarballs.

---

## Status

Experimental: programs the checker accepts run correctly; HTTP handlers compile to standard `wasi:http/service` components (see [`examples/notes-api`](examples/notes-api)); browser frontends compile from a model, its view and its messages (see [the web target](docs/src/reference/web-target.md), [`examples/tic-tac-toe`](examples/tic-tac-toe), and [`examples/todo-fullstack`](examples/todo-fullstack) — one language, both sides of the stack, shared types, one `canon run` serving frontend and backend together); the packages beside the prelude (`canon add`: [canon-packages](https://github.com/Almaju/canon-packages), prose on the [Packages page](docs/src/reference/packages.md)) cover styling a terminal, encodings, Markdown, HTML elements, request routing, and seeded randomness; the stdlib rides real `wasi:cli` / `wasi:clocks` / `wasi:random` interfaces; `canon test` reports honestly.
