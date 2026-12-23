# The Web Target

Canon programs can be browser frontends. A program that defines the
**Elm-architecture triple** compiles to a self-contained wasm core module
plus a tiny generated JS host -- no bundler, no npm, no framework. Combined
with the `wasi:http/service` world for the backend, a fullstack app is two
Canon programs sharing one `src/` tree, compiled and served by one
`canon run` (see [Fullstack packages](#fullstack-packages) below and
`examples/todo-fullstack`).

Canon has no local variables, no mutation, and no capturing closures, so
React's component-local state is unexpressible. The architecture React
approximates, Canon states natively:

```text
Init = Model                     # marker: the initial model

Model => Html { ... }              # view -- a pure render
Unit => Init { ... }               # init -- the whole app state, initially
Model * Msg => Model { ... }       # update -- the model's command, a fold over messages
```

All three are anonymous, type-selected constructors -- no names. `Model`
is any user type, `Msg` the message type (`Msg = String` from
`canon/web`, what the host delivers) -- or a union of your own, see
[Typed messages](#typed-messages). `Init` is a **model-alias marker
newtype** (`Init = Model`): `init` produces the model from nothing and
would otherwise be the model's nullary constructor. `update` is the
model's one command ([Functions § Declaration](../spec/functions.md)),
applied to the current model with each message. `Html` resolves to
`canon/web/Html` automatically.

Detection is **by shape**: the `view` is the sole `Model => Html` whose
receiver is a user type (a primitive receiver marks a stdlib
conversion like `Escaped` instead); from its model, `init` is the
unique nullary constructor whose result aliases the model and `update`
the model's unique command. When the triple is present -- and no CLI or
HTTP entry competes, which the checker rejects as mixed worlds -- the
program is a web app.

## What gets emitted

`canon build` writes a three-file bundle, and the desktop app beside it;
`canon run` opens the app in a window, or serves it to a browser on
`--addr`:

```
<stem>.wasm      # the compiled app -- a plain core module, not a component
canon-web.js     # the JS host, embedded in the compiler binary
index.html       # boots the app into <div id="app">
<stem>           # the desktop app (<stem>.exe on Windows)
canon-window     # the window it opens
```

The **desktop app** is a copy of `canon` named after the package: run, it
shows the bundle beside it in a window -- the operating system's own web
engine (WebKit, WebView2, WebKitGTK) -- and answers the page's requests in
its own process, with no port. Ship the directory. `canon-window` is a
binary of its own so `canon` never needs the GUI libraries; on Linux the
window needs WebKitGTK (`libwebkit2gtk-4.1`), where `--addr` still serves
the app to a browser.

Browsers instantiate core wasm directly, so the web output is **not** a
component; `canon-web.js` plays the role the component wrapper plays for the
CLI and HTTP worlds. The model stays in guest memory between calls -- the
host only holds an opaque `i64`. Messages go in as strings, HTML comes out
as a string; no serialization crosses the boundary. `-> print(Stdout)` maps to
`console.log`.

## Events

The host renders `view`'s HTML and event-delegates these declarative
attributes:

| Attribute | Trigger | Message sent |
|---|---|---|
| `data-msg="X"` | click | `X` |
| `data-msg-form="X:"` | form submit | `X:` + first input's value (then clears it) |
| `data-msg-input="X:"` | input (each keystroke or pick) | `X:` + the control's value; in the persisted log, it replaces the previous message when that one came from the same prefix |
| `data-msg-drag="X:"` | each pointer move while dragging the element (past 3px) | `X:` + `x,y`, where the element now sits in its offset parent, in that parent's pixels; in the persisted log, it replaces the previous message when that one came from the same prefix, and the click that ends the drag is not sent |
| `data-msg-drop="X"` | a `data-msg-drag` drag released over the element or inside it | `X` |
| `data-msg-frame="X"` | every animation frame while the element is in the render | `X` + the frame as JSON, `{"elapsed":16,"held":["ArrowLeft"]}`: milliseconds since the previous frame and the keys held (`KeyboardEvent.code`); not persisted |
| `data-msg-escape="X"` | Escape pressed anywhere; with several in the render, the last one | `X` |
| `data-fetch="URL"` + `data-fetch-msg="X:"` | click | `X:` + the fetched response body -- the host-mediated effect that lets a pure app talk to a backend |
| `<form data-fetch="URL" data-fetch-msg="X:">` | form submit | `X:` + the body answering a POST of the form's fields as `text/plain` (`name=value` lines, the submit button's included; then resets the form) |
| `data-load="URL"` + `data-fetch-msg="X:"` | the URL appears in a render | `X:` + the body of a GET -- no click needed |
| `data-every="MS"` beside a `data-load` | every MS milliseconds while the URL stays in the render | the same `X:` + body, fetched again |
| `data-saved="KEY"` + `data-fetch-msg="X:"` | the key appears in a render | `X:` + the value `localStorage` holds under `KEY` -- nothing when unset |
| `data-save="KEY"` + `data-value="V"` | the pair appears in a render | none: `localStorage` gets `V` under `KEY` |
| `<a href="/p" data-nav="X:">` | click, then boot and Back/Forward | `X:` + the path (`X:/p`), the address changed without a reload |

A `data-load` URL is fetched once per appearance: a render that keeps
the same URL fetches nothing, so the view reloads by changing it
(`/inbox?v=` + a counter the model bumps). Load responses stay out of
the persisted log -- the next boot loads afresh. `data-saved` and
`data-save` follow the same rule: a view that renders the model's
value under `data-save` writes it each time it changes, and the
`browser` package spells both (`Key("theme") -> Saved -> Load(Msg("theme"))`,
`Key("theme") -> Save(Value(…)) -> Load`).

A `data-msg-frame` element is what makes a game: the model advances
by `elapsed` each frame, reading the keys from `held`, and the view
draws it (SVG works as any other markup). With typed messages, the
prefix `frame` delivers each one as a `Frame = Elapsed * Held`, the
update's message (`Model * Frame => Model`) or a variant of its union;
the [`game` package](https://almaju.github.io/canon-packages/#game) declares that type
and `Stage`, an SVG drawing that asks for frames. While the element
is in the render, a held key's default action (the arrows and space
scroll the page) is the game's, and time spent in a hidden tab is not
counted in the next frame.

A `data-nav` link pushes its `href` onto the browser history. On boot
and on Back/Forward the host sends the current path (and query) with
the prefix of the first `data-nav` in the page, so the view follows
the address bar. So a reload or a shared link lands on the app too,
`canon run` answers a navigation (`GET` with `Accept: text/html`)
that no file -- nor, in a fullstack package, the handler -- answers
(`404`) with the app's page. Like the responses, these messages stay out of the persisted
log: the address carries them.

The prelude provides `Escaped` (HTML-escapes user content); the
[`ui` package](./packages.md) provides the
element vocabulary — `Button` (renders `data-msg`, or `data-fetch`
given an `Endpoint`), `Form`, `Input`, `Load` (`data-load`, `-> Every`
for `data-every`), `ElAttr` (arbitrary attributes), and the rest.

There is no virtual DOM: `view` returns the whole page, and the host
compares it with the previous render and changes only the nodes that
differ. A field being typed in stays the same element, so it keeps its
caret, selection and undo history through a render, and a `data-every`
refresh never eats what is being typed. A field shows the value the
view gives it whenever that value changes, so a `data-msg-input` field
that renders the model's text stays in step with it, keystroke by
keystroke. What a page script adds to the page (`canonAfterRender`)
stays until the view changes the element it sits in.

## Typed messages

An update may take a union of your own instead of `Msg`:

```text
Message = Add + Clear + Toggle   # Add = String, Clear = Unit, Toggle = Int

Todos * Message => Todos { Message -> ( * Add { … } * Clear { … } * Toggle { … } ) }
```

The host then delivers each message as JSON, read as a `Message`
([Types § Reading and Writing JSON](../spec/types.md#reading-and-writing-json)):
a `data-msg` is the JSON the view wrote (`Toggle(3) -> Message ->
Encoded`, HTML-escaped), and every other attribute's prefix becomes the
key its value goes under -- `data-msg-form="add"` sends `{"add":"what
was typed"}`, `data-fetch-msg="load"` sends the response body as the
string under `"load"`. JSON that is no `Message` leaves the model as it
was. The loader writes the update the host calls, `Todos * Json =>
Todos`, which reads the `Message` and applies it; declaring that
command yourself takes the JSON as it comes.

An app with one kind of message takes it with no union around it: a
product (`Model * Frame => Model`, `Frame = Elapsed * Held`) is read
from under its snake-case key, `{"frame":{…}}`, as it would be as a
variant.

## Persistence

The host can persist app state to `localStorage` with **no guest-side
capability**. Because `Model` is a pure fold over messages, the host never
serializes the model: it records the **message log** and, on the next load,
replays it through `update` to rebuild the identical model.

`canonWebStart(wasmUrl, root, persistKey)` enables this when `persistKey` is
a non-empty string. It reads the saved log on boot (stdout muted during
replay), appends every subsequent message, and discards the log if a saved
message ever fails to fold -- a stale or corrupt log can't brick the app. The
generated `index.html` keys persistence by the app's stem, so `canon run` /
`canon build` apps persist by default. `examples/todo-fullstack` is the worked
example.

## Fullstack packages

A package whose `src/` declares the web triple in one file and a
`Request => Response` handler in another is a **fullstack package**
([Modules & Packages](../spec/modules.md#no-manifest)). Like the
entries themselves, the entry *files* are anonymous -- discovered by
shape, no reserved filename -- and the shared sibling files are the
contract between the two sides. Each entry still compiles to its own
artifact -- a component exports exactly one world -- but `canon run`
runs both in one process -- in a window, or on one address with
`--addr`:

```sh
canon run examples/todo-fullstack                       # a window
canon run examples/todo-fullstack --addr 127.0.0.1:8080 # a browser
```

The bundle owns `/`, `/index.html`, `/canon-web.js`, and the app's
`.wasm`; every other request dispatches to the server component, and
a navigation it answers `404` gets the app's page.
Frontend and backend share an origin, so a `data-fetch` URL is
relative (`data-fetch="/todos"`) and CORS never comes up. `canon
build` writes the bundle (named after the package), the server's
`.wasm`/`.wit` (named after its entry file) and the desktop app into one
`build/`: the app runs the server in its own process.

## Current limits

- **No extern imports.** The browser host implements only the print stubs.
  Persistence needs no import (it is host-side message replay), and
  fetches go through `data-fetch`/`data-load`, `localStorage` through
  `data-saved`/`data-save`, and the one timer is `data-every`.
