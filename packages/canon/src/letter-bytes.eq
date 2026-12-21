LowercasedByte = String

UppercasedByte = String

Int => LowercasedByte {
    Int -> Sum(32) -> Byte -> String = 65..90
    Int -> Byte -> String = _
}

Int => UppercasedByte {
    Int -> Difference(32) -> Byte -> String = 97..122
    Int -> Byte -> String = _
}
