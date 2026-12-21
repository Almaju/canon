LimbIndex * Limbs => Limb {
    Observe None + Some<Int> = Limbs -> At(LimbIndex)
    None = 0
    Some<Int> = Int
}

Int => Limbs {
    Observe False + True = Int -> Eq(0)
    False = List(Int -> Remainder(LimbBase())) -> Joined(Int -> Quotient(LimbBase()) -> Limbs) -> Limbs
    True = List()
}

Limbs * LimbsAdd => Limbs {
    Observe None + Some<Int> = Limbs -> At(LimbsAdd.LimbIndex)
    Observe None + Some<Int> = LimbsAdd.LimbsPlus -> At(LimbsAdd.LimbIndex)
    None None = LimbsAdd.LimbCarry -> Limbs
    None Some<Int> = List(Int -> Sum(LimbsAdd.LimbCarry) -> Remainder(LimbBase())) -> Joined(Limbs -> LimbsAdd(Int -> Sum(LimbsAdd.LimbCarry) -> Quotient(LimbBase()) -> LimbCarry * LimbsAdd.LimbIndex -> Sum(1) -> LimbIndex * LimbsAdd.LimbsPlus))
    Some<Int> _ = List(Int -> Sum(LimbsAdd.LimbIndex -> Limb(LimbsAdd.LimbsPlus)) -> Sum(LimbsAdd.LimbCarry) -> Remainder(LimbBase())) -> Joined(Limbs -> LimbsAdd(Int -> Sum(LimbsAdd.LimbIndex -> Limb(LimbsAdd.LimbsPlus)) -> Sum(LimbsAdd.LimbCarry) -> Quotient(LimbBase()) -> LimbCarry * LimbsAdd.LimbIndex -> Sum(1) -> LimbIndex * LimbsAdd.LimbsPlus))
}

Limbs * LimbsMultiply => Limbs {
    Observe None + Some<Int> = Limbs -> At(LimbsMultiply.LimbIndex)
    None = LimbsMultiply.LimbCarry -> Limbs
    Some<Int> = List(Int -> Product(LimbsMultiply.LimbFactor) -> Sum(LimbsMultiply.LimbCarry) -> Remainder(LimbBase())) -> Joined(Limbs -> LimbsMultiply(Int -> Product(LimbsMultiply.LimbFactor) -> Sum(LimbsMultiply.LimbCarry) -> Quotient(LimbBase()) -> LimbCarry * LimbsMultiply.LimbFactor * LimbsMultiply.LimbIndex -> Sum(1) -> LimbIndex))
}

Limbs * LimbsReduce => Limbs {
    Observe None + Some<Int> = Limbs -> At(LimbsReduce.LimbIndex)
    Observe False + True = Int -> Difference(LimbsReduce.LimbIndex -> Limb(LimbsReduce.LimbsMinus)) -> Difference(LimbsReduce.LimbBorrow) -> Lt(0)
    None _ = List()
    Some<Int> False = List(Int -> Difference(LimbsReduce.LimbIndex -> Limb(LimbsReduce.LimbsMinus)) -> Difference(LimbsReduce.LimbBorrow)) -> Joined(Limbs -> LimbsReduce(LimbBorrow(0) * LimbsReduce.LimbIndex -> Sum(1) -> LimbIndex * LimbsReduce.LimbsMinus))
    Some<Int> True = List(Int -> Difference(LimbsReduce.LimbIndex -> Limb(LimbsReduce.LimbsMinus)) -> Difference(LimbsReduce.LimbBorrow) -> Sum(LimbBase())) -> Joined(Limbs -> LimbsReduce(LimbBorrow(1) * LimbsReduce.LimbIndex -> Sum(1) -> LimbIndex * LimbsReduce.LimbsMinus))
}

Limbs * LimbsShift => Limbs {
    Observe False + True = LimbsShift -> Eq(0)
    Observe False + True = LimbsShift -> Lt(30)
    False False = List(0) -> Joined(Limbs) -> Limbs -> LimbsShift(LimbsShift -> Difference(30))
    False True = Limbs -> LimbsTimes(2) -> LimbsShift(LimbsShift -> Difference(1))
    True _ = Limbs
}

LimbIndex * LimbsBelow * Limbs^2 => LimbsBelowFrom {
    Observe None + Some<Int> = Limbs.1 -> At(LimbIndex)
    Observe None + Some<Int> = Limbs.2 -> At(LimbIndex)
    Observe False + True = Int -> Eq(0)
    Observe False + True = Int -> Eq(LimbIndex -> Limb(Limbs.2))
    None None _ _ = LimbsBelow
    None Some<Int> False _ = True()
    None Some<Int> True _ = LimbIndex -> Sum(1) -> LimbIndex -> LimbsBelowFrom(LimbsBelow * Limbs.1 * Limbs.2)
    Some<Int> _ _ False = LimbIndex -> Sum(1) -> LimbIndex -> LimbsBelowFrom(Int -> Lt(LimbIndex -> Limb(Limbs.2)) -> LimbsBelow * Limbs.1 * Limbs.2)
    Some<Int> _ _ True = LimbIndex -> Sum(1) -> LimbIndex -> LimbsBelowFrom(LimbsBelow * Limbs.1 * Limbs.2)
}

LimbSteps * Limbs^2 => LimbsStepped {
    Observe False + True = Limbs.1 -> LimbsBelow(Limbs.2)
    False = LimbSteps -> Sum(1) -> LimbSteps -> LimbsStepped(Limbs.1 -> LimbsMinus(Limbs.2) * Limbs.2)
    True = LimbSteps -> LimbDigit -> LimbsDivided(Limbs.1 -> LimbsLeftover)
}
