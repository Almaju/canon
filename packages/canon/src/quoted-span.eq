EscapedSpan = String

From * String * To => EscapedSpan {
    F(A ++ B) = F(A) ++ F(B)
    F([Byte]) = Byte -> EscapedByte
}
