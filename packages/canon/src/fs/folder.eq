Folder => Result<Listed, IoError> {
    Observe Err<FsCode> + Ok<ReadDirectory> = Folder -> ReadDirectory
    Err<FsCode> = FsCode -> IoError -> Err
    Ok<ReadDirectory> = ReadDirectory -> Files(Folder) -> Listed(ReadDirectory -> Folders(Folder)) -> Ok
}
