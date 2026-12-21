EscapedHtmlSpan = String

From * String * To => EscapedHtmlSpan {
    F(A ++ B) = F(A) ++ F(B)
    F([Byte]) = Byte -> EscapedHtmlByte
}
