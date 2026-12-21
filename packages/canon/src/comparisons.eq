Ge = Bool

Gt = Bool

Le = Bool

Ne = Bool

Float^2 => Ge {
    True = Float.1 -> Eq(Float.2) + Float.2 -> Lt(Float.1)
}

Int^2 => Ge {
    True = Int.1 -> Eq(Int.2) + Int.2 -> Lt(Int.1)
}

String^2 => Ge {
    True = String.1 -> Eq(String.2) + String.2 -> Lt(String.1)
}

Float^2 => Gt {
    True = Float.2 -> Lt(Float.1)
}

Int^2 => Gt {
    True = Int.2 -> Lt(Int.1)
}

String^2 => Gt {
    True = String.2 -> Lt(String.1)
}

Float^2 => Le {
    True = Float.1 -> Eq(Float.2) + Float.1 -> Lt(Float.2)
}

Int^2 => Le {
    True = Int.1 -> Eq(Int.2) + Int.1 -> Lt(Int.2)
}

String^2 => Le {
    True = String.1 -> Eq(String.2) + String.1 -> Lt(String.2)
}

Float^2 => Ne {
    False = Float.1 -> Eq(Float.2)
}

Int^2 => Ne {
    False = Int.1 -> Eq(Int.2)
}

String^2 => Ne {
    False = String.1 -> Eq(String.2)
}
