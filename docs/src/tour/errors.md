# Failure Is a Value

Failure and absence are different things, so they are different types:
`Result<T, E>` means the operation *failed* with an `E`, `Option<T>`
means the thing was *not there*. That split is how Canon does without
`null` and without exceptions.

Postfix `?` is a dispatch the types decide: the variant the enclosing
arrow's return type can receive leaves through it, and the one it
can't continues with its payload. Every failure that can happen is
visible as a `?` at the exact call that can fail.

To *handle* a failure instead of propagating it, dispatch — `Result`
and `Option` are ordinary unions. The entry is honest about failure
too: `Run = Result<Unit, String>`, so a body ends `Ok()`, an
`Err` it ends on (or a `?` lets out) writes its message to stderr and exits 1.

```canon,run
Stdout => Run {
    Int("42")?
        -> Sum(8)
        -> Print(Stdout)
    Int("4x") -> (
        * Err<MalformedInt> => Unit { `not a number: {MalformedInt}` -> Print(Stdout) }
        * Ok<Int> => Unit { Int -> Print(Stdout) }
    )
    Ok()
}
```

Absence becomes failure where the program says what was missing.
`Required("why")` turns an `Option<T>` into a `Result<Required<T>,
String>`: `None` is `Err("why")`, `Some` is `Ok`. A `?` behind it
then lets the message out of a `Run` or a test:

```canon,run
Stdout => Run {
    List(7)
        -> At(1)
        -> Required("empty list")?
        -> Print(Stdout)
    List(7)
        -> At(2)
        -> Required("no second element")?
        -> Print(Stdout)
    Ok()
}
```
