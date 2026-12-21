AfterScheme = String

Url => AfterScheme {
    F = @Substring -> AfterScheme
    @Substring = Url -> Substring(Url -> SchemeEnd -> Sum(1) -> From * Url -> Length -> To)
}
