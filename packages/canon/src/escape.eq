EscapeChar = EscapeOther + EscapePlain + EscapeUnicode

EscapeOther = Unit

EscapePlain = Unit

EscapeUnicode = Unit

Int => EscapeChar {
    EscapePlain = 34 + 47 + 92 + 98 + 102 + 110 + 114 + 116
    EscapeUnicode = 117
}
