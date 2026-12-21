Each<T, U> = (T) => U

<T, U>(Each<T, U> * List<T>) => List<U> {
    F(A ++ B) = F(A) ++ F(B)
    F([T]) = [T -> Each]
}
