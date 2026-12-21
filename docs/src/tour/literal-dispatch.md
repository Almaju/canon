# Dispatch on Literals

Strings and integers dispatch by equality. Literal arms can never cover
every value, so the last arm is a **mandatory catch-all** naming the
scrutinee's type — the compiler will not let you forget the default.

This one construct is Canon's route table, its switch statement, and
its parser. An HTTP handler is a `Route => Body` arrow with the URL
path piped into arms exactly like these; nothing registers a route,
because the dispatch *is* the routing table.

```canon,run
Body = String

Route = String

Route => Body {
    Route -> (
        * "/notes" { Body("every note") }
        * "/notes/1" { Body("the first note") }
        * String { Body("not found") }
    )
}

Stdout => Run {
    Route("/notes/1")
        -> Body
        -> Print(Stdout)
    Route("/nope")
        -> Body
        -> Print(Stdout)
    Ok()
}
```

The catch-all names the value it receives: inside `* Int { … }`, `Int`
is the scrutinee — whatever was piped into the dispatch — not an `Int`
from around it. Dispatch on a computed value (`Number -> Remainder(15)`)
and the arm sees the remainder. A value the arm still needs from
outside keeps a name of its own, a newtype:

```canon,run
Fizz = String

Number = Int

Number => Fizz {
    Number -> Remainder(15) -> (
        * 0 { "FizzBuzz" }
        * Int { Number -> String }
    )
}

Stdout => Run {
    Number(30)
        -> Fizz
        -> Print(Stdout)
    Number(31)
        -> Fizz
        -> Print(Stdout)
    Ok()
}
```
