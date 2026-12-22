Fork<T> = Left<T> * Right<T> * Tall

Glued<T> = Rope<T>

Grow<T> = T

Item<T> = T

Items<T> = List<Item<T>>

Left<T> = Rope<T>

Linked<T> = Rope<T>

Nil = Unit

Right<T> = Rope<T>

Rope<T> = Fork<T> + Nil + Tip<T>

Tall = Int

Tip<T> = Item<T> * Tall

Rope<T> {
    Fork = Left ++ Right
    Nil = []
    Tip = [Item]
    MaxGap = 1
}

<T>(Rope<T>) => Tall {
    F(Fork) = F(Left) -> Maximum(F(Right)) -> Sum(1)
    F(Nil) = 0
    F(Tip) = 1
}

<T>(Unit) => Rope<T> {
    F = []
}

<T>(Left<T> * Right<T>) => Linked<T> {
    F = Fork(Left * Right)
}

<T>(Left<T> * Right<T>) => Glued<T> {
    F = Left ++ Right
}

<T>(Rope<T>) => Items<T> {
    F(A ++ B) = F(A) ++ F(B)
    F([Item]) = [Item]
}

<T>(Grow<T> * Rope<T>) => Rope<T> {
    F = Rope ++ [Grow]
}
