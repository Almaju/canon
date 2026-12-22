Filter<T> = (T) => Bool

<T>(Filter<T> * List<T>) => List<T> {
    F(A ++ B) = F(A) ++ F(B)
    F([T]) = [T | T -> Filter]
}
