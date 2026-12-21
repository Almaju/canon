File = String

Read = Stream<String>

File => Result<Read, IoError> {
    Observe Err<FsCode> + Ok<Streamed> = File -> Streamed
    Err<FsCode> = FsCode -> IoError -> Err
    Ok<Streamed> = Streamed -> Read -> Ok
}
