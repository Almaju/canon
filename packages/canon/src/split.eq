Cut = Int

Lines = List<String>

Pieces = List<String>

Position = Int

Scanned = List<String>

Separator = String

Split = List<String>

SplitAt = Int

Start = Int

String => Lines {
    F = @Split -> Lines
    @Split = String -> Split(Separator("\n"))
}

Separator * String => SplitAt {
    F = @Cut -> SplitAt
    @Cut = Position(1) -> Cut(Separator * String)
}

Position * Separator * String => Cut {
    Observe False + True = Position -> Sum(Separator -> Length) -> Difference(1) -> Gt(String -> Length)
    Observe False + True = Checked(0) -> Matches(Separator -> Pattern * Position * String)
    False False = Position -> Sum(1) -> Position -> Cut(Separator * String)
    False True = Position -> Cut
    True _ = 0
}

Pieces * Separator * Start * String => Scanned {
    Observe 0 + Int = Start -> Position -> Cut(Separator * String)
    0 = Pieces -> Joined(List(String -> Substring(Start -> From * String -> Length -> To))) -> Scanned
    Int = Pieces -> Joined(List(String -> Substring(Start -> From * Int -> Difference(1) -> To)))
        -> Pieces -> Scanned(Separator * Int -> Sum(Separator -> Length) -> Start * String)
}

Separator * String => Split {
    Observe False + True = Separator -> Length -> Eq(0)
    False = List() -> Pieces -> Scanned(Separator * Start(1) * String) -> Split
    True = List(String) -> Split
}
