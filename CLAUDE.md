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
emits **WebAssembly components** directly. A file says what is true: types,
passages between them (`Order -> Fee | TooHeavy`) and, under each header, laws
that are each true alone; the compiler finds the program. Small surface area —
no `if`/`else`, no loops, no local variables, no function names, no comments;
imports are one derived line per module (`Id & Name from user`) that `canon
check --fix` writes. What a passage touches stands after `!` in its header.
Guiding rule: **wherever ordering is discretionary, the compiler enforces
alphabetical order.**

The full specification lives under `docs/src/spec/` — the canonical design doc.

**The docs site is itself a Canon program.** `docs/src/main.can` is a
web app that renders the `docs/src/*.md` pages via the
`markdown` renderer (pinned from canon-packages), compiled by `canon build docs` to wasm (dogfoods the web
target: see `docs/src/reference/web-target.md`). Page content stays plain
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
| `docs/` | Documentation site. `src/main.can` + `src/styles.can` are a Canon web app rendering `src/*.md` via the `markdown` renderer (`src/markdown@…`) in the `kit` shell (`src/kit@…`, the one the packages site uses); `canon build docs` → `docs/build/` (wasm + `canon-web.js` host + `index.html`). The view also renders the tour's editor and the playground (a textarea over a `<pre>`, typed into through `data-msg-input`); code is colored by the `highlight` package (pinned `src/highlight@…`), through `markdown` for the pages. `assets/canon-play.js` (the compiler in the tab, and a host that runs what it emits) and `assets/docs-enhance.js` (run buttons) are injected by the deploy: running a program is the one thing left to page JavaScript. `landing/index.html` is the marketing page, its code windows written plain and colored at deploy by `colored/` (a Canon program over `highlight`, which also puts kit's `Theme` and highlight's `Palette` in front of its stylesheet). Deploy puts landing at root, app under `/doc/`. The prelude's `canon doc` reference is published by the packages site, as the package `canon` (`packages/canon/README.md` is its page). |
| `src/` | Compiler source (Rust) |
| `src/written.rs` | A source as a person writes it, on its own: its layout, for the format phase and `--fix`, and what each of its declarations says, for the faults an editor shows (phases `layout` and `epitomes` of `canonc`). |
| `canonc/src/core/` | The **core** is a small tree of dispatches and pipes, no text, that the checker and the generator read. Only `canonc` reads it: on the way from one of its phases to the next, and in `src/prelude.txt`, it is **packed**, a line of bytes where each piece starts with the letter that says what it is, a text with its length, and a list ends with `;` (`Fee = Int` is `t3:Fee;f1:3:Int;;`; written by `canonc/src/core/packed.can`, read by `canonc/src/parsed.can`). `cored.can` holds the names it gives the library's (`Text` is its `String`), and `source-message.can` puts messages back in the words of the source. |
| `src/checker/` | What `canon check` says of a loaded program: the format of its files (`mod.rs`), then what is wrong in its meaning, asked of `canonc` (`ruled.rs` hands it the roster and puts its answers back in the source) |
| `src/codegen/` | From a loaded program to its bytes: `mod.rs` hands it to `canonc`, which keeps what the entry reaches (`canonc/src/foraged.can`), with the WIT of its bindings, then asks it for the component around the modules that come back, with the WIT these name; `canonc.rs` runs `canonc.wasm`, kept in machine code under `~/.canon/cache` |
| `src/library.rs` | What a library exports: the constructors of its `src/` that have a WIT shape, as the interface `canon:<package>/<package>`, which `canonc` writes (`canonc/src/shipping/`) |
| `src/error.rs` | Error types and spans |
| `src/loader.rs`, `src/reading.rs` | What a program loads. `loader.rs` lists and reads the files that the piece `shelf` (`canonc/src/shelf/`) picks: what a program may name, the files that each one names and the interface that a binding's path spells; `reading.rs` hands them to the piece `load` of `canonc/src/score/` (`load-movement.can`), which says what to ask (`survey` for what a file declares, `solved` for what its laws give, `loading` for which files the program loads, then `stamped`) and gives back the program, or its first fault. The solver's answers are kept in `~/.canon/cache/solved`; `docs/src/reference/laws.md` lists the kinds of law; keep it in step. |
| `src/bindgen.rs` | `canon bindgen` and what `canon install` generates: it hands the WIT files (`src/wit.rs`, which finds them) to `canonc/src/bindings/`, which writes the bindings |
| `src/command.rs` | What the commands ask of the machine: look at a folder, check, compile or build an entry, print, run, serve, write a guide or bindings. `canonc/src/command/` conducts them (the piece `command` of `src/score.rs`): it reads the command line (`command-line.can`), answers for help (`told-movement.can`, its texts in `*-help.md`), finds what to compile (`package-target.can`) and says what to do next (`step-jobs.can`, `command-tour.can`). |
| `src/main.rs` | CLI entry: `lsp` and `--version`; every other command goes to `src/command.rs` |
| `src/toolchain.rs` | The toolchain launcher, and what `canon use` and `canon upgrade` ask of the machine |
| `src/add.rs` | `canon add` — writes a dependency into `src/` as `<name>@<version>`, replacing another version: a bundled `<ns>/<name>` copied as a directory at the toolchain's version, or `<git-url>@<tag>` written as a pin (a one-line file holding the URL) once the tag is fetched. |
| `src/deps.rs` | Dependency resolution: each `<name>@<version>` entry of a package's `src/` is a directory in place or a pin fetched (git clone at `v<version>`) into the store `~/.canon/deps/`, following each fetched package's own entries: which to read, `canonc` says (`canonc/src/pins/`). The loader reads them all from a view `~/.canon/views/<hash>/<ns>/<name>@<version>/`, rebuilt when what it reaches changes. |
| `src/compose.rs` | Reads the components the project and its deps ship under `components/`, for `canonc` to link into the program each one that gives an interface it imports (`canonc/src/wrapped/linked-shipment.can`); the `.wit` beside the `.wasm` is read back from the linked bytes. |
| `src/stamped.rs` | What `canonc` makes of the files of a loaded program: the **roster**: a line per item (where it comes from and what kind of item it is) and the items packed, copies of what is written with letters among them. Every later question (`ruling`, `rehearsed`, `library`, `emitted`) hands that roster on as it is (`Stamped::roster`); `canonc/src/roster/` reads it. A fault comes back as a number in that program, of which `files` has the file. |
| `src/prelude.rs`, `src/prelude.txt` | The prelude, read and solved ahead (`just update-fixtures` when it or `canonc` changes; until then the edited files are read again when they are loaded). |
| `src/doc.rs` | `canon doc` — the generated API reference. Renders a static site: a page per type with its definition, the passages that give it, and every passage accepting it; a page per module with its declarations. A directory of packages renders as one site with an index (`canon doc packages`). |
| `src/playground.rs` | The compiler's own browser entry (`wasm32-unknown-unknown`, `[profile.playground]`) — `canon_format`/`canon_compile` over a byte buffer, driven by `docs/assets/canon-play.js`. No imports; the stdlib is already in the binary |
| `src/webhost.rs` | Web target's browser side — generated JS host, `index.html` shell, static server for `canon run --addr` |
| `src/window.rs` | Desktop side of the web target: `canon run` of a web or fullstack package spawns `canon-window` (the binary beside `canon`) and answers its requests in process (`runtime::App`), framed over its stdin/stdout. `canon build` writes the app beside the bundle: a copy of `canon` named after the package (`bundled_app` in `src/main.rs` makes it show that bundle) and `canon-window` |
| `window/` | `canon-window`, its own crate so `canon` never links the GUI libraries: a `tao` window holding the OS's web engine (`wry`), every `canon://` request sent to `canon` as a frame (`window/src/frame.rs`, shared with `src/window.rs`). On Linux it needs WebKitGTK (`libwebkit2gtk-4.1-dev` to build); the release ships it for macOS, Windows and x86_64 Linux |
| `src/lib.rs` | Public crate modules |
| `build.rs` | Walks `packages/` → bundled-package registry baked into the binary. A dir with `src/` is a package named by its path (`packages/canon/` → `canon`, `packages/canon/sandbox/` → `canon/sandbox`). |
| `packages/canon/` | The standard library — the **prelude**, the one package resolved by name without vendoring. `src/` states everything by laws (`tests/prelude_equations.rs` pins it); WIT-derived bindings under `bindgen/` (committed), vendored upstream WIT under `wit/` (the import declaration — no manifest). |
| `packages/canon/sandbox/` | The one other bundled package: the `canon:sandbox` WIT that `canon run` serves (`src/runtime/sandbox.rs`), vendored by `canon add canon/sandbox`. Every optional package (API clients, databases, formats, `ui`, `router`, …) lives in [canon-packages](https://github.com/Almaju/canon-packages), one folder each tagged `<name>@vX.Y.Z`, added with `canon add https://github.com/Almaju/canon-packages//<name>@v…`; `src/canon_packages.txt` (`just package-index`) lists each one's version and root names, so `canon add canon/<name>` answers with that command and the checker names the package that declares an unknown name. The prelude holds the language's types and one wrapper per WASI interface, nothing else. In-repo consumers (the docs app, examples) pin them (`src/<name>@<version>`, fetched from GitHub); `tests/runtime/` holds a directory copy; compiler tests that need a package use `tests/fixtures/packages/` (`router` for `canon doc`, `sqlite` for component linking) or an example's dependencies (`common::vendor_from`). |
| `packages/canon/bindgen/` | Generated WASI bindings (`wasi/<pkg>@<ver>/<iface>/main.can`, one module per interface, and `<iface>/<type>/main.can` for each record, enum, variant or flags type with its parts), from `just regen-bindings`. Derived — never hand-edit. An interface's `main.can` under `src/` shadows its `bindgen/` twin and the type folders beside it. |
| `packages/canon/wit/wasi/` | Vendored upstream WIT — source for the bindings. Bumped when WASI advances. |
| `canonc/` | The self-hosted compiler, written in Canon over the prelude; it reads a packed program. `src/feedback.can` is what `canon` asks: a phase and a text, answered by a text (`editor`, a message of an editor for what it asks and what to answer (`src/editor/`, where `sight-movement.can` says which names the open file sees); `emitted`, a program for the module as hex, since Canon emits bytes through strings, or a diagnostic; `ruling`, a loaded program for what is wrong in it; `solved`, a file with laws for the bodies they ask for; `survey`, the files of a package for the program each one is; `guide` and `site`, the declarations of a package for the pages of `canon doc` (`src/guide/`); `loading`, those programs for the files that one loads, the imports each needs, what its names mean and what its types' shapes give; `rehearsed`, a test file for the module that runs its tests and its examples (`src/rehearsed/`); `stamped`, a loaded program for the copies it needs of what is written with letters; `locating`, a piece of a program for where it is written; `worlds`, the files at the top of a package for what starts in each; `titles`, files for the names each declares; `layout`, sources for their canonical form; `epitomes`, files for what each of their declarations says). `src/main.can` asks the same from a command line, on files. `src/written/` reads the source itself into a tree (`node.can`) and lays it out; `src/kinds/` says what each name of that tree is and the type of each expression, `src/decision/` which law answers, `src/tables/` and `src/addresses/` what tables and HTTP addresses stand for, and `src/core/` turns them into the program it generates from (`transcript.can` a whole file, `rendition.can` its declarations), `src/derived/` says what a type's shape gives (spec § Reading and Writing JSON): the JSON readers and writers of the types a program reads or writes without a passage of its own, the text of its refusals, its equalities and a web app's update, and `src/loaded/` which files a program loads, what each imports and how a name two modules declare is spelled (`invoice.can` is the way in, `legacy.can` says what is derived, which the files are loaded again with), `src/horizon/` what each file sees of the others (`panorama.can`: one glossary for all, and per file the names that several declare differently; `survey.can` is the way in, `locating.can` finds in its text the piece that the path of a fault leads to (`fault-nominees.can`), `leaflets.can` lays files out, `epitomes.can` sums up declarations). `src/solved/` is the law solver over the core (`solved.can`; `stated-laws.can` what the laws say, for the checker; `numeral/` the laws of numbers, `sketch/` the shapes a text has, `grammar/` the readers they give, `quill/` the numbers written in digits, `mirror/` reading as the inverse of writing, `tile/` the texts written block by block, `orchard/` the laws of recursive types, whose operations `search/` finds on small collections and `proof/` proves on all; `appeal.can` is the way in), whose answers `tests/solved_corpus.txt` holds. `src/stamped/` makes, of each passage and type written with letters, the copy each use asks for (`stamped-program.can` is the way in), and `src/roster/` reads the program it answers. `src/checked/` is the checker: what is wrong in a loaded program and where (`ruling.can` is the way in). `src/bound/` writes, for each binding of a program, the passage that moves its values between Canon's layout and its WIT's, and for each export of a library the same seen from the other side (`quay.can`; `harbour.can` is the way in). `src/flows/` writes a stream as the choice of what its pieces come from, each with the passage that gives the next one (`flowing.can` is the way in). `src/wrapped/` writes the component: a first module, `room`, holds the memory, so that what is imported can be lowered before the program's module is instantiated; then the types, the imports, the lowered functions, the instances and what is exported (`modules-answer.can` says what a program's modules name, `wrapped-component.can` is the way in). `src/interfaces/` reads WIT files, for the checker and `src/bound/` to know what a binding names (`tests/interfaces_corpus.rs` compares it with `wit-parser`). Phases: `parsed.can` (the packed program as the tree of `item.can`/`expr.can`), `rooted.can` (what each name is; `catalog.can` files every declaration under its name once, `pool.can` interns string literals), `emitted.can` (sections, plus hand-encoded runtime helpers as hex: alloc, string and list primitives, `print`). Every module imports the `wasi:cli/stdout` and async builtins it may need (calls into them trap outside a component); an entry answering `Run` adds the `wasi:cli/run` export and the world's `component-type` section, so `wit-component` makes it a component. Int is `i64`; a union is a 16-byte cell (tag, payload at 8); a list is a length and a pointer to its slots (a fresh list points at itself, slots at 8; `append` grows a shared backing with a capacity, so building a list costs amortized O(1) per element). **It self-hosts** (`tests/canonc_self_hosts.rs`): the module it emits for its own source, handed that source, emits the same bytes. That fixpoint, committed as `src/codegen/canonc.wasm` (refreshed by `just update-fixtures`), is what `canon check` asks and `canon build`/`run`/`test` generate code with (`src/codegen/canonc.rs`): there is no other generator. |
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
active toolchain; `install.sh` reads `CANON_CHANNEL`. Machinery:
`src/toolchain.rs`.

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
  canon/<name>_test.can        # language tests: examples `X(Y) = Z`
packages/canon/src/<name>_test.can  # the prelude's own tests — `canon doc` shows them as its examples
  canonc/<name>.can            # answers `Nothing -> Answer` (or is a `Run`), as its golden `.stdout` says
  common/mod.rs                # shared harness helpers
  *_fixtures.rs / canon_tests.rs / checker_api.rs  # per-layer harnesses
```

Pick the layer by **what the test observes**:

| To test… | Use… |
|---|---|
| checker accepts this source | `tests/checker/ok/<name>.can` |
| checker rejects with a specific error | `tests/checker/fail/<name>.can` + `.stderr` |
| program runs end-to-end, prints exactly this | `tests/runtime/<name>.can` + `.stdout` |
| a language feature produces the right value | an example `X(Y) = Z` in `tests/canon/<file>_test.can` |
| a passage of the prelude gives the right value | `packages/canon/src/<file>_test.can` (its examples in `canon doc`); a canon-packages package tests itself there |
| the solver finds a program for a kind of law | a program in `tests/laws/` (`tests/laws.rs`) |
| a program fails as it should, a server's answer, a page's HTML | `tests/canonc/` (`canonc_programs.rs`) |
| the parser handles an edge case | `tests/checker/ok/<name>.can` |
| a compiler API under unusual input | `tests/checker_api.rs` (keep rare) |

**Adding a test:** drop the `.can` file in the right dir — the harness discovers
it. For `fail/`, `runtime/` and `canonc/`, run `just update-fixtures` to generate the
sibling golden, then review and commit both. For a canon test, add an
example (`Sum(1 & 2) = 3`) to a `*_test.can` file (`tests/canon/` for the
language, the package's `src/` for its own surface).

**Updating goldens:** when output changes intentionally, `just update-fixtures`
rewrites every golden; the `git diff` is your review surface.

**Examples** are the test form: a line at the margin that starts with a value
(`Shout("hi") = "hi!"`). Both sides must be of one type. They live in
`*_test.can` only, sorted; `canon test` prints each as written, and `canon doc`
shows them on the pages of the types they name. What an example can't say (a
failure message, something of the world) is a name for a `TestResult`:

```
MarkMovesForward = TestResult

MonotonicClock -> MarkMovesForward
  ! MarkMovesForward = TestResult(Mark(MonotonicClock) > 0)
```

- Any failure drives exit 1 (pinned by `tests/exit_code_test.rs`).
- `canon test <dir>` runs every `*_test.can` in **one process** (shared stdlib
  parse + one wasmtime engine); `<file>` keeps the single-file path. A per-file
  compile failure is isolated. `just test-can` is the local-iteration view.
- **A package's tests are its documentation.** `canon doc` reads every
  `*_test.can` under `src/` as examples.
  `build.rs` leaves test files out of the bundle, so
  `canon add` never vendors them. The prelude's tree is testable in place: a
  local file that is a bundled file's source loads as the bundled file
  (`bundled_twin` in `src/loader.rs`).

**Examples are not tests.** `examples/` holds readable programs that demonstrate
real-world usage (HTTP servers, file I/O, JSON, randomness — non-deterministic by
nature). They're a `just examples` smoke check, not a coverage layer. Small
deterministic feature tests go in `tests/runtime/`.

**Known codegen gaps.** Features codegen doesn't implement are hard checker
errors — the accepted language and the implemented language are the same set.
The canonical list is `docs/src/reference/codegen-gaps.md`, mirrored by the
messages of `canonc/src/checked/` and by `canon install`'s skip reasons
(pinned together by `tests/codegen_gaps.rs`). Add new gaps in both places, not
here.

## Language invariants

The rules the code won't spell out; `docs/src/spec/` has them in full.

- **A name is a type.** Nothing else has a name: a passage is known by its two
  sides, a value on a line by the type it is given. One letter is any type
  (`List(T) -> Reversed(T)`), `Ticket 1 & Ticket 2` two values of one type.
- **A line is true alone.** No line depends on the one above, so the laws of a
  passage are sorted and there is no "otherwise". Every case has exactly one
  answer: none or two is an error, told with the values that show it.
- **A header says everything**: the inputs, the answer, its refusals, what it
  touches after `!`, its bounds after `where`. A refusal climbs by itself and
  every header on its way lists it; a line that only passes it on is refused.
- **`X(Y)` is the one way to ask**: a part, what a passage gives, or the X of
  each item. Values are matched by type, not position: two of one type are
  named (`From = 1 & To = 5`), or the checker refuses.
- **An operation is named by its answer**, a noun or a participle (`Sorted`,
  `Reversed`), never a verb. A program's type cannot take a library
  operation's name.
- **`&` puts together, `|` chooses, `then` appends.** One sign, one meaning:
  `+ - * < <= > >= = !=` are arithmetic and comparison.
- **Capabilities.** The zero-data type a WASI binding names after its interface
  (`Clock`, `Output`, `Environment`) comes from the entry alone. A line that
  touches one starts with `!`; `new Output = old Output then X` prints X.
- **Entries are selected by header**: `Run -> Nothing | Text`, `Request -> Response`,
  addresses (`Get("/todos") -> (200 & Todos) | 500 ! Todos`, every status in the header), or
  a page (`Model -> Html`, `Nothing -> Init`, `Message & Model -> Model`).
- **A name for `Int`, `Text`, … is that type at run time**: a binding declares
  the primitive, not the name.
- **A binding** is a header with the WIT function's name, a text, under it.
- **Structural type merge.** Two files declaring the same name with the same
  definition are one type; differing ones are an error.
- **Minimal primitives doctrine.** A builtin is justified only by wasm numerics,
  linear-memory layout, canonical-ABI machinery, or a host boundary. Everything
  else is Canon in the prelude.

## Key conventions

- **Alphabetical ordering** applies to the parts and cases of a type, the
  inputs of a header, declarations, laws and examples. `--fix` auto-sorts;
  checker errors are the backstop. Dead code (declarations
  unreachable from the entry) is a hard error, and `tests/format_corpus.rs` fails
  if any checked-in `.can` drifts from canonical format.
- **Imports: `Name from path`, derived.** A **module is a folder**. A file names
  its own folder's declarations by the name → file rule (`kebab(Name).can` or
  `.md` beside it, non-recursive) and the prelude's (`canon`) bare; every other
  name — another folder, a dependency, the project `bindgen/`, or one the folder
  takes from the prelude (`Sorted from shop`) — needs importing at
  the top of the file, one line per module sorted by path, its names joined
  by `&` and sorted (`Claude & Prompt & Reply from anthropic`). The path is the folder from its
  package's root, `@version`s dropped (`user`, `wasi.clocks.monotonic-clock`),
  behind the package's name for another package (`greet`, `canon.time`). The
  loader finds what each file needs (`LoadedSource::imports`); the format phase
  reports a difference from what is written (`import_error` in
  `src/checker/mod.rs`) and `--fix` writes it (`written::laid`).
  An unimported name two modules declare is an ambiguity error. Same-named
  declarations from different modules get internal spellings
  (`canon.time.Now`), each reference the one its file imports, so the checker
  never sees two types under one name. Machinery: `src/loader.rs`,
  `canonc/src/stamped/registrants.can`.
- **Indexing is 1-based** everywhere (`ByteAt(Text & 1)`, `At(List & 1)`, `Ticket 1`);
  `Substring` is inclusive both ends. Deliberate — don't "fix" to 0-based.
- **Pipeline:** source → core (`canonc`, asked by `src/reading.rs`) → laws → checker (format phase + semantics) →
  codegen (wasm core → Component Model wrapper). Formatting is a compiler phase:
  `check_loaded` diffs each source against its canonical rendering (divergence =
  `CanonError::FormatError`) fused with the semantic checker. `canonc`
  writes the `.wasm`, component included; `canon run` executes it on
  embedded wasmtime.
- **Standard library** is layered but ships as one bundled package, `canon` —
  the prelude, whose names need no import. Anything a program can live without
  is a package of [canon-packages](https://github.com/Almaju/canon-packages),
  reached only through `canon add`. Keep the prelude to what every program needs.
  It declares WIT deps by vendoring under `wit/`; `canon install` materializes
  bindings into `bindgen/<ns>/<pkg>@<ver>/<iface>/main.can`. Hand-written wrappers under
  `src/` ask the bindings (`Unix = Seconds(Now(Clock))`). String-processing idioms (`Url` validation, JSON
  escaping, RFC-3339 `Now`, case mapping) are pure Canon. The runtime fulfils WASI
  through `wasmtime_wasi::p3`. Regenerate with `just regen-bindings`; never
  hand-edit `bindgen/`.
- **Binding files are recognized by shape and path**, never a header. An
  interface's `main.can` under a versioned package dir gives its URN
  (`canonc/src/shelf/binding-urn.can`), and `canonc/src/stamped/moored-items.can`
  binds each passage to `<urn>#<string>`. Each answers with a type named after the
  WIT function; a record, enum, variant or flags type is a module of its own beside its
  interface. Two functions of one interface that would give one name are skipped
  by `canon install`. `canonc` writes the passage that
  hands the inputs over in the WIT's order and reads the result back
  (`canonc/src/bound/`).
- **No package manifest, no reserved filenames** — file structure is the whole
  declaration. A **package** is a dir with `.can` files under `src/` (name = dir
  name; artifacts in its `build/`); its **entry file is found by shape**
  (`worlds` in `src/command.rs` asks `canonc` what starts in each
  top-level `src/*.can`), so `main.can` is a convention, not a rule. An HTTP entry beside a page
  (two files) is a **fullstack package**: `canon run` serves bundle +
  handler from one process/origin, `canon build` writes both into `build/`. A
  **workspace** is a dir whose immediate subdirs include packages. **External
  imports** = the `wit/` dir; **dependencies** = `src/<name>@<ver>` entries written by `canon add` — a directory in place (a bundled `<ns>/<name>` at the toolchain's version) or a pin, a one-line file holding `<git-url>` fetched at its `v<ver>` tag (`src/deps.rs`); the entry's name is the lockfile, and a package's own pins come with it. A dependency's `wit/` installs into its own `bindgen/` (`src/install.rs`), so it imports its bindings as in its own repository. The
  **project root** is the nearest ancestor with a structural marker (`src/` with
  `.can` files, `wit/`, `bindgen/`) — `src/install.rs`. Each
  command writes the bindings of `bindgen/` that differ from what `wit/` gives (committed for
  `canon`, gitignored for user projects).
- `build.rs` walks `packages/` at build time into a bundled-package registry; drop
  a file under `packages/<ns>/<pkg>/` and the next `cargo build` picks it up.
- Examples must compile and run after changes — `just examples` to verify.

## Code style

- Rust follows `rustfmt` (`just fmt`); keep `clippy` clean (`just clippy`).
- `canon-window` (`window/`) depends on `tao` and `wry` only; nothing else
  may use them.
- Dependencies are limited to the Bytecode Alliance wasm toolchain
  (`wit-parser`, `wit-component`), the embedded
  runtime (`wasmtime`, `wasmtime-wasi`, `wasmtime-wasi-http`, `tokio`), and the
  hyper HTTP stack for `canon run --addr`. Don't add dependencies outside that
  orbit.

## Canon language quick reference

```
Bool = False | True                            a choice between cases
Percent = Int where 0 <= Percent <= 100        a condition every Percent meets
User = Birthday & Username                     parts

Age = Int                                      a passage by cases
Age -> Group | TooYoung
  Group = "adult" when Age >= 18
  Group = "teen" when 13 <= Age <= 17
  TooYoung when Age < 13

Run -> Nothing | Text ! Clock & Output         the entry, and what it touches
  ! new Output = old Output then "it is {Now(Unix(Clock))}"

Int(Text) = MalformedInt                       in a `when`: which answer it was
At(List & 1) = Nothing                         in a `when`: it is missing

Todos = (Id -> Todo)                           a table, kept in a place
Todos -> Place
  Place = "todos.json"

Delete("/todos/{Id(Todo)}") -> 204 | 404 | 500 ! Todos
  ! new Todos = old Todos without old Todo     the place after, from the one before

Euros = Int where 1 € = 100                    a unit, one space after its number
10 $        20 kg        90 %        2 s       measures, never mixed

1 then 2 then 3        List()                  lists
Doubled(List)                                  the Doubled of each element
Filtered(Todos & Done(Todo) = False)           the items that answer yes
"{Name} is {Age + 1}"  {"age":Age}  <b>{Name}</b>  holes in texts, JSON and HTML

List(T) -> Mirrored(T)                         laws that leave something to find
  Mirrored(List 1 then List 2) = Mirrored(List 2) then Mirrored(List 1)
  Mirrored(List()) = List()
  Mirrored(List(T)) = List(T)

Shout("hi") = "hi!"                            an example, in a *_test.can
```

- The words on the right are notes for this page: the language has no comments.
- See the language spec under `docs/src/spec/` for the complete specification.
