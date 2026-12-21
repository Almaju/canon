LowercasedSpan = Lowercased

UppercasedSpan = Uppercased

From * String * To => LowercasedSpan {
    F(A ++ B) = F(A) ++ F(B)
    F([Byte]) = Byte -> LowercasedByte
}

From * String * To => UppercasedSpan {
    F(A ++ B) = F(A) ++ F(B)
    F([Byte]) = Byte -> UppercasedByte
}
