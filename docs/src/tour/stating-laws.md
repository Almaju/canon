# Laws Instead of Bodies

`mirrored` below is a [function](./messages.md) without a body. The
equations at the end of the file say what a mirrored list is, and the
compiler finds a program that obeys them. A constructor may leave its
body out in the same way.

A type name in an equation stands for **any value** of that type, and
`List.1`, `List.2` for two of them. An equation like that is a **law**.
Read the last one aloud: the mirror of two lists put together is the
mirror of the second, then the mirror of the first. With the mirror of
no element and of one, that settles the answer for every list. Nobody
wrote a loop, an index or a recursion.

`<T>` says that the elements may be of any type.

```canon,run
mirrored<T> = List<T> => List<T>

Stdout => Run {
    List(1 * 2 * 3)
        -> mirrored
        -> Json
        -> print(Stdout)
    Ok()
}

List() -> mirrored = List()
List(T) -> mirrored = List(T)
List.1 -> joined(List.2) -> mirrored = List.2 -> mirrored -> joined(List.1 -> mirrored)
```

Exchange `List.1` and `List.2` on the right of the last law and the
program copies the list instead: the law changed, so the program did.
Delete that law and the file is refused, because the two left no longer
say what the answer is.

The whole standard library is written this way, and any package can be.
Some laws leave the compiler something to find, as here. Others are
definitions, which give the answer case by case. [Laws](../reference/laws.md)
lists the kinds the compiler reads, and says what is proved and what is
trusted.

A law can be wrong, so keep a test or two beside it. And write a body
when no law says it better: an entry, a page of HTML, a sequence of
effects. The next steps show what goes into one.
