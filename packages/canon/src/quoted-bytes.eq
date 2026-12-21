EscapedByte = String

EscapedMeaning = String

HexVal = Int

Int => EscapedByte {
    "\\b" = 8
    "\\t" = 9
    "\\n" = 10
    "\\f" = 12
    "\\r" = 13
    "\\\"" = 34
    "\\\\" = 92
    `\\u00{Int -> Quotient(16) -> HexDigit}{Int -> Remainder(16) -> HexDigit}` = ..7 + 11 + 14..31
    Int -> Byte -> String = _
}

Int => EscapedMeaning {
    "\"" = 34
    "/" = 47
    "\\" = 92
    "\u0008" = 98
    "\u000C" = 102
    "\n" = 110
    "\r" = 114
    "\t" = 116
    "" = _
}

Int => HexVal {
    Int -> Difference(48) = ..57
    Int -> Difference(55) = 58..70
    Int -> Difference(87) = _
}
