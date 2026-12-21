Required<T> = T

<T>(Option<T> * String) => Result<Required<T>, String> {
    Observe None + Some<T> = Option
    None = String -> Err
    Some<T> = T -> Required -> Ok
}
