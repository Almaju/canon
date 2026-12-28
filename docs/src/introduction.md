# The Canon Programming Language

Canon is a small, radically opinionated language that compiles straight
to **WebAssembly**. You write what is **true**, one line at a time. A file
says what things are, what goes from one to another, and what is true of
the result. There is no `if`, no loop, no local variable, no function to
name and no comment. The compiler finds the program that obeys, or refuses
the file.

A complete HTTP service:

```canon
Request -> Response
  Response = Response(Body = "hello from canon" & Headers() & Status = 200)
```

```sh
$ canon run service.can
HTTP handler detected: serving on http://127.0.0.1:8080

$ curl localhost:8080
hello from canon
```

No framework, no router registration, no port wiring, no `main`. The
compiler sees something that answers a `Request` with a `Response`, so the
program *is* an HTTP service: a standard `wasi:http/service` component any
compliant host can serve.

Canon also compiles to the browser — which is why the next program has
a **run** button. Press it.

```canon,run
Fee = Int
Order = Total & Weight

Order -> Fee | TooHeavy
  Fee = 0 when Total(Order) >= 100 & Weight(Order) <= 30
  Fee = 10 when Total(Order) < 100 & Weight(Order) <= 30
  TooHeavy = "{Weight(Order)} kg is too heavy" when Weight(Order) > 30

Run -> Nothing | Text ! Output
  ! new Output = old Output then Fee(Order(Total = 80 & Weight = 3))

TooHeavy = Text
Total = Int
Weight = Int
```

`Order -> Fee | TooHeavy` has no name, because its two types say what it
does: it gives the fee of an order, or refuses it. Every order must have
exactly one answer. Change `<= 30` to `<= 20` in the second law and the file
is refused, with the orders nobody answers:

```text
no answer when `Total(Order) <= 99 & 21 <= Weight(Order) <= 30`
```

Read any line alone and it is still true.

The next one mirrors a list. The three lines under the header say what a
mirrored list is, for every list, and the compiler finds the rest.

```canon,run
List(T) -> Mirrored(T)
  Mirrored(List 1 then List 2) = Mirrored(List 2) then Mirrored(List 1)
  Mirrored(List()) = List()
  Mirrored(List(T)) = List(T)

Mirrored(T) = List(T)

Run -> Nothing ! Output
  ! new Output = old Output then Json(Mirrored(1 then 2 then 3))
```

The whole standard library is written this way. [Laws](./reference/laws.md)
says what the compiler can find, and what it only takes your word for.

Five commitments explain nearly every design decision — one way to do
everything, a name is a type, a line is true alone, a header says
everything that can happen, and the artifact is a standard. [The
Philosophy](./philosophy.md) takes each in turn.

Seventeen steps of the [Tour](./tour/hello.md) teach the rest, each one
running in this tab.

## Status

Canon is an **experimental design exploration**. The compiler exists,
the examples run, and the design is stable enough to write about, but
every detail is subject to change. The reference implementation lives in
the same repository as this book.

## On Authorship and AI

The language is human work. Its philosophy, type algebra, ordering
discipline, types-first naming, and capabilities model are the
author's own ideas — not AI-generated. AI was used, under supervision, as
an implementation aid for the *compiler*: a tool for turning
already-decided designs into Rust. Every design decision was made,
reviewed, and owned by a human. The core is handmade; the AI helped build
it, not conceive it.
