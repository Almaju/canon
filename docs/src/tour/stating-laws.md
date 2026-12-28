# Laws Instead of Steps

The lines under `List(T) -> Mirrored(T)` say what a mirrored list is, and
not how to make one. The compiler finds a program that obeys them.

A type name in a law stands for **any value** of that type, and `List 1`,
`List 2` for two of them. Read the first law aloud: the mirror of two
lists put together is the mirror of the second, then the mirror of the
first. With the mirror of no element and of one, that settles the answer
for every list. Nobody wrote a loop, an index or a recursion.

A name of one letter, `T`, is any type.

```canon,run
List(T) -> Mirrored(T)
  Mirrored(List 1 then List 2) = Mirrored(List 2) then Mirrored(List 1)
  Mirrored(List()) = List()
  Mirrored(List(T)) = List(T)

Mirrored(T) = List(T)

Run -> Nothing ! Output
  ! new Output = old Output then Json(Mirrored(1 then 2 then 3))
```

Exchange `List 1` and `List 2` on the right of the first law and the
program copies the list instead: the law changed, so the program did.
Delete that law and the file is refused, because the two left no longer
say what the answer is.

The whole standard library is written this way, and any package can be.
Some laws leave the compiler something to find, as here. Others give the
answer case by case, as in every step before this one.
[Laws](../reference/laws.md) lists the kinds the compiler reads, and says
what is proved and what is trusted.

A law can be wrong, so keep a test or two beside it.
