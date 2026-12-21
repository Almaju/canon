Civil = Day * Month * Year

Date = Civil

Day = Int

Doe = Int

Doy = Int

Era = Int

Hour = Int

Minute = Int

Month = Int

Mp = Int

Second = Int

Weekday = Int

Year = Int

Yoe = Int

Unix => Date {
    F = Unix -> Quotient(86400) -> Sum(719468) -> Date
}

Int => Date {
    F = @Doe -> Date(Int -> Quotient(146097) -> Era)
    @Doe = Int -> Remainder(146097) -> Doe
}

Doe * Era => Date {
    F = @Yoe -> Date(Doe * Era)
    @Yoe = Doe -> Difference(Doe -> Quotient(1460)) -> Sum(Doe -> Quotient(36524)) -> Difference(Doe
        -> Quotient(146096)) -> Quotient(365) -> Yoe
}

Yoe * Doe * Era => Date {
    F = @Doy -> Date(Era * Yoe)
    @Doy = Doe -> Difference(Yoe -> Product(365)) -> Difference(Yoe -> Quotient(4)) -> Sum(Yoe
        -> Quotient(100)) -> Doy
}

Doy * Era * Yoe => Date {
    F = @Mp -> Date(Doy * Era * Yoe)
    @Mp = Doy -> Product(5) -> Sum(2) -> Quotient(153) -> Mp
}

Unix => Hour {
    Digit = 3600 mod 24
}

Unix => Minute {
    Digit = 60 mod 60
}

Unix => Second {
    Digit = 1 mod 60
}

Unix => Weekday {
    F = Unix -> Quotient(86400) -> Sum(3) -> Remainder(7) -> Sum(1) -> Weekday
}

Mp * Doy * Era * Yoe => Date {
    Observe False + True = Mp -> Lt(10)
    False = Mp -> Difference(9) -> Month -> Date(Doy * Era * Mp * Yoe)
    True = Mp -> Sum(3) -> Month -> Date(Doy * Era * Mp * Yoe)
}

Month * Doy * Era * Mp * Yoe => Date {
    Observe False + True = Month -> Le(2)
    False = Yoe -> Sum(Era -> Product(400)) -> Year -> Civil(Month * Doy -> Difference(Mp
        -> Product(153) -> Sum(2) -> Quotient(5)) -> Sum(1) -> Day)
    True = Yoe -> Sum(Era -> Product(400)) -> Sum(1) -> Year -> Civil(Month * Doy -> Difference(Mp
        -> Product(153) -> Sum(2) -> Quotient(5)) -> Sum(1) -> Day)
}
