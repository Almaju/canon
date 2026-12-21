EscapedHtmlByte = String

EscapedHtmlSpan = String

Int => EscapedHtmlByte {
    "&quot;" = 34
    "&amp;" = 38
    "&lt;" = 60
    "&gt;" = 62
    Int -> Byte -> String = _
}

From * String * To => EscapedHtmlSpan {
    F(A ++ B) = F(A) ++ F(B)
    F([Byte]) = Byte -> EscapedHtmlByte
}
