PathWithQuery = String

Url => PathWithQuery {
    Observe False + True = Url -> AfterScheme -> SplitAt(Separator("/")) -> Eq(0)
    False = Url -> AfterScheme -> Substring(Url -> AfterScheme -> SplitAt(Separator("/")) -> From
        * Url -> AfterScheme -> Length -> To) -> PathWithQuery
    True = PathWithQuery("/")
}
