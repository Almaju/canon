Fetched = Body

Body * Client * Method * RequestHeaders * Url => Result<Fetched, HttpError> {
    F = @Exchanged -> Fetched
    @Authority = Url -> Authority
    @Exchanged = @Authority -> Exchanged(Body * Client * Method * Url -> PathWithQuery
        * RequestHeaders * Url -> Scheme)?
}

Client * Url => Result<Fetched, HttpError> {
    F = Body("") -> Fetched(Client * Method("GET") * RequestHeaders("") * Url)
}

Exchanged => Result<Fetched, HttpError> {
    Observe None + Some<Byte> = Exchanged -> ByteAt(1)
    Observe False + True = Byte -> Eq(48)
    Observe False + True = Byte -> Eq(50)
    None _ _ = HttpError("empty response from the host") -> Err
    Some<Byte> False False = HttpError(`HTTP {Exchanged -> Substring(From(1) * To(3))}: {Exchanged
        -> Substring(From(5) * Exchanged -> Length -> To)}`) -> Err
    Some<Byte> False True = Exchanged -> Substring(From(5) * Exchanged -> Length -> To) -> Fetched -> Ok
    Some<Byte> True _ = HttpError(`transport error-code {Exchanged -> Substring(From(2)
        * To(3))}: {Exchanged -> Substring(From(5) * Exchanged -> Length -> To)}`) -> Err
}
