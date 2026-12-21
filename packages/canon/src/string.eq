DecimalDigit = String

Decimals = String

Drained = String

Padded = String

Width = Int

Int => DecimalDigit {
    Alphabet = "0123456789"
}

(Stream<String>) => String {
    F = Stream -> Folded(Drained("") * (Drained * String) => Drained {Drained -> Joined(String)
        -> Drained})
}

Int => Decimals {
    Observe False + True = Int -> Quotient(10) -> Eq(0)
    False = Int -> Quotient(10) -> Decimals -> Joined(0 -> Difference(Int -> Remainder(10))
        -> DecimalDigit)
    True = 0 -> Difference(Int) -> DecimalDigit
}

Int * Width => Padded {
    Observe False + True = Int -> Quotient(10) -> Eq(0)
    Observe False + True = Width -> Lt(2)
    False _ = Int -> Quotient(10) -> Padded(Width -> Difference(1) -> Width) -> Joined(Int
        -> Remainder(10) -> DecimalDigit)
    True False = `0{Int -> Padded(Width -> Difference(1) -> Width)}`
    True True = Int -> DecimalDigit
}

Float => String {
    Observe False + True = Float -> Eq(Float)
    Observe False + True = Float -> Difference(Float) -> Eq(0.0)
    Observe False + True = Float -> Lt(0.0)
    Observe False + True = Float -> Eq(0.0)
    Observe False + True = Float -> Lt(0.0)
    False _ _ _ _ = "NaN"
    True False False _ _ = "Inf"
    True False True _ _ = "-Inf"
    True True _ False False = Float -> Magnitude
    True True _ False True = `-{0.0 -> Difference(Float) -> Magnitude}`
    True True _ True _ = "0"
}

Int => String {
    Observe False + True = Int -> Lt(0)
    False = 0 -> Difference(Int) -> Decimals
    True = `-{Int -> Decimals}`
}
