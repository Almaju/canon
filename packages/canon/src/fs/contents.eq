Contents = String

Written = Path

Contents * Path => Result<Written, IoError> {
    Observe Err<FsCode> + Ok<Stored> = Contents -> Stored(Path)
    Err<FsCode> = FsCode -> IoError -> Err
    Ok<Stored> = Stored -> Written -> Ok
}
