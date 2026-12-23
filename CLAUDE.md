# CLAUDE.md — Agent Context for Canon

## Working with Claude on Canon

Canon is small on purpose. Treat entropy as the enemy and subtraction as the
default. These are rules, not moods — hold to them without being re-asked:

- **Prefer net-negative diffs.** When a change adds more than it removes, say
  so and justify why the addition earns its place. Fewer concepts beats more.
- **Replacing means deleting.** No legacy shims, no deprecated-but-kept code or
  docs, no "for now" branches, no dead parameters. Remove the old thing in the
  same change that introduces the new one.
- **Don't add what wasn't asked for** — no speculative features, options,
  abstractions, or docs. If you think one is warranted, propose it in one
  sentence and wait; don't build it.
- **End substantial work with a subtraction pass** (`/simplify`): what did I
  add that could be removed while keeping behaviour? Report the result, even if
  it's "nothing."
- **Delete aggressively, but confirm before removing what you can't prove is
  dead.** The compiler's dead-code check makes deletion safe inside `.can`; for
  everything else, if you can't tell it's unused, ask.
- **Match the surrounding style** — comment density, naming, idiom. New code
  should be indistinguishable from old.

The language itself is the model: *wherever choice is discretionary, remove the
concept.* Apply that to the code, the docs, and this file.

## What is this project?

Canon is a programming language whose reference compiler (written in Rust)
emits **WebAssembly components** directly. Small surface area — no `let`, no
`if`/`else`, no comments, no local variables; imports are one derived line per
module (`Id * Name <- user`) that `canon check --fix` writes. Branching is dispatch on a union; effects are
passed as capabilities. Guiding rule: **wherever ordering is discretionary, the
compiler enforces alphabetical order.**

The full specification lives under `docs/src/spec/` — the canonical design doc.

**The docs site is itself a Canon program.** `docs/src/main.can` is an
Elm-architecture web app that renders the `docs/src/*.md` pages via the
`markdown` renderer (pinned from canon-packages as `docs/src/markdown@0.2.2`), compiled by `canon build docs` to wasm (dogfoods the web
target — see `docs/src/reference/web-target.md`). Page content stays plain
Markdown; `main.can` (routing/sidebar) and `styles.can` (stylesheet) are the app
shell.

**Root-doc policy:** the repo root holds no design/planning markdown. This file
is the only root doc, alongside `README.md` and the standard community-health
files. Add new documentation as a page under `docs/src/` (and a route in
`docs/src/main.can`) — never a new root `*.md`.

## Direction

What Canon is becoming — the test every change must pass. When work drifts
from this section, say so; when this section itself seems wrong, challenge it
in an issue rather than route around it.

- **One shape per program.** Wherever a choice is discretionary, remove the
  concept or let the compiler decide. Two programs that do the same thing look
  the same; diffs are purely semantic.
- **Built for the agent era.** Most Canon code will be written by machines and
  reviewed by humans. Canonical form is what makes that review about meaning
  instead of style — the language optimizes for the reader who didn't write it.
- **The component model is the platform.** Canon emits WebAssembly components
  directly; WIT is the FFI, packaging, and deployment story. No bespoke
  runtime, no second target. The one interface `canon run` serves beyond
  WASI is `canon:sandbox`, running another component: no component can
  carry a WebAssembly engine.
- **Accepted = implemented.** A program the checker accepts always compiles
  and runs. Gaps are checker errors, never surprises downstream.
- **Small enough to hold in your head.** The spec stays readable in one
  sitting. A feature that can be stdlib Canon never becomes a primitive.

Non-goals — reject work that pulls toward these, whoever proposes it:

- Ergonomics by accretion: sugar, options, a second spelling for anything.
- Configurability: no flags, no styles, no dialects, no project config files.
- Ecosystem sprawl: one stdlib, one compiler, one canonical form.

## Merge lanes

CI (`just ci`: fmt + clippy + the full test suite and goldens) is the
correctness gate; human review is only for what CI can't see — design.

- **Auto-merge** — the PR executes a plan the user approved in-session, adds
  no new language concept, dependency, or doc page, and touches neither
  `docs/src/spec/` nor this file. Open it with auto-merge enabled; green CI
  lands it.
- **Review** — anything crossing one of those lines. Request review and state
  in the PR body which line was crossed and why it earns its place.

Docs are part of a change's definition of done: update affected pages in the
same PR; never open standalone docs-sync PRs.

## Repository layout

