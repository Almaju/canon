And = Bool

Eq = Bool

Not = Bool

Or = Bool

Bool^2 => And {
    True = True * True
}

Bool^2 => Eq {
    True = False * False + True * True
}

Bool => Not {
    True = False
}

Bool^2 => Or {
    False = False * False
}
