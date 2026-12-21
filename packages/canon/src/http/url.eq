HostChecked = Url

SchemeEnd = Int

Url = String

String => Result<Url, InvalidUrl> {
    F = @SchemeEnd -> HostChecked(String)
    @SchemeEnd = String -> SchemeEnd
}

SchemeEnd * String => Result<HostChecked, InvalidUrl> {
    Observe False + True = SchemeEnd -> Eq(0)
    Observe False + True = String -> ByteAt(SchemeEnd -> Sum(1))
        -> Required(`invalid URL: empty host in {String}`)? -> Eq(47)
    False False = String -> Ok
    False True = InvalidUrl(`invalid URL: empty host in {String}`) -> Err
    True _ = InvalidUrl(`invalid URL: expected http:// or https:// prefix, got {String}`) -> Err
}

String => SchemeEnd {
    Observe False + True = String -> Length -> Ge(7)
    Observe False + True = String -> Substring(From(1) * To(7)) -> Eq("http://")
    Observe False + True = String -> Length -> Ge(8)
    Observe False + True = String -> Substring(From(1) * To(8)) -> Eq("https://")
    False _ _ _ = 0
    True False False _ = 0
    True False True False = 0
    True False True True = 8
    True True _ _ = 7
}
