Add<T> = T

Contains = Bool

Item<T> = T

Remove<T> = T

<T>(Unit) => Set<T> {
    F = Absent()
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
