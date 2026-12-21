# Hello, Canon

Nothing here is called `main`. The compiler reads the signature —
`Stdout => Run` — and *that shape is the entry point*, the same way
`Request => Response` is an HTTP service.

`Run` is what the arrow returns, named after the `run` export of WASI's
command world. `Stdout` is what it receives: the capability to write to
standard output, which no other declaration can make up — a function
that prints takes it as an input. `"hello, world"` is sugar for
`String("hello, world")`, and `->` pipes it into `Print(Stdout)`.

There is no import line either: `Print` and `Run` belong to the
standard library, whose names are in scope everywhere.

Press **run**. The Canon compiler is a WebAssembly module inside this
tab, so your program is compiled to a component and executed here —
nothing is sent to a server. Then change the message and run it again.

```canon,run
Stdout => Run {
    "hello, world" -> Print(Stdout)
    Ok()
}
```
