# Constructors That Check

A type can replace its default constructor with one that validates. Two
laws say which numbers are a `Percent`, and the compiler writes the
test: `Percent(150)` is `None()`, and every caller is forced to handle
it.

An invalid `Percent` cannot exist anywhere in the program — not because a
rule says so, but because there is no way to make one. This is Canon's
entire encapsulation mechanism: no `private`, no getters, no
constructor conventions to remember. "Parse, don't validate" is not a
slogan here; it is what constructors are.

```canon,run
Percent = Int

Int => Option<Percent>

Stdout => Run {
    Percent(42) -> (
        * None => Unit { "rejected" -> print(Stdout) }
        * Some<Percent> => Unit { Percent -> print(Stdout) }
    )
    Percent(150) -> (
        * None => Unit { "rejected" -> print(Stdout) }
        * Some<Percent> => Unit { Percent -> print(Stdout) }
    )
    Ok()
}

Percent -> ge(0) = True()
Percent -> le(100) = True()
```

A text is stated the same way, by the shapes it may take
([Laws](../reference/laws.md#the-shape-of-a-text)). When the refusal
should say why in your own words, return a `Result` and write the check.
Name the error after **what failed** — `InvalidUrl`, `MalformedJson` —
not after who raised it.

```canon,run
InvalidUrl = String

Url = String

String => Result<Url, InvalidUrl> {
    String -> length -> gt(0) -> (
        * False { String -> InvalidUrl -> Err }
        * True { String -> Ok }
    )
}

Stdout => Run {
    Url("https://canon-lang.org") -> (
        * Err<InvalidUrl> => Unit { "rejected" -> print(Stdout) }
        * Ok<Url> => Unit { Url -> String -> print(Stdout) }
    )
    Url("") -> (
        * Err<InvalidUrl> => Unit { "rejected" -> print(Stdout) }
        * Ok<Url> => Unit { Url -> String -> print(Stdout) }
    )
    Ok()
}
```
