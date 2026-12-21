# Hello, Canon

Nothing here is called `main`. The compiler reads the signature —
`Unit => Run` — and *that shape is the entry point*, the same way
`Request => Response` is an HTTP service.

`Unit` is the name of "no input". `Run` is what the arrow returns,
named after the `run` export of WASI's command world. `"hello, world"` is sugar for `String("hello, world")`, and
`->` pipes it into `Print`.

There is no import line either: `Print` and `Run` belong to the
standard library, whose names are in scope everywhere.

Press **run**. The Canon compiler is a WebAssembly module inside this
tab, so your program is compiled to a component and executed here —
nothing is sent to a server. Then change the message and run it again.

```canon,run
Unit => Run {
    "hello, world" -> Print
    Ok()
}
```
