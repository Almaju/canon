# notes-api

A small JSON API served as a standard **`wasi:http/service`
component** — the flagship example for what a Canon HTTP program looks
like today.

```sh
canon run examples/notes-api                      # serves on 127.0.0.1:8080
canon run examples/notes-api --addr 127.0.0.1:9000
```

```sh
$ curl localhost:8080/notes
[{"id":1,"title":"ship canon v1"},{"id":2,"title":"write the docs"}]

$ curl localhost:8080/notes/1
{"id":1,"title":"ship canon v1"}

$ curl -i localhost:8080/other
HTTP/1.1 404 Not Found
not found

$ curl -i localhost:8080/
HTTP/1.1 303 See Other
location: /notes
```

## What it demonstrates

- **The entry**: `Request -> Response` makes the program a service — no
  `main`, no server boilerplate, no port wiring.
- **Reading a request**: `Path(Request)` is the path, or `Nothing`, and a law
  says what each gives.
- **Routing is a law per path**: no router DSL — `router`, a dependency
  (`canon add`), turns the path into `Segments`, and a route is a condition
  on the first one, with its parameter at the second. The parameter is read
  by the prelude's `Text -> Int | MalformedInt`, and a bad id is a case like
  another.
- **Making a response**: `JsonResponse`, `NotFound()` and `Redirect` from
  `router` are ordinary passages over the prelude's `Response`, which set the
  status and the content type.
- **Only the entry speaks HTTP**: the routing lives in `RoutePath -> Routed`
  and the note lookup in `Int -> Shown`.

## Compiled shape

`canon build examples/notes-api` produces a component that imports
only `wasi:*` interfaces and exports
`wasi:http/handler@0.3.3#handle` — the same contract any
compliant WASI HTTP host instantiates. `canon run` hosts it on the
embedded wasmtime.
