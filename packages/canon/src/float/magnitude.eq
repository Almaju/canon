DecimalEmitted * DecimalGenerate => DecimalEmitted {
    Observe False + True = DecimalGenerate.DecimalStep -> DecimalWithin
    Observe False + True = DecimalGenerate.DecimalStep -> DecimalReaching
    False False = DecimalEmitted -> DecimalEmit(DecimalGenerate.DecimalStep.LimbsDivided.LimbDigit -> DecimalDigit) -> DecimalGenerate(DecimalGenerate.DecimalStep -> DecimalAdvanced -> DecimalTenfold -> DecimalStepped)
    False True = DecimalEmitted -> DecimalEmit(DecimalGenerate.DecimalStep.LimbsDivided.LimbDigit -> Sum(1) -> DecimalDigit)
    True False = DecimalEmitted -> DecimalEmit(DecimalGenerate.DecimalStep.LimbsDivided.LimbDigit -> DecimalDigit)
    True True = DecimalEmitted -> DecimalEmit(DecimalGenerate.DecimalStep -> DecimalRounded)
}

DecimalEmitted * DecimalPlace => DecimalPlaced {
    Observe False + True = DecimalPlace -> Lt(1)
    Observe False + True = DecimalPlace -> Lt(DecimalEmitted.DecimalCount)
    False False = `{DecimalEmitted.DecimalText}{DecimalPlace -> Difference(DecimalEmitted.DecimalCount) -> DecimalZeros}`
    False True = `{DecimalEmitted.DecimalText -> Substring(From(1) * DecimalPlace -> To)}.{DecimalEmitted.DecimalText -> Substring(DecimalPlace -> Sum(1) -> From * DecimalEmitted.DecimalCount -> To)}`
    True _ = `0.{0 -> Difference(DecimalPlace) -> DecimalZeros}{DecimalEmitted.DecimalText}`
}

FloatParts => DecimalPrepared {
    Observe False + True = FloatParts.FloatExponent -> Lt(0)
    Observe False + True = FloatParts -> FloatUnequal
    False False = DecimalPlace(0) -> DecimalState(FloatParts -> DecimalEven * Limbs(1) -> LimbsShift(FloatParts.FloatExponent) -> DecimalLower * Limbs(1) -> LimbsShift(FloatParts.FloatExponent) -> DecimalUpper * FloatParts.FloatMantissa -> Limbs -> LimbsShift(FloatParts.FloatExponent -> Sum(1)) -> DecimalNumerator * Limbs(2) -> DecimalDenominator)
    False True = DecimalPlace(0) -> DecimalState(FloatParts -> DecimalEven * Limbs(1) -> LimbsShift(FloatParts.FloatExponent) -> DecimalLower * Limbs(1) -> LimbsShift(FloatParts.FloatExponent -> Sum(1)) -> DecimalUpper * FloatParts.FloatMantissa -> Limbs -> LimbsShift(FloatParts.FloatExponent -> Sum(2)) -> DecimalNumerator * Limbs(4) -> DecimalDenominator)
    True False = Limbs(1) -> LimbsShift(1 -> Difference(FloatParts.FloatExponent)) -> DecimalDenominator -> DecimalState(DecimalPlace(0) * FloatParts -> DecimalEven * FloatParts.FloatMantissa -> Limbs -> LimbsShift(1) -> DecimalNumerator * Limbs(1) -> DecimalLower * Limbs(1) -> DecimalUpper)
    True True = Limbs(1) -> LimbsShift(2 -> Difference(FloatParts.FloatExponent)) -> DecimalDenominator -> DecimalState(DecimalPlace(0) * FloatParts -> DecimalEven * FloatParts.FloatMantissa -> Limbs -> LimbsShift(2) -> DecimalNumerator * Limbs(1) -> DecimalLower * Limbs(2) -> DecimalUpper)
}

DecimalState => DecimalReaching {
    Observe False + True = DecimalState.DecimalEven
    Observe False + True = DecimalState.DecimalNumerator -> LimbsPlus(DecimalState.DecimalUpper) -> LimbsBelow(DecimalState.DecimalDenominator)
    False _ = DecimalState.DecimalDenominator -> LimbsBelow(DecimalState.DecimalNumerator -> LimbsPlus(DecimalState.DecimalUpper))
    True False = True()
    True True = False()
}

DecimalStep => DecimalReaching {
    Observe False + True = DecimalStep.DecimalState.DecimalEven
    Observe False + True = DecimalStep.LimbsDivided.LimbsLeftover -> LimbsPlus(DecimalStep.DecimalState.DecimalUpper) -> LimbsBelow(DecimalStep.DecimalState.DecimalDenominator)
    False _ = DecimalStep.DecimalState.DecimalDenominator -> LimbsBelow(DecimalStep.LimbsDivided.LimbsLeftover -> LimbsPlus(DecimalStep.DecimalState.DecimalUpper))
    True False = True()
    True True = False()
}

DecimalStep => DecimalRounded {
    Observe False + True = DecimalStep.LimbsDivided.LimbsLeftover -> LimbsShift(1) -> LimbsBelow(DecimalStep.DecimalState.DecimalDenominator)
    False = DecimalStep.LimbsDivided.LimbDigit -> Sum(1) -> DecimalDigit
    True = DecimalStep.LimbsDivided.LimbDigit -> DecimalDigit
}

DecimalState * DecimalDrop => DecimalState {
    Observe False + True = DecimalState -> DecimalTenfold -> DecimalReaching
    False = DecimalState -> DecimalTenfold -> DecimalDrop
    True = DecimalState
}

DecimalState * DecimalLift => DecimalState {
    Observe False + True = DecimalState -> DecimalReaching
    False = DecimalState
    True = DecimalState.DecimalDenominator -> LimbsTimes(10) -> DecimalDenominator -> DecimalState(DecimalState.DecimalEven * DecimalState.DecimalLower * DecimalState.DecimalNumerator * DecimalState.DecimalPlace -> Sum(1) -> DecimalPlace * DecimalState.DecimalUpper) -> DecimalLift
}

DecimalStep => DecimalWithin {
    Observe False + True = DecimalStep.DecimalState.DecimalEven
    Observe False + True = DecimalStep.DecimalState.DecimalLower -> LimbsBelow(DecimalStep.LimbsDivided.LimbsLeftover)
    False _ = DecimalStep.LimbsDivided.LimbsLeftover -> LimbsBelow(DecimalStep.DecimalState.DecimalLower)
    True False = True()
    True True = False()
}

Int => DecimalZeros {
    Observe False + True = Int -> Eq(0)
    False = `0{Int -> Difference(1) -> DecimalZeros}`
    True = ""
}

FloatExponent * Float => FloatNormalized {
    Observe False + True = Float -> Lt(4503599627370496.0)
    Observe False + True = Float -> Lt(9007199254740992.0)
    Observe False + True = FloatExponent -> Sum(1074) -> Eq(0)
    False False _ = FloatExponent -> Sum(1) -> FloatExponent -> FloatNormalized(Float -> Quotient(2.0))
    False True _ = Float -> Int -> FloatMantissa -> FloatParts(FloatExponent)
    True _ False = FloatExponent -> Difference(1) -> FloatExponent -> FloatNormalized(Float -> Product(2.0))
    True _ True = Float -> Int -> FloatMantissa -> FloatParts(FloatExponent)
}

FloatParts => FloatUnequal {
    Observe False + True = FloatParts.FloatMantissa -> Eq(4503599627370496)
    False = False()
    True = 0 -> Lt(FloatParts.FloatExponent -> Sum(1074))
}
