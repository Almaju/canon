Trimmed = String

String => Trimmed {
    Observe False + True = Position(1) -> TrimmedFrom(String) -> Gt(String -> Length)
    False = String -> Substring(Position(1) -> TrimmedFrom(String) -> From * String -> Length
        -> Position -> TrimmedTo(String) -> To)
    True = ""
}
