DatePart = String

Now = String

TimePart = String

Civil => DatePart {
    F = `{Civil.Year -> Padded(Width(4))}-{Civil.Month -> Padded(Width(2))}-{Civil.Day
        -> Padded(Width(2))}`
}

Unix => Now {
    F = `{Unix -> Date -> DatePart}T{Unix -> TimePart}Z`
}

Unix => TimePart {
    F = `{Unix -> Hour -> Padded(Width(2))}:{Unix -> Minute -> Padded(Width(2))}:{Unix -> Second
        -> Padded(Width(2))}`
}
