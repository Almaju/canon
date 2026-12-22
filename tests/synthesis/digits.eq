Digits = List<Int>

Less = Bool

Minus = Digits

Plus = Digits

Scaled = Int

Shifted = Int

Times = Digits

Digits {
    [] = 0
    [Int] ++ Digits = Int + 1000 * Digits
    Int = 0..999
    Scaled = 0..999
    Shifted = 0..
}

Digits * Minus => Digits {
    F = Digits - Minus
    Minus = 0..Digits
}

Digits * Plus => Digits {
    F = Digits + Plus
}

Digits * Scaled => Digits {
    F = Digits * Scaled
}

Digits * Shifted => Digits {
    F = Digits * 10^Shifted
}

Digits * Times => Digits {
    F = Digits * Times
}

Digits^2 => Less {
    F = Digits.1 < Digits.2
}

Int => Digits {
    F = Int
    Int = 0..
}
