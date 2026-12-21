Ord = Equal + Greater + Less

Int^2 => Ord {
    Greater = Int.2 -> Lt(Int.1)
    Less = Int.1 -> Lt(Int.2)
}

String^2 => Ord {
    Greater = String.2 -> Lt(String.1)
    Less = String.1 -> Lt(String.2)
}

Float^2 => Ord {
    Greater = Float.2 -> Lt(Float.1) + LeftNaN
    Less = Float.1 -> Lt(Float.2) + RightNaN
}
