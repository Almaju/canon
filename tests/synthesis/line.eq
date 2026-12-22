Cell<T> = Init<T> * Last<T>

Drop<T> = T

Init<T> = Line<T>

Last<T> = T

Lasts<T> = List<Last<T>>

Line<T> = Cell<T> + Nil

Push<T> = T

Seen = Bool

Total = Int

Line<T> {
    Cell = Init ++ [Last]
    Nil = []
    Ascending = Last
}

<T>(Unit) => Line<T> {
    F = []
}

<T: Ord>(Line<T> * Push<T>) => Line<T> {
    F(Less ++ Greater) = Less ++ [Push] ++ Greater
    F(Less ++ [Equal] ++ Greater) = Less ++ [Push] ++ Greater
}

<T: Ord>(Drop<T> * Line<T>) => Line<T> {
    F(Less ++ Greater) = Less ++ Greater
    F(Less ++ [Equal] ++ Greater) = Less ++ Greater
}

<T: Ord>(Line<T> * T) => Seen {
    F(Less ++ Greater) = False()
    F(Less ++ [Equal] ++ Greater) = True()
}

<T>(Line<T>) => Lasts<T> {
    F(A ++ B) = F(B) ++ F(A)
    F([Last]) = [Last]
}

<T>(Line<T>) => Total {
    F(A ++ B) = F(A) + F(B)
    F([Last]) = 3
}
