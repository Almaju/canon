EscapedHtmlByte = Escaped

EscapedHtmlSpan = Escaped

Int => EscapedHtmlByte {
    Html("&quot;") = 34
    Html("&amp;") = 38
    Html("&lt;") = 60
    Html("&gt;") = 62
    Int -> Byte -> String -> Html = _
}

From * String * To => EscapedHtmlSpan {
    F(A ++ B) = F(A) ++ F(B)
    F([]) = Html("")
    F([Byte]) = Byte -> EscapedHtmlByte
}
