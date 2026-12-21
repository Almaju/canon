Digits = Int

Negated = Int

Pos = Int

Int * Pos * String => Result<Digits, MalformedInt> {
    Observe None + Some<Byte> = String -> ByteAt(Pos)
    Observe False + True = Byte -> IsIntDigit
    None _ = Int -> Ok
    Some<Byte> False = MalformedInt("invalid integer") -> Err
    Some<Byte> True = Int -> Product(10) -> Sum(Byte -> Difference(48)) -> Digits(Pos -> Sum(1)
        -> Pos * String)
}

String => Result<Int, MalformedInt> {
    Observe None + Some<Byte> = String -> ByteAt(1)
    Observe False + True = Byte -> Eq(45)
    None _ = MalformedInt("empty string is not an Int") -> Err
    Some<Byte> False = 0 -> Digits(Pos(1) * String)
    Some<Byte> True = String -> Negated
}

Result => Result<Negated, MalformedInt> {
    Observe Err<MalformedInt> + Ok<Int> = Result
    Err<MalformedInt> = MalformedInt -> Err
    Ok<Int> = 0 -> Difference(Int) -> Ok
}

String => Result<Negated, MalformedInt> {
    Observe False + True = String -> Length -> Eq(1)
    False = 0 -> Digits(Pos(2) * String) -> Negated
    True = MalformedInt("lone minus is not an Int") -> Err
}
