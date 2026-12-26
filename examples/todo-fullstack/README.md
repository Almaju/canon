# todo-fullstack

A browser frontend and an HTTP backend, sharing one set of types and
rendering code, served by one command. This is the flagship fullstack
example: no bundler, no npm, no serialization framework; the shared
`.can` files *are* the contract.

```sh
canon run examples/todo-fullstack
```

A window opens (`--addr 127.0.0.1:8080` serves it to a browser instead):
add todos through the form, toggle and
remove them, clear the completed ones, filter them with **All · Active · Done**
(the address follows: `/`, `/actives`, `/faites`, Back and Forward
included, with no reload), then press **“Load todos from
the server”** — the button fetches `/todos` from the Canon backend *on
the same origin* and the frontend decodes it with the same shared code
that produced it. The list persists across reloads via `localStorage`,
with no `localStorage` import in the guest.

The directory is a **fullstack package** by shape: `src/web.can`
declares a page and `src/server.can` a
`Request -> Response` — the names are just descriptive, entry files
are found by their headers. `canon
run` compiles both and runs them in one process — the web bundle
owns `/`, `/index.html`, `/canon-web.js`, and the app's `.wasm`; every
other request dispatches to the server component. `canon build` writes
both artifacts into `build/`, with the desktop app that runs them.

## Layout

| File | Role |
|---|---|
| `src/todos.can` | **Shared.** The `Todos` state, its messages (`Added`, `Clear`, `Delete`, `Toggle`; the last two by position, through `RemovedAt`/`ReplacedAt` from the `lists` package) and the list renderer. Compiled into *both* wasm binaries. |
| `src/message.can` | **Shared.** `Message`, the choice between those and the `Path` the filters route on, which the host delivers as JSON. |
| `src/rendered-item.can` | **Shared.** One todo's `<li>`, with its `Toggle`/`Delete` buttons. |
| `src/load.can` | **Frontend.** The fetched list, read back from JSON into `Todos`. |
| `src/title.can` | **Shared.** The `Title` of a todo. |
| `src/seeded.can` | **Shared.** The seed list the server serves. |
| `src/web.can` | **Frontend entry.** The page: `Model` (the `Shown` filter and the `Todos`), how it is drawn, and what each `Message` makes of it. |
| `src/model.can`, `src/shown.can`, `src/path.can`, `src/kept.can` | **Frontend.** The filter: `Shown` read off the address, and which todos it keeps. |
| `src/server.can` | **Backend entry.** `Request -> Response`: a law per method and path, and `GET /todos` serving the seed list as JSON; the responses (`TextResponse`, `NotFound`) come from the `router` package. |

## What it demonstrates

- **Shared types across the stack**: `Todos` and its operations are
  written once. The backend serves `Todos` as JSON; the frontend's
  `Load` message reads it straight into the model. There is no JSON
  schema, no client codegen — the type file is the protocol.
- **One language, two worlds, one command**: `src/server.can` compiles
  to a standard `wasi:http/service` component; `src/web.can` compiles
  to the browser bundle. The entry-point *shape* selects the world —
  same compiler, same stdlib, no flags — and `canon run` serves both
  on one origin, so there is no CORS to configure.
- **Host-mediated effects**: the frontend is pure; the fetch happens
  in the JS host via the declarative `data-fetch` attribute (a
  relative URL, resolved against the shared origin), and the response
  arrives as an ordinary message through `update`. Persistence is the
  same story: the model is made of its messages alone, so the
  host saves the *message log* to `localStorage` and replays it on
  load — see [The Web Target](../../docs/src/reference/web-target.md).
- **Typed messages**: `Message = Added | Clear | Delete | Load | Path | Toggle`
  travels as JSON (`{"toggle":3}`, `{"path":"/faites"}`, `"clear"`), read and written by
  readers the compiler derives from the types — no text is split by
  hand.
