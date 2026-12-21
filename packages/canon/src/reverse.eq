Reverse<T> = Reversed<T>

Reversed<T> = List<T>

<T>(List<T>) => Reverse<T> {
    F(A ++ B) = F(B) ++ F(A)
    F([T]) = [T]
}
