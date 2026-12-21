Eq = Bool

<T, E>(List<E> * Result<T, E>) => Eq {
    Observe Err<E> + Ok<T> = Result
    Err<E> = List -> Eq(List(E))
    Ok<T> = False()
}

<T>(List<T>^2) => Eq {
    Observe False + True = List.1 -> Length -> Eq(List.2 -> Length)
    Observe False + True = List.1 -> Length -> Eq(0)
    Observe False + True = List.1 -> First -> Eq(List.2 -> First)
    False _ _ = False()
    True False False = False()
    True False True = List.1 -> Skip(1) -> Eq(List.2 -> Skip(1))
    True True _ = True()
}

<T, E>(Option<T> * Result<T, E>) => Eq {
    Observe Err<E> + Ok<T> = Result
    Err<E> = False()
    Ok<T> = Option -> Eq(T -> Some)
}

<T>(Option<T>^2) => Eq {
    Observe None + Some<T> = Option.1
    Observe None + Some<T> = Option.2
    Observe Err<String> + Ok<Required<T>> = Option.2 -> Required("")
    None None _ = True()
    None Some<T> _ = False()
    Some<T> _ Err<String> = False()
    Some<T> _ Ok<Required<T>> = Required -> Eq(T)
}

<T, E>(Result<T, E>^2) => Eq {
    Observe Err<E> + Ok<T> = Result.1
    Err<E> = Result.2 -> Eq(List(E))
    Ok<T> = Result.2 -> Eq(T -> Some)
}
