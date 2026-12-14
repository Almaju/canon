# Packages

The prelude — the bundled `canon` package the [Standard
Library](./stdlib.md) page describes — is what every program sees by
name. Everything else is a package: vendored under `deps/` by
[`canon add`](../getting-started/building-and-running.md#add-a-dependency),
reached by name like anything else once it is there, and invisible
until then. Packages are pure Canon over the prelude and independent
of one another; `canon add` alone lists the ones that ship with the
toolchain. This page is the prose for each; the generated [API
reference](api/index.html) is the declaration surface of every one,
with the package's tests as the examples on each type's page.

---

## `canon/ansi` — terminal styling

```sh
canon add canon/ansi
```

```canon
Styled <- ansi

Unit => Program {
    "ok"
        -> Styled(Green())
        -> Print
    "careful"
        -> Styled(Yellow())
        -> Styled(Bold())
        -> Print
    Ok()
}
```

`Style` is the union of the eight colors (`Black` … `White`) and the
attributes `Bold`, `Dim`, `Italic`, `Underline`; `text -> Styled(style)`
wraps the text in the SGR escape sequence and its reset. Styles
compose by nesting, as above.

## `canon/anthropic` — Claude

```sh
canon add canon/anthropic
```

```canon
Claude <- anthropic
Prompt <- anthropic
Reply <- anthropic

Unit => Program {
    Claude("claude-opus-5-5")
        -> Reply(Prompt("Write a haiku about WebAssembly"))?
        -> Print
    Ok()
}
```

`Claude(model) -> Reply(Prompt(text))?` sends one user message to the
[Messages API](https://platform.claude.com/docs/en/api/messages) with
the key in `ANTHROPIC_API_KEY`, and answers with the text of the reply,
every text block joined. An unset key, a failed request (the
`HttpError` text, `HTTP 401: …` with the API's error body) and a
refused answer are errors.

## `canon/encoding` — Base64 and hex

```sh
canon add canon/encoding
```

```canon
Base64 <- encoding
Base64Decoded <- encoding
Base64Encoded <- encoding
HexEncoded <- encoding

Unit => Program {
    Base64Encoded("Canon") -> Print
    Base64("Q2Fub24=")
        -> Base64Decoded?
        -> Print
    HexEncoded("Canon") -> Print
    Ok()
}
```

`Base64Encoded` / `HexEncoded` encode a string's bytes — RFC 4648
base64 with padding, lowercase hex octets — in pure Canon. Decoding is
the validating direction: tag the received text (`Base64(s)` /
`Hex(s)`) and pipe `-> Base64Decoded?` / `-> HexDecoded?`; bad length,
characters outside the alphabet, or padding before the end are the
module's `MalformedBase64` / `MalformedHex` error. Uppercase hex
digits decode fine; encoding always emits lowercase.

## `canon/github` — GitHub

```sh
canon add canon/github
```

```canon
Comment <- github
Description <- github
Issue <- github
Issues <- github
Repository <- github
Title <- github

Unit => Program {
    Repository("acme/app")
        -> Issue(
            Description("`canon run` stops on an empty file")
            * Title("Crash on an empty file")
        )?
        -> Comment(Description("Looking into it"))?
    Repository("acme/app")
        -> Issues?
        -> Mapped((Issue) => String { Issue.Title })
        -> Length
        -> String
        -> Print
    Ok()
}
```

A client for GitHub's REST API, written in Canon over the prelude's
HTTP client and JSON reading. It signs in with the token in
`GITHUB_TOKEN`. `Repository("owner/name") -> Issues?` lists the open
issues, `-> Issue(Description(..) * Title(..))?` opens one, and
`issue -> Comment(Description(..))?` comments on it. An `Issue` carries
its `Title`, its `State` (`Closed` or `Open`), its `Link` on github.com
and its API `Endpoint`; a `Comment` its `Description` and `Link`. A
status other than 2xx is the error, with GitHub's message.

## `canon/openai` — OpenAI

```sh
canon add canon/openai
```

```canon
Gpt <- openai
Prompt <- openai
Reply <- openai

Unit => Program {
    Gpt("gpt-6.3-astra")
        -> Reply(Prompt("Write a haiku about WebAssembly"))?
        -> Print
    Ok()
}
```

`Gpt(model) -> Reply(Prompt(text))?` sends the text to the
[Responses API](https://developers.openai.com/api/docs/guides/migrate-to-responses)
with the key in `OPENAI_API_KEY`, and answers with every `output_text`
joined. An unset key, a failed request, a refusal (its text is the
error) and a response that did not complete are errors.

## `canon/postgres` — PostgreSQL

```sh
canon add canon/postgres
```

```canon
Database <- postgres
Parameters <- postgres
Password <- postgres
Postgres <- postgres
Query <- postgres
Rows <- postgres
Sql <- postgres
User <- postgres

Unit => Program {
    Host("localhost")
        -> Postgres(Database("app") * Password("secret") * Port(5432) * User("app"))?
        -> Rows(Sql("select id, title from notes where id > $1") -> Query(List("10") -> Parameters))?
        -> Notes?
        -> Encoded
        -> Print
    Ok()
}

Id = Int

Note = Id * Title

Notes = List<Note>

Title = String
```

A client for the PostgreSQL wire protocol, written in Canon over the
prelude's [TCP sockets](./stdlib.md#tcp-host-port-socket): no driver,
no component. `Host(..) -> Postgres(Database * Password * Port * User)?`
connects and signs in (SCRAM-SHA-256, the server default, or a
cleartext password). `postgres -> Rows(query)?` runs one statement and
answers its rows as a JSON array of objects keyed by column name, so
`-> Notes?` reads them into your own types ([Reading and Writing
JSON](../spec/types.md#reading-and-writing-json)). `$1`, `$2`, … take
`Parameters`, text values in order; `Sql(..) -> Query` alone has none.
Booleans and numbers arrive as JSON booleans and numbers, `json` and
`jsonb` as JSON, NULL as `null`, anything else as a string. The
server's message (`syntax error at or near …`, a failed password) and
a refused connection (`connection-refused`) are the errors; the
connection stays usable after a failed statement. No TLS yet.

## `canon/redis` — Redis

```sh
canon add canon/redis
```

```canon
Assignment <- redis
Expiration <- redis
Found <- redis
Key <- redis
Lookup <- redis
Missing <- redis
Password <- redis
Redis <- redis
Text <- redis
TimeToLive <- redis

Unit => Program {
    Host("localhost")
        -> Redis(Port(6379))?
        -> Password("secret")?
        -> Assignment(Key("greeting") * Text("bonjour"))?
        -> Expiration(Key("greeting") * TimeToLive(60))?
        -> Lookup(Key("greeting"))? -> (
        * Found => Unit { Found -> Print }
        * Missing => Unit { "nothing yet" -> Print }
    )
    Ok()
}
```

A client for Redis's RESP protocol, written in Canon over the
prelude's [TCP sockets](./stdlib.md#tcp-host-port-socket).
`Host(..) -> Redis(Port(..))?` connects; `-> Password(..)?` signs in
(`AUTH`). Each command that changes the store is a message piped into
the connection, which comes back for the next one: `Assignment` sets a
key (`SET`), `Deletion` removes it (`DEL`), `Expiration` gives it a
`TimeToLive` in seconds (`EXPIRE`). `Lookup` reads a key (`GET`) as
`Found` or `Missing`; `Incremented` adds one to a counter (`INCR`) and
answers its new value. Any other command goes through
`-> Reply(Command(List("LRANGE" * "queue" * "0" * "-1")))?`, whose
answer is a `Reply`: `Array`, `Bulk`, `Integer`, `Nil` or `Simple`.
`Key` is also the prelude's map key, so a file names the one it means
with `Key <- redis`; without it the checker reports the ambiguity. An
error reply (`WRONGTYPE …`, `WRONGPASS …`) and a refused connection
(`connection-refused`) are the errors. No TLS yet.

## `canon/slack` — Slack

```sh
canon add canon/slack
```

```canon
Channel <- slack
Posted <- slack
Text <- slack

Unit => Program {
    Channel("C0123456789") -> Posted(Text("Deployment done"))?
    Ok()
}
```

A client for Slack's Web API, written in Canon over the prelude's HTTP
client and JSON reading. It signs in with the bot token in
`SLACK_TOKEN`. `Channel(..) -> Posted(Text(..))?` posts a message
(`chat.postMessage`) and answers the `Posted` message's `Channel` and
`Timestamp`, Slack's id for it. Slack answers a refused call with
`"ok": false`; its error code (`channel_not_found`, `not_in_channel`,
…) is the error.

## `canon/stripe` — Stripe payments

```sh
canon add canon/stripe
```

```canon
Amount <- stripe
Article <- stripe
Checkout <- stripe
Currency <- stripe
Id <- stripe
NoPaymentRequired <- stripe
Paid <- stripe
Success <- stripe
Unpaid <- stripe

Unit => Program {
    Article("Blue T-shirt")
        -> Checkout(Amount(2000) * Currency("eur") * Success("https://shop.example/thanks"))?
    Id("cs_test_a1b2c3") -> Checkout -> (
        * Err<String> => Unit { String -> Print }
        * Ok<Checkout> => Unit {
            Checkout.PaymentStatus -> (
                * NoPaymentRequired { "free" -> Print }
                * Paid { "paid" -> Print }
                * Unpaid { "not paid yet" -> Print }
            )
        }
    )
    Ok()
}
```

A client for Stripe Checkout, written in Canon over the prelude's HTTP
client and JSON reading; it form-encodes its requests itself. It signs
in with the secret key in `STRIPE_SECRET_KEY`.
`Article(..) -> Checkout(Amount(..) * Currency(..) * Success(..))?`
opens a payment page for one article (`Amount` in the currency's
smallest unit, cents for `"eur"`), and `Success` is where Stripe sends
the buyer once paid. `Id(..) -> Checkout?` reads a session back. A
`Checkout` carries its `Id`, its `Link` (the page to send the buyer to,
`None` once the session is over) and its `PaymentStatus`:
`NoPaymentRequired`, `Paid` or `Unpaid`. A status other than 2xx is the
error, with Stripe's message.

## `canon/prng` — seeded pseudo-random numbers

```sh
canon add canon/prng
```

```canon
Below <- prng
Bound <- prng
Next <- prng
Seed <- prng

Unit => Program {
    Seed("any text")
        -> Next
        -> Below(Bound(6))
        -> Sum(1)
        -> Print
    Ok()
}
```

Randomness without a host: the prelude's `Random()` draws from
`wasi:random`, which the browser and the HTTP handler world cannot
import, and a game or a test wants a reply it can replay. `Seed` is
an `Int`; `String -> Seed` hashes text into one, `seed -> Next` is
the next state of a linear congruential generator (31-bit, so the
arithmetic never overflows), and `seed -> Below(Bound(n))` reads a
number in `0 … n-1` from its high bits. The same seed always gives
the same sequence — `examples/tic-tac-toe` seeds the computer's move
from the board itself.

## `canon/sandbox` — running other components

```sh
canon add canon/sandbox
```

```text
Base64 <- sandbox.canon.sandbox.command
Compiled <- sandbox.canon.sandbox.command
Ran <- sandbox.canon.sandbox.command

Unit => Program {
    File("rule.b64")
        -> Read?
        -> String
        -> Base64
        -> Compiled?
        -> Ran(List("rule" * "src/main.py")) -> (
        * Err<String> => Unit { String -> Print }
        * Ok<Ran> => Unit { Ran.Output.Stdout -> Print }
    )
    Ok()
}
```

`Base64(text) -> Compiled?` compiles a `wasi:cli` command component —
WASI 0.3 or 0.2 — once; `compiled -> Ran(args)?` runs it as often as
the program likes, each run a fresh instance whose `Output` is its
`ExitCode` and its `Stdout`. A run has nothing of the host: no files,
network or environment, only the arguments given (as `get-arguments`
returns them). Its limits are fixed: 256 MiB of memory, 4 MiB of
output, five seconds, a 64 MiB stack. A trap, the time running out or
too much output is the run's `Err`, never the caller's; text that is not
a component is `Compiled`'s. WASI 0.2 carries no exit code but success
or failure, so a 0.2 command exits 0 or 1.

The package is its WIT alone, `canon:sandbox/command`, and `canon run`
serves it — the one interface the runtime provides beyond WASI, since a
WebAssembly engine cannot run inside WebAssembly. A stock `wasmtime run`
does not know it, so a program built on it runs under `canon run`.

## `canon/router` — HTTP request routing

```sh
canon add canon/router
```

```canon
JsonResponse <- router
Location <- router
NotFound <- router
Redirect <- router
Segments <- router

Request => Response {
    Request.path() -> (
        * None { NotFound() }
        * Some<String> {
            String -> Segments -> First -> (
                * None { Location("/notes") -> Redirect }
                * Some<String> {
                    String -> (
                        * "notes" { {"notes":[]} -> JsonResponse }
                        * String { NotFound() }
                    )
                }
            )
        }
    )
}
```

Pure Canon over the prelude's handler surface. Reading the request
target: `-> Segments` is the path's segments as a `List<String>` (the
query dropped, empty segments skipped), so a route is dispatch on
`First` and its parameters are `At(2)`, `At(3)`, …; `-> Query` is the
text after `?`, and `query -> Param(Key("id"))` looks a parameter up
(`Option<Param>`, no percent-decoding). Building the response:
`HtmlResponse`, `JsonResponse`, and `TextResponse` are a 200 with the
matching `content-type`; `Status(422) -> TextResponse("…")` picks the
status; `NotFound()` is a 404 and `Location("/x") -> Redirect` a 303.
Each is `= Response`, so a helper that computes one is an ordinary
constructor (`RoutePath => Routed`, see `examples/notes-api`).

## `canon/ui` — HTML elements

```sh
canon add canon/ui
```

```canon
A <- ui
Class <- ui
Div <- ui
H2 <- ui
Href <- ui
P <- ui

Card = Html

String => Card {
    H2("Hello")
        -> Joined(String -> Escaped -> P)
        -> Joined(Href("/more") -> A("read more"))
        -> Div
        -> Class("card")
}

Unit => Program {
    Card("a <b>user</b> wrote this") -> Print
    Ok()
}
```

One constructor per element, each `= Html` and named after its tag:
`A`, `Button`, `Code`, `Div`, `Em`, `Form`, `H1`, `H2`, `H3`, `Img`,
`Input`, `Li`, `Ol`, `P`, `Pre`, `Span`, `Strong`, `Table`, `Td`, `Th`,
`Tr`, `Ul`, and `El` / `ElAttr` for any other tag. Content is inserted
as written — pipe user text through the prelude's `Escaped` first; the
attribute newtypes (`Href`, `Src`, `Alt`, `Placeholder`) escape
themselves. `Class` is a message: `-> Class("card")` adds a class to
any element's opening tag. The [web target](./web-target.md#events)'s wiring is built in:
`Button` and `Form` take the `Msg` they send, `Input` takes one to
report its value.

## `canon/markdown` — Markdown to HTML

```sh
canon add canon/markdown
```

`Markdown -> Html` renders a document in pure Canon — the renderer this
site is built with. It has its own page: [Markdown](./markdown-renderer.md).
