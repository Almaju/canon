# Loops Without Loops

Canon has no loop keyword. Iteration is either an operation on a
collection — `List(…)`, `Filter` and `Folded` take a lambda, which is
the same arrow written inline with its full signature (the whole list
vocabulary is on the [Builtins](../reference/builtins.md) page) — or
plain **recursion**.

`Chain` is a union that contains itself, and `Len` is defined by one
equation per case: a `Link` is one longer than the rest of its chain, and
`Stop` has no length. Forget a case and the file is refused; there is no
counter and no exit condition to get wrong. Recursive types are boxed for you, and a
recursion whose last step is the call itself runs in constant stack:
counting down from ten million costs no more stack than from ten.
A constructor that calls itself outside every dispatch arm has no base
case, so it is a checker error — the usual slip is a pipe meant as a
relabel (`… -> Glued -> Escaped` inside `String => Escaped`, with
`Glued = String`), which selects the same constructor again.

The standard library's `Map` and `Set` are recursive unions too, and
their [laws](../reference/laws.md#a-view-of-a-type) say what each
operation does to the list of entries: the compiler finds the recursion.

```canon,run
Chain = Link + Stop

Len = Int

Link = Next

Next = Chain

Chain => Len

Stdout => Run {
    List(1 * 2 * 3)
        -> List((Int) => Int { Int -> Product(2) })
        -> Length
        -> Print(Stdout)
    Stop()
        -> Next
        -> Link
        -> Next
        -> Link
        -> Len
        -> Print(Stdout)
    Ok()
}

Link -> Len = Link.Next -> Len -> Sum(1)
Stop() -> Len = 0
```

A recursion that performs effects is written as a body. Counting from
one to five, the counter is a newtype, the arrow calls itself with the
next value, and dispatch supplies the base case: the comparison's `True`
arm ends it.

```canon,run
Count = Int

Counted = Unit

Count * Stdout => Counted {
    Count -> Gt(5) -> (
        * False {
            Count -> Print(Stdout)
            Count
                -> Sum(1)
                -> Count
                -> Counted(Stdout)
        }
        * True { Unit }
    )
}

Stdout => Run {
    Count(1) -> Counted(Stdout)
    Ok()
}
```
