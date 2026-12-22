LimbDigit = Int

LimbSteps = Int

Limbs = List<Int>

LimbsBelow = Bool

LimbsDivided = LimbDigit * LimbsLeftover

LimbsLeftover = Limbs

LimbsMinus = Limbs

LimbsPlus = Limbs

LimbsShift = Int

LimbsStepped = LimbsDivided

LimbsTimes = Int

Limbs {
    [] = 0
    [Int] ++ Limbs = Int + 1073741824 * Limbs
    Int = 0..1073741823
    LimbsShift = 0..
    LimbsTimes = 0..1073741823
}

Limbs * LimbsMinus => Limbs {
    F = Limbs - LimbsMinus
    LimbsMinus = 0..Limbs
}

Limbs * LimbsPlus => Limbs {
    F = Limbs + LimbsPlus
}

Limbs * LimbsShift => Limbs {
    F = Limbs * 2^LimbsShift
}

Limbs * LimbsTimes => Limbs {
    F = Limbs * LimbsTimes
}

Limbs^2 => LimbsBelow {
    F = Limbs.1 < Limbs.2
}

Int => Limbs {
    F = Int
    Int = 0..
}

LimbSteps * Limbs^2 => LimbsStepped {
    Observe False + True = Limbs.1 -> LimbsBelow(Limbs.2)
    False = LimbSteps -> Sum(1) -> LimbSteps -> LimbsStepped(Limbs.1 -> LimbsMinus(Limbs.2) * Limbs.2)
    True = LimbSteps -> LimbDigit -> LimbsDivided(Limbs.1 -> LimbsLeftover)
}
