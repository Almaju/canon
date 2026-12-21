TrimmedFrom = Int

TrimmedTo = Int

Position * String => TrimmedFrom {
    Prefix = Blank*
}

Position * String => TrimmedTo {
    Suffix = Blank*
}
