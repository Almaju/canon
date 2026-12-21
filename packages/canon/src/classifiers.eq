Blank = Bool

IsDigit = Bool

IsExpMarker = Bool

IsHex = Bool

IsIntDigit = Bool

IsSign = Bool

IsWs = Bool

Int => Blank {
    True = 9 + 10 + 13 + 32
}

Int => IsDigit {
    True = 48..57
}

Int => IsExpMarker {
    True = 69 + 101
}

Int => IsHex {
    True = 48..57 + 65..70 + 97..102
}

Int => IsIntDigit {
    True = 48..57
}

Int => IsSign {
    True = 43 + 45
}

Int => IsWs {
    True = 9 + 10 + 13 + 32
}
