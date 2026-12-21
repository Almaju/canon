Checked = Int

Contains = Bool

EndsWith = Bool

Matches = Bool

Pattern = String

PatternByte = Byte

StartsWith = Bool

String^2 => Contains {
    Observe False + True = Position(1) -> Cut(String.2 -> Separator * String.1) -> Eq(0)
    False = True()
    True = False()
}

String^2 => EndsWith {
    Observe False + True = String.2 -> Length -> Gt(String.1 -> Length)
    False = Checked(0) -> Matches(String.2 -> Pattern * String.1 -> Length -> Difference(String.2
        -> Length) -> Sum(1) -> Position * String.1) -> EndsWith
    True = False()
}

Checked * Pattern * Position * String => Matches {
    Observe None + Some<Byte> = Pattern -> ByteAt(Checked -> Sum(1))
    Observe PatternByte = Byte -> PatternByte
    Observe None + Some<Byte> = String -> ByteAt(Position -> Sum(Checked))
    Observe False + True = Byte -> Eq(PatternByte)
    None _ _ _ = True()
    Some<Byte> PatternByte None _ = False()
    Some<Byte> PatternByte Some<Byte> False = False()
    Some<Byte> PatternByte Some<Byte> True = Checked -> Sum(1) -> Checked -> Matches(Pattern
        * Position * String)
}

String^2 => StartsWith {
    Observe False + True = String.2 -> Length -> Gt(String.1 -> Length)
    False = Checked(0) -> Matches(String.2 -> Pattern * Position(1) * String.1) -> StartsWith
    True = False()
}