| Path | Description |
|---|---|
| `.github/` | CI workflows (docs deploy, release pipeline) |
| `docs/` | Documentation site. `src/main.can` + `src/styles.can` are a Canon web app (Elm triple) rendering `src/*.md` via the `markdown` renderer (`src/markdown@0.3.0`) in the `kit` shell (`src/kit@…`, the one the packages site uses); `canon build docs` → `docs/build/` (wasm + `canon-web.js` host + `index.html`). The view also renders the tour's editor and the playground (a textarea over a `<pre>`, typed into through `data-msg-input`); code is colored by the `highlight` package (pinned `src/highlight@…`), through `markdown` for the pages. `assets/canon-play.js` (the compiler in the tab, and a host that runs what it emits) and `assets/docs-enhance.js` (run buttons) are injected by the deploy: running a program is the one thing left to page JavaScript. `landing/index.html` is the marketing page, its code windows written plain and colored at deploy by `colored/` (a Canon program over `highlight`, which also puts kit's `Theme` and highlight's `Palette` in front of its stylesheet). Deploy puts landing at root, app under `/doc/`. The prelude's `canon doc` reference is published by the packages site, as the package `canon` (`packages/canon/README.md` is its page). |
| `src/` | Compiler source (Rust) |
| `src/lexer/` | Tokenization (`scanner.rs`, `token.rs`) |
| `src/parser/` | AST construction (`parser.rs`) |
| `src/checker/` | Type checker + sort-order validation |
| `src/codegen/` | WebAssembly component gen (`wasm/compile.rs` lowers expressions and method calls — constructors in `construct.rs`, dispatch in `dispatch.rs`, the builtin vocabulary in `builtins.rs`, list lambdas in `lists.rs`, I/O and concurrency in `effects.rs`, the canonical-ABI read-back of an import's result in `decode.rs`, a library's exported constructors in `library.rs` — `wasm/mod.rs` assembles the self-contained core module, `wasm/stream.rs` is the `Stream<String>` runtime (stage structs pulled through a funcref table), `wasm/component.rs` embeds the program's world and lets `wit-component` emit the component) |
| `src/ast.rs` | AST node definitions |
| `src/error.rs` | Error types and spans |
| `src/loader.rs` | File/module loading + reference resolution |
| `src/bindgen/` | WIT → Canon source emitter (`naming.rs`, `emit.rs`, `mod.rs`) |
| `src/main.rs` | CLI entry (`run`, `build`, `check` (`--fix`), `doc`, `test`, `inspect`, `bindgen`, `install`, `add`, `publish`, `lsp`, `upgrade`, `use`) |
| `src/add.rs` | `canon add` — writes a dependency into `src/` as `<name>@<version>`, replacing another version: a bundled `<ns>/<name>` copied as a directory at the toolchain's version, or `<git-url>@<tag>` written as a pin (a one-line file holding the URL) once the tag is fetched. |
| `src/deps.rs` | Dependency resolution: each `<name>@<version>` entry of a package's `src/` is a directory in place or a pin fetched (git clone at `v<version>`) into the store `~/.canon/deps/`, following each fetched package's own entries; the loader reads them all from a view `~/.canon/views/<hash>/<ns>/<name>@<version>/`, rebuilt when what it reaches changes. |
| `src/compose.rs` | Links every component the project and its deps ship under `components/` into the built program (`wasm-compose`); `canon build`/`run`/`test` go through it, and the `.wit` beside the `.wasm` is read back from the linked bytes. |
| `src/derive.rs` | The JSON readers and writers derived from a type's shape (spec § Reading and Writing JSON): for each product, list, payload-less union or `Option` newtype a program reads (`json -> T`) or writes (`t -> Encoded`, a `{"t":T}` hole) without a `Json => T` / `T => Encoded` of its own, Canon source over the prelude's `Field`/`Elements`/`Decoded`/`Number`/`Bool`/`Encoded`, keyed by the type's snake-case name or its `T => JsonKey { "…" }`; the loader parses it and loads it beside the type ahead of the entry's items. |
| `src/laws.rs`, `src/synthesis/` | The law solver: reads the equations of a file whose constructors have no body as statements, finds a body (`laws.rs` picks the kind of law, `synthesis/` holds the engines) and writes it as ordinary Canon, or refuses the file. The loader runs it before the checker, `build.rs` on the prelude. `docs/src/reference/laws.md` lists the kinds of law; keep it in step. |
| `src/doc.rs` | `canon doc` — the generated API reference. Parses a package's `src/` raw (not through `resolve_new_syntax`, which rewrites declarations into their codegen shape) and renders a static site: a page per type with its definition, its constructors, and every constructor accepting it; a page per module with its declarations. A directory of packages renders as one site with an index (`canon doc packages`). |
| `src/playground.rs` | The compiler's own browser entry (`wasm32-unknown-unknown`, `[profile.playground]`) — `canon_format`/`canon_compile` over a byte buffer, driven by `docs/assets/canon-play.js`. No imports; the stdlib is already in the binary |
| `src/webhost.rs` | Web target's browser side — generated JS host, `index.html` shell, static server for `canon run --addr` |
| `src/window.rs` | Desktop side of the web target: `canon run` of a web or fullstack package spawns `canon-window` (the binary beside `canon`) and answers its requests in process (`runtime::App`), framed over its stdin/stdout. `canon build` writes the app beside the bundle: a copy of `canon` named after the package (`bundled_app` in `src/main.rs` makes it show that bundle) and `canon-window` |
| `window/` | `canon-window`, its own crate so `canon` never links the GUI libraries: a `tao` window holding the OS's web engine (`wry`), every `canon://` request sent to `canon` as a frame (`window/src/frame.rs`, shared with `src/window.rs`). On Linux it needs WebKitGTK (`libwebkit2gtk-4.1-dev` to build); the release ships it for macOS, Windows and x86_64 Linux |
| `src/lib.rs` | Public crate modules |
| `build.rs` | Walks `packages/` → bundled-package registry baked into the binary. A dir with `src/` is a package named by its path (`packages/canon/` → `canon`, `packages/canon/sandbox/` → `canon/sandbox`). |
| `packages/canon/` | The standard library — the **prelude**, the one package resolved by name without vendoring. `src/` states every constructor and function by laws, none has a body (`tests/prelude_equations.rs` pins it); WIT-derived bindings under `bindgen/` (committed), vendored upstream WIT under `wit/` (the import declaration — no manifest). |
| `packages/canon/sandbox/` | The one other bundled package: the `canon:sandbox` WIT that `canon run` serves (`src/runtime/sandbox.rs`), vendored by `canon add canon/sandbox`. Every optional package (API clients, databases, formats, `ui`, `router`, …) lives in [canon-packages](https://github.com/Almaju/canon-packages), one folder each tagged `<name>@vX.Y.Z`, added with `canon add https://github.com/Almaju/canon-packages//<name>@v…`; `src/canon_packages.txt` (`just package-index`) lists each one's version and root names, so `canon add canon/<name>` answers with that command and the checker names the package that declares an unknown name. The prelude holds the language's types and one wrapper per WASI interface, nothing else. In-repo consumers (the docs app, examples) pin them (`src/<name>@<version>`, fetched from GitHub); `tests/runtime/` holds a directory copy; compiler tests that need a package use `tests/fixtures/packages/` (`router` for `canon doc`, `sqlite` for component linking) or an example's dependencies (`common::vendor_from`). |
| `packages/canon/bindgen/` | Generated WASI bindings (`wasi/<pkg>@<ver>/<iface>/main.can`, one module per interface, and `<iface>/<type>/main.can` for each record, enum, variant or flags type with its parts), from `just regen-bindings`. Derived — never hand-edit. An interface's `main.can` under `src/` shadows its `bindgen/` twin and the type folders beside it. |
| `packages/canon/wit/wasi/` | Vendored upstream WIT — source for the bindings. Bumped when WASI advances. |
| `canonc/` | The self-hosted compiler, written in Canon over the prelude (`List`, `Option`, `?`, lambdas). `src/main.can` is the only host boundary: it reads the file named on the command line and prints `Source => Output` (`shown.can`) — the module as hex (Canon emits bytes through strings), or a diagnostic; `format` as a second argument prints the source back in canonical form instead (`piped.can` rewrites calls into their canonical pipe or prefix form and folds `joined` chains into format strings, `tidied.can` puts declarations, arms and imports in order and drops the arm types the context gives, `typeset.can` lays the tree out as `src/formatter.rs` does). `check` prints the diagnostics of the rules ported so far from `src/checker/` (`verdict.can`), one per line, worded as the reference words them. Phases: `lexed.can` (tokens on demand), `tree.can` and the `*-parsed.can` files (the tree in `item.can`/`expr.can`), `compiled.can` (bodies to wasm code; `looped.can` inlines list lambdas as loops; `declared.can`/`rooted.can` resolve types, `catalog.can` files every declaration under its name once so a call finds its constructor without walking the program, `pool.can` interns string literals), `emitted.can` (sections, plus hand-encoded runtime helpers as hex: alloc, string and list primitives, `print`). Every module imports the `wasi:cli/stdout` and async builtins it may need (calls into them trap outside a component); an entry returning `Run` adds the `wasi:cli/run` export and the world's `component-type` section, so `wit-component` makes it a component. Int is `i64`; a union is a 16-byte cell (tag, payload at 8); a list is a length and a pointer to its slots (a fresh list points at itself, slots at 8; `append` grows a shared backing with a capacity, so building a list costs amortized O(1) per element). **It self-hosts** (`tests/canonc_self_hosts.rs`): the module it emits for its own source, handed that source, emits the same bytes. That fixpoint, committed as `src/codegen/canonc.wasm` (refreshed by `just update-fixtures`), is what `canon build`/`run`/`test` generate code with (`src/codegen/canonc.rs`); the Rust generator stays the reference, compiling what `canonc` refuses, and everything when `CANON_REFERENCE` is set (the differential tests set it). `tests/canonc_differential.rs` checks it against the reference on `tests/canonc/`, and against the golden output of every `tests/runtime/` program it accepts, `tests/canonc_formats.rs` that it formats every program in the repo, and the non-canonical ones of `tests/canonc/format/`, as the reference does. `tests/canonc_checks.rs` that its `check` reports nothing the reference does not, and nothing on the programs the reference accepts. |
| `examples/` | Example `.can` programs |
| `githooks/` | Git hooks (`pre-commit`) |
| `tests/` | Rust integration tests (incl. `tests/fixtures/`, `tests/canon/`) |
| `editors/` | Tree-sitter grammar, Zed + VS Code extensions (runbook in `editors/PUBLISHING.md`) |
| `install.sh` | Installer for prebuilt binaries |

## Build & dev commands

`just` is the task runner over `cargo`:

```sh
just build              # cargo build (debug)
just install            # cargo install --path . --force
just test               # cargo test (the canonical test command; CI runs this)
just test-can           # run every tests/canon/*_test.can via `canon test`
just update-fixtures    # regenerate golden .stderr/.stdout files
just examples           # compile + run all examples
just example <name>     # run a single example
just bench              # benchmark codegen::generate()
just docs               # build + serve docs (incl. the stdlib API reference) on 127.0.0.1:8080
just regen-bindings     # regenerate packages/canon/bindgen/ from wit/
just fmt / fmt-can      # rustfmt / canonicalize every corpus .can file
just clippy             # cargo clippy -- -W warnings
just ci                 # fmt + clippy + test (mirrors CI)
just clean              # cargo clean + remove compiled examples
just install-hooks      # install git pre-commit hook
just build-extension / build-vscode-extension  # editor extensions
```

**Releases.** Two channels, driven by tags; `Cargo.toml`'s version is stamped in
CI, never committed. **No release workflow ever pushes to `main`** (the `main`
ruleset requires the `ci` check; a bot version-bump push is rejected `GH013`).

- **nightly** — every push to `main` (except docs/editors/markdown-only) builds
  cross-platform binaries and updates a rolling `nightly` prerelease tag.
- **stable** — the **promote** workflow (`Actions → promote`) tags a commit
  `vX.Y.Z` (bump = patch/minor/major from existing `v*` tags) as the Latest
  release. GitHub's `/releases/latest` ignores prereleases, so stable never
  picks up a nightly.

Both call the reusable `release.yml`. Pushes touching `editors/vscode-canon/`
run **publish-vscode-extension** instead (needs `VSCE_PAT`/`OVSX_PAT`).

**Toolchains (client side).** One install holds both channels under
`$CANON_INSTALL/toolchains/<channel>/canon` (`$CANON_INSTALL` = `~/.canon`);
`$CANON_INSTALL/bin/canon` on `PATH` is a thin **launcher** (a copy of a real
toolchain). Two concepts only: (1) **`canon use [stable|nightly]`**, scoped by
cwd, recorded in `$CANON_INSTALL/uses` (longest-prefix wins; a `use` at `$HOME`
is the global default; no project config file — the language has no `canon.toml`
either); (2) **`canon stable|nightly <cmd>`** one-shot. Resolution: explicit word
→ `CANON_TOOLCHAIN` env → nearest `use` → `stable`. `canon upgrade` updates the
active toolchain; `install.sh` reads `CANON_CHANNEL`. Machinery: `toolchain::`
in `src/main.rs`.

## Testing

One entry point: **`cargo test`** (or `just test`). Every layer is a `tests/*.rs`
integration binary, so one command runs all and fails on any regression. CI runs
nothing else.

```
tests/
  checker/ok/<name>.can        # must check with zero errors
  checker/fail/<name>.can      # must produce errors
  checker/fail/<name>.stderr   # golden: exact expected stderr
  runtime/<name>.can           # must run to completion (exit 0)
  runtime/<name>.stdout        # golden: exact captured stdout
  canon/<name>_test.can        # language tests: equations `expr = expected`
packages/canon/src/<name>_test.can  # the prelude's own tests — `canon doc` shows them as its examples
  canonc/<name>.can            # ends in `Unit => Answer` (or is a `Unit => Run`); canonc and the reference must agree
  common/mod.rs                # shared harness helpers
  *_fixtures.rs / canon_tests.rs / checker_api.rs  # per-layer harnesses
```

Pick the layer by **what the test observes**:

| To test… | Use… |
|---|---|
| checker accepts this source | `tests/checker/ok/<name>.can` |
| checker rejects with a specific error | `tests/checker/fail/<name>.can` + `.stderr` |
| program runs end-to-end, prints exactly this | `tests/runtime/<name>.can` + `.stdout` |
| a language feature produces the right value | an equation `expr = expected` in `tests/canon/<file>_test.can` |
| a prelude constructor produces the right value | `packages/canon/src/<file>_test.can` (its examples in `canon doc`); a canon-packages package tests itself there |
| the solver finds a body for a kind of law | a program in `tests/laws/` (`tests/laws.rs`) |
| the self-hosted compiler agrees with the reference | `tests/canonc/<name>.can` (`canonc_differential.rs`) |
| the parser handles an edge case | `tests/checker/ok/<name>.can` |
| a compiler API under unusual input | `tests/checker_api.rs` (keep rare) |

**Adding a test:** drop the `.can` file in the right dir — the harness discovers
it. For `fail/` and `runtime/`, run `just update-fixtures` to generate the
sibling golden, then review and commit both. For a canon test, add an
equation (`1 -> sum(2) = 3`) to a `*_test.can` file (`tests/canon/` for the
language, the package's `src/` for its own surface); a test that needs `?`,
its own failure message or a capability stays a `TestResult` pair.

**Updating goldens:** when output changes intentionally, `just update-fixtures`
rewrites every `.stderr`/`.stdout`; the `git diff` is your review surface.

**Equations** are the test form going forward: a top-level line starting
with a value (`Shout("hi") = "hi!"`, `1 -> sum(2) = 3`) is parsed as the
function `=` whose body is `expr -> eq(expected)` (`ast::equation`), so every
pass sees an ordinary body; the checker exempts it from naming, ordering and
dead-code rules and requires both sides to be the same type. The formatter
puts a file's equations last, one per line, sorted. `canon test` numbers them
(`=1`, `=2`) and calls each from its harness (`[ ok ] 1 -> sum(2) = 3`);
`canonc`'s harness (`harness.can`) inlines them. `canon doc` shows them on the
pages of the types they name.

**Laws** are the equations with a type name in them (`List -> reverse ->
reverse = List`): they define the constructors and functions the file declares
without a body. State a pure one by laws first, and write a body when no law
says it better. A value equation beside an entry is refused, because
nothing would run it: an example goes in a `*_test.can`.

**`TestResult` tests** (where an equation can't say it: `?`, a failure message, a capability):

```
SumAddsOperands = TestResult

Unit => SumAddsOperands {
    1 -> sum(2) -> eq(3) -> TestResult
}
```

- A test's constructor takes the capabilities it uses (`MonotonicClock =>
  RetriedWaits`), handed to it by the harness like the entry's; `Unit => X`
  takes none and is pure.
- `TestResult = Result<Unit, String>`; the `Err` carries an optional message.
  The `Bool => TestResult` constructor maps `True`→`Ok()`, `False`→`Err("")`.
  A bare `-> TestResult` ends a boolean chain (the test's name is the label).
  For a real diagnostic, construct `Err("why")` in a dispatch arm, or let a
  `?` out.
- The synthesised `main` dispatches each test, prints `[ ok ] Name` / `[FAIL]
  Name: msg`, and any failure drives `exit-with-code` → exit 1 (pinned by
  `tests/exit_code_test.rs`). It's exempt from alphabetical ordering.
- `canon test <dir>` runs every `*_test.can` in **one process** (shared stdlib
  parse + one wasmtime engine); `<file>` keeps the single-file path. A per-file
  compile failure is isolated. `just test-can` is the local-iteration view.
- **A package's tests are its documentation.** `canon doc` reads every
  `*_test.can` under `src/` as examples: a test's name is its caption
  (`StyledWrapsTextInEscapes` → "Styled wraps text in escapes") and its body
  appears on the page of every type it names. Name tests as the sentence a
  reader should see. `build.rs` leaves test files out of the bundle, so
  `canon add` never vendors them. The prelude's tree is testable in place: a
  local file that is a bundled file's source loads as the bundled file
  (`bundled_twin` in `src/loader.rs`).

**Examples are not tests.** `examples/` holds readable programs that demonstrate
real-world usage (HTTP servers, file I/O, JSON, randomness — non-deterministic by
nature). They're a `just examples` smoke check, not a coverage layer. Small
deterministic feature tests go in `tests/runtime/`.

**Known codegen gaps.** Features codegen doesn't implement are hard checker
errors — the accepted language and the implemented language are the same set.
The canonical list is `docs/src/reference/codegen-gaps.md`, mirrored by
`CODEGEN_GAPS` in `src/checker/mod.rs` and by `canon install`'s skip reasons
(pinned together by `tests/codegen_gaps.rs`). Add new gaps in both places, not
here.

## Language invariants

These are the non-obvious rules the code won't spell out. Together with
**Types and functions** below, they're the backstop behind `canon check --fix`.

- **Scalar newtypes erase to their underlying primitive.** A wrapper/binding
  declares the primitive receiver, not the newtype (the `exitWithCode` receiver
  is bare `Int`).
- **`parallel` / `race` are methods** (`a -> parallel(b)`), never bare calls —
  Canon has no bare free-function call form.
- **`Json` / `Html` are prelude types** (`= String`). A literal with an
  interpolation hole auto-loads the stdlib module; a hole lowers to a piped
  construction through a stdlib family — JSON `-> Encoded` (`Encoded = Json`),
  HTML `-> Escaped` (`Escaped = Html`), format-string `-> String`. `Float ->
  String` is the shortest round-trip decimal, computed in Canon
  (`packages/canon/src/float/`: stated by laws over base-2^30 integers);
  JSON renders `NaN`/`Inf` as `null`. `Json("…")`/`Html("…")`
  fed a static literal the literal form can express is a checker error
  (`check_literal_form_ceremony`): the validating constructor is for runtime-built
  strings.
- **`le` / `ge` is the one comparison spelling** — no `lte`/`gte`.
- **Product construction is positionless (by type, not slot).**
  `build_product_value` binds each value to the field whose type it matches
  (exact newtype first, then shared base, then declaration order as a floor). So
  `canon check --fix` may sort a constructor's inputs and codegen still routes
  them — **but only when every input carries its type syntactically**.
  Consequences: same-underlying-type parts (a `Map<String, String>`'s `Key`/`Value`;
  `Padded`'s `Int`/`Width`, both `Int`) must be distinct newtypes *and* tagged at
  the call site — `Padded(Width(4))`, `insert(Key("a") * Value("1"))`. The
  checker rejects a construction where written order would decide an untagged
  value's slot (`check_product_construction_types` runs the assignment forward
  and reversed; divergence is the error), and this covers both a product type's
  fields and a constructor's declared input components. Where order *is* the
  meaning, the input is a repetition (`gt = Int^2 => Bool`, reached as `Int.1`/`Int.2`),
  which binds positionally and is exempt. The formatter never reorders `List(…)`
  or method/pipe args.
  A piped construction stands in for a call only when it takes the arguments
  written: `x -> Newtype` relabels and a multi-field product takes the rest of
  its fields, but any other name carrying arguments must match a declared
  constructor at that arity — otherwise the relabel drops them and codegen
  emits the wrong stack shape.
- **Canonical call form: values flow through pipes, literals are born in the
  parens.** `canon check --fix` (`canon_expr` in `src/formatter.rs`) rewrites
  every call: computed first input pipes (`B(A)` → `A -> B`); a lone scalar
  literal never pipes into a construction (`"hi" -> Greeting` → `Greeting("hi")`);
  a same-kind primitive wrap unwraps (`Int(3)` → `3`); builtins
  (`is_builtin_pipe_vocabulary` in `src/ast.rs`) have no prefix form so literals
  keep piping; multi-input calls keep the pipe; zero-arg and `List(…)` stay
  prefix. A `joined` chain containing literal text folds into a backtick format
  string (`fold_joined_chain`) — all-computed chains stay pipes (`joined` is
  also list concat; only literal text proves strings). An interpolation hole
  that overflows its line breaks onto indented lines (`emit_base_at` /
  `LitWriter` in `src/formatter.rs`); static literal text is content and never
  moves. Semantics-preserving because `compile_method_call` routes any type-name
  method through the single `compile_constructor` path unless the name is a
  builtin or has a func-table body. Scalar newtypes erase, so `static_recv_type`
  recovers the type from the syntactic constructor name. The checker mirrors this
  (`is_piped_construction`).
- **Three codegen encoder modes** (CLI / HTTP / web) each carry a fixed import
  block; adding a defined helper shifts `fn_user_start` in all three. Both emitted
  sections derive from the single `compiled_user_funcs` list so lengths can't
  desync.

### Types and functions

The right side of `=` decides: an arrow makes a function, lowercase
(`take<T> = Int * List<T> => List<T>`), anything else a type, capitalised; the
wrong case is a checker error, outside dependencies. An arrow that makes a new
type is an anonymous constructor. Full treatment in
`docs/src/spec/types-and-functions.md`.

- **A function is a type inside the Rust compiler.** `Parser::new` splits
  `take<T> = …` into a typedef marked `function` and an anonymous arrow, under a
  capitalised name; `Parser::surface` keeps the names as written, for the
  formatter. `canonc` keeps them in its tree and lowers them in `typed.can`.
- **A trait is a function declared over a bare type parameter** (`ord<T> = T^2 =>
  Order`), provided by declaring it again on a type (`ord = Ticket^2 => Order`) and
  asked for by a bound (`<T: ord>`).
- **Constructor families.** A type may declare several self-named constructors,
  selected by the first argument's type (`Unit => Greeting`, `Bool => Greeting`,
  `Int => Greeting` coexist). Duplicate `(receiver, name, first-input)` bodies are
  a checked error.
- **`=>` declares, `->` executes.** Declaration sites (constructor/shape sigs,
  lambdas, dispatch arms, function types) use `=>`; a `->` there is a parse error.
  Execution (the postfix pipe) is `->`-only. Legacy `value.( arms )`, `* (X) =>`,
  `::<T>`, and comma params are parse errors. `.`-method-calls survive only for
  camelCase FFI bindings; `B(a)` prefix survives only where the literals-in-parens
  rule puts it. **No implicit dependency threading:** an omitted argument is a
  missing-argument error even when exactly one in-scope value matches.
  **An identifier names a value, never a type**: parameters, repetition
  components and arm bindings are the only things that carry one, so a name in
  expression position must be in scope. `Unit` is the sole exception — the
  single-value type's name *is* its value — but not a **capability**: the
  zero-data type a WASI binding file names after its interface
  (`SystemClock`, `Stdout`, `Environment`; `SymbolTable::capabilities`) is
  a value only where a parameter binds it, and only the entry receives one
  (spec § Capabilities). Every interface binding takes its capability
  first (`SystemClock => Now`); `print`/`eprint` take `Stdout`/`Stderr`.
- **Anonymous arrows are the one constructor form.** `(A) => B { … }` declares the
  `B` constructor (return type with `Result`/`Option`/`Future` peeled). The named
  spelling `B = (A) => …` still parses but `--fix` rewrites it when the name is
  exactly the constructed type; named declarations survive only as shape impls.
  Checked: a receiver-less bodied decl must be named after the type it constructs;
  a receiver-carrying one must be a declared shape or a newtype of its return; an
  arrow whose constructed type appears in its own input is a **command** and must
  take exactly one other input, its **message** — a declared non-primitive type
  that is not a part of the receiver (`Clear = Unit`, `Clear * Todos => Todos`),
  applied by piping the value into it (`todos -> Clear`). Commands live in their own
  tables (`SymbolTable::messages`, codegen `commands`), never in the constructor
  family, and `todos -> Todos(Clear())` is an error. **Shapes are rejected outright** —
  no exceptions; the interpolation hooks are ordinary result-newtype families. A single
  named input drops its parens (`A => B { … }` == `(A) => B { … }`); products and
  generic inputs keep them.
- **Nullary is `Unit => X`, not `() => X`.** `Unit` is the single-value type — the
  name of "no input". A lone `Unit` param normalizes to zero params; call sites
  stay `X()`. `()` is not a declaration form.
- **Entries are anonymous, selected by world-shaped return.** CLI entry is
  the anonymous arrow returning `Run` (`Run = Result<Unit, String>` from
  `canon`, so the body ends `Ok()`), its inputs the capabilities it receives
  (`Environment * Stdout => Run`, or `Unit => Run`); HTTP handler is
  `Request => Response`. `resolve_new_syntax` renames a Cli-world-returning entry
  back to `main` (so ordering exemption + `$start` inlining key on it); a literal
  `main` name is a checker error. All `Unit`-rooted types are interchangeable in
  return position. The web triple is type-selected too: `Model => Html` (view),
  `Unit => Init`, `Model * Msg => Model` (`Init` is a marker newtype; update is the
  model's command for the stdlib `Msg`).
- **Value-level pipe.** `value -> B` == `B(value)` == `value.B()` (a `MethodCall`
  with `piped: true`); `-> B?` is the pipe plus postfix `?` — a dispatch whose
  leaving variants `checker::try_plan` reads off the return type (recorded on
  `Expr::Try::exits`, so checker and codegen share one answer).
- **Structural type merge.** Two files declaring the same name with the same
  canonical body (`ast::type_expr_canonical`) are one type; differing bodies hard-error.
- **Minimal primitives doctrine.** A builtin is justified only by wasm numerics,
  linear-memory layout, canonical-ABI machinery, or a host boundary. Everything
  else is stdlib Canon — `Bool`'s `and`/`or`/`not` are pure dispatch in
  `bool.can`.
- **Newtype substitutability in returns.** A body producing `Html` satisfies
  `-> Button` where `Button = Html` (return check walks both alias chains).

## Key conventions

- **Alphabetical ordering** applies to product fields, union variants, function
  declarations, and dispatch arms. `--fix` auto-sorts; checker errors are the
  backstop. Union dispatch is exhaustive (no wildcard) and duplicate-free; literal
  dispatch (String/Int) requires a trailing catch-all. Dead code (declarations
  unreachable from the entry) is a hard error, and `tests/format_corpus.rs` fails
  if any checked-in `.can` drifts from canonical format.
- **Imports: `Name <- path`, derived.** A **module is a folder**. A file names
  its own folder's declarations by the name → file rule (`kebab(Name).can` or
  `.md` beside it, non-recursive) and the prelude's (`canon`) bare; every other
  name — another folder, a dependency, the project `bindgen/` — needs importing at
  the top of the file, one line per module sorted by path, its names joined
  by `*` and sorted (`Claude * Prompt * Reply <- anthropic`). The path is the folder from its
  package's root, `@version`s dropped (`user`, `wasi.clocks.monotonic-clock`),
  behind the package's name for another package (`greet`, `canon.time`). The
  loader finds what each file needs (`LoadedSource::imports`); the format phase
  reports a difference from what is written (`import_error` in
  `src/checker/mod.rs`) and `--fix` writes it (`formatter::format_with_imports`).
  An unimported name two modules declare is an ambiguity error. Same-named
  declarations from different modules get internal spellings
  (`canon.time.Now`, `qualify_names`), each reference the one its file
  imports, so the checker never sees two types under one name. Machinery:
  `src/loader.rs`.
- **Indexing is 1-based** everywhere (`byteAt(1)`, `-> at(1)`, `.1`);
  `substring(a, b)` is inclusive both ends. Deliberate — don't "fix" to 0-based.
- **Pipeline:** source → lexer → parser → checker (format phase + semantics) →
  codegen (wasm core → Component Model wrapper). Formatting is a compiler phase:
  `check_loaded` diffs each source against its canonical rendering (divergence =
  `CanonError::FormatError`) fused with the semantic checker. `wasm-encoder` /
  `wit-component` produce the `.wasm` in-process; `canon run` executes it on
  embedded wasmtime.
- **Standard library** is layered but ships as one bundled package, `canon` —
  the prelude, whose names need no import. Anything a program can live without
  is a package of [canon-packages](https://github.com/Almaju/canon-packages),
  reached only through `canon add`. Keep the prelude to what every program needs.
  It declares WIT deps by vendoring under `wit/`; `canon install` materializes
  bindings into `bindgen/<ns>/<pkg>@<ver>/<iface>/main.can`. Hand-written wrappers under
  `src/` pipe into binding constructors by the type each constructs
  (`GetRandomU64() -> Random`). String-processing idioms (`Url` validation, JSON
  escaping, RFC-3339 `Now`, case mapping) are pure Canon. The runtime fulfils WASI
  through `wasmtime_wasi::p3`. Regenerate with `just regen-bindings`; never
  hand-edit `bindgen/`.
- **Binding files are recognized by shape and path**, never a header (the grammar
  has no packaging keyword). An interface module's `main.can` under a versioned
  package dir has its bindings lifted into externs by `apply_bindings` in `src/loader.rs`. Preferred
  form: a string-anchored anonymous constructor — `Float => Number { "from-float" }`
  — whose single string body is the WIT fragment verbatim; `apply_bindings` sets
  `extern_wasm.path = "<urn>#<string>"`, unwraps `Future<T>` for async, and mints
  a `Self`-constructor. Each binding is discovered by the type it constructs, so
  `canon install` mints a result newtype per function (`Now = Instant`), named as
  WIT names it — the interface's folder is its module, so two `now`s are both
  `Now`, imported from `wasi.clocks.monotonic-clock` or `…system-clock`
  (bindgen writes a file's imports of sibling interfaces); a record, enum, variant or flags type is a module of its own beside its interface, its parts named as WIT names them (`Instant = Nanoseconds * Seconds`), and a field read through its record (`Now.Instant.Seconds`) needs no import; a no-result function mints a `Unit`
  newtype. A resource's constructor, statics and methods bind the same way under
  their bare WIT name (`Error => Trace { "[method]error.trace" }`), the handle
  one more input; two in one interface that would mint one name are skipped by
  `canon install`. The extern lowering passes inputs in the WIT's order
  (`in_wit_order`) and reads any result back through a generated decoder
  (`codegen/wasm/decode.rs`). The camelCase alias form survives only in the
  hand-written `wasi/http` `types/main.can`, whose calls the HTTP world emits
  inline. Scalar-newtype receivers
  are declared as bare `Int`.
- **No package manifest, no reserved filenames** — file structure is the whole
  declaration. A **package** is a dir with `.can` files under `src/` (name = dir
  name; artifacts in its `build/`); its **entry file is found by shape**
  (`scan_src_entries` in `src/main.rs` parses each top-level `src/*.can` and
  classifies the world-shaped declaration), mirroring the language's anonymous
  entries — `main.can` is a convention, not a rule. An HTTP entry beside a web
  triple (two files) is a **fullstack package**: `canon run` serves bundle +
  handler from one process/origin, `canon build` writes both into `build/`. A
  **workspace** is a dir whose immediate subdirs include packages. **External
  imports** = the `wit/` dir; **dependencies** = `src/<name>@<ver>` entries written by `canon add` — a directory in place (a bundled `<ns>/<name>` at the toolchain's version) or a pin, a one-line file holding `<git-url>` fetched at its `v<ver>` tag (`src/deps.rs`); the entry's name is the lockfile, and a package's own pins come with it. A dependency's `wit/` installs into its own `bindgen/` (`src/install.rs`), so it imports its bindings as in its own repository. The
  **project root** is the nearest ancestor with a structural marker (`src/` with
  `.can` files, `wit/`, `bindgen/`) — `src/install.rs`. Each `bindgen/`
  has an `_install.toml` sidecar (staleness detection only; committed for
  `canon`, gitignored for user projects).
- `build.rs` walks `packages/` at build time into a bundled-package registry; drop
  a file under `packages/<ns>/<pkg>/` and the next `cargo build` picks it up.
- Examples must compile and run after changes — `just examples` to verify.

## Code style

- Rust follows `rustfmt` (`just fmt`); keep `clippy` clean (`just clippy`).
- `canon-window` (`window/`) depends on `tao` and `wry` only; nothing else
  may use them.
- Dependencies are limited to the Bytecode Alliance wasm toolchain
  (`wasm-encoder`, `wit-parser`, `wit-component`, `wasmparser`,
  `wasm-compose`), the embedded
  runtime (`wasmtime`, `wasmtime-wasi`, `wasmtime-wasi-http`, `tokio`), and the
  hyper HTTP stack for `canon run --addr`. Don't add dependencies outside that
  orbit.

## Canon language quick reference

```
Bool = False + True                            # union
User = Birthday * Username                     # product

Greeting => Loud {                             # constructor (paren-free single input)
    Greeting -> joined("!")
}

Unit => Loud {                                 # nullary constructor (Unit = "no input")
    "HELLO"
}

Stdout => Run {                                # CLI entry (anonymous, returns the Run world;
    "hello" -> print(Stdout)                   # its inputs are the capabilities it receives)
    Ok()
}

True() -> (                                    # dispatch (branch on union); scrutinee pipes in with `->`
    * False { "no" -> print(Stdout) }          # arms elide their type in return position (it is the
    * True  { "yes" -> print(Stdout) }         # enclosing return type); elsewhere: `* False => Unit { … }`
)

path -> (                                      # literal dispatch (String/Int scrutinee);
    * "/notes" { Index() }                     # the catch-all arm is required, always last
    * String { NotFound() }
)

List(1 * 2 * 3) -> List((Int) => Int { Int -> product(2) })  # lambda (keeps parens)

Model => Html {                                # HTML literal ({…} interpolates;
    <div><span>{Model -> String}</span></div>  # String/Int escape, Html passes through)
}

`count is {Int}, doubled {Int -> product(2)}`  # format string (backtick + {expr} holes;
                                               # holes convert via `-> String`, {{ }} escape
                                               # braces; plain "..." stays inert)

Percent = Int                                  # laws: no body, the equations define it

Int => Option<Percent>

Percent -> ge(0) = True()                      # a type name is any value of the type
Percent -> le(100) = True()

double = Int => Int                            # function: lowercase, declared by an arrow

Int -> double = Int -> sum(Int)
```

- No local variables, no `let`, no `if`/`else`, no comments in the language.
- Imports: `Foo` from the file's own folder (`foo.can`) or the stdlib needs
  none; any other gets `Foo <- folder.path` at the top, written by
  `canon check --fix`.
- See the language spec under `docs/src/spec/` for the complete specification.
