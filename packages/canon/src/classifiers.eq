IsHex = Bool

IsIntDigit = Bool

Int => IsHex {
    True = 48..57 + 65..70 + 97..102
}

Int => IsIntDigit {
    True = 48..57
}
