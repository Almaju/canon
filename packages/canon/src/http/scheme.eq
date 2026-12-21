Scheme = String

Url => Scheme {
    F = @Substring -> Scheme
    @Substring = Url -> Substring(From(1) * Url -> SchemeEnd -> Difference(3) -> To)
}
