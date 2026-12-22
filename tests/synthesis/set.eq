Add<T> = T

Contains = Bool

Present<T> = Item<T> * Remaining<T>

Item<T> = T

Items<T> = List<Item<T>>

Length = Int

Remaining<T> = Set<T>

Remove<T> = T

Set<T> = Absent + Present<T>

Set<T> {
    Absent = []
    Present = [Item] ++ Remaining
    Ascending = Item
}

<T>(Unit) => Set<T> {
    F = []
}

<T>(Set<T> * T) => Contains {
    F(A) = False()
    F(A ++ [Equal] ++ B) = True()
}

<T: Ord>(Add<T> * Set<T>) => Set<T> {
    F(Less ++ Greater) = Less ++ [Add] ++ Greater
    F(Less ++ [Equal] ++ Greater) = Less ++ [Equal] ++ Greater
}

<T>(Remove<T> * Set<T>) => Set<T> {
    F(A) = A
    F(A ++ [Equal] ++ B) = A ++ B
}

<T>(Set<T>) => Items<T> {
    F(A ++ B) = F(A) ++ F(B)
    F([Item]) = [Item]
}

<T>(Set<T>) => Length {
    F(A ++ B) = F(A) + F(B)
    F([Item]) = 1
}
