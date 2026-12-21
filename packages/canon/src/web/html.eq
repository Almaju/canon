Escaped = Html

Html = String

String => Escaped {
    Whole = EscapedHtmlSpan
}

Html => Escaped {
    F = Html
}

Int => Escaped {
    F = Int -> String -> Escaped
}
