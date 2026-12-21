Mp * Doy * Era * Yoe => Date {
    Observe False + True = Mp -> Lt(10)
    False = Mp -> Difference(9) -> Month -> Date(Doy * Era * Mp * Yoe)
    True = Mp -> Sum(3) -> Month -> Date(Doy * Era * Mp * Yoe)
}

Month * Doy * Era * Mp * Yoe => Date {
    Observe False + True = Month -> Le(2)
    False = Yoe -> Sum(Era -> Product(400)) -> Year -> Civil(Month * Doy -> Difference(Mp -> Product(153) -> Sum(2) -> Quotient(5)) -> Sum(1) -> Day)
    True = Yoe -> Sum(Era -> Product(400)) -> Sum(1) -> Year -> Civil(Month * Doy -> Difference(Mp -> Product(153) -> Sum(2) -> Quotient(5)) -> Sum(1) -> Day)
}
