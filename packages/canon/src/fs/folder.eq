Files = List<File>

Folder = String

Folders = List<Folder>

Listed = Files * Folders

Folder * ReadDirectory => Files {
    F = @Sort -> List((String) => File {`{Folder}/{String -> Substring(From(2) * String -> Length
        -> To)}`})
    @Split = ReadDirectory -> Split(Separator("/"))
    @Filter = @Split -> Filter((String) => Bool {String -> Substring(From(1) * To(1)) -> Eq("5")})
    @Lines = @Filter -> Lines
    @Sort = @Lines -> Sort
}

Folder * ReadDirectory => Folders {
    F = @Sort -> List((String) => Folder {`{Folder}/{String -> Substring(From(2) * String -> Length
        -> To)}`})
    @Split = ReadDirectory -> Split(Separator("/"))
    @Filter = @Split -> Filter((String) => Bool {String -> Substring(From(1) * To(1)) -> Eq("2")})
    @Lines = @Filter -> Lines
    @Sort = @Lines -> Sort
}

Folder => Result<Listed, IoError> {
    Observe Err<FsCode> + Ok<ReadDirectory> = Folder -> ReadDirectory
    Err<FsCode> = FsCode -> IoError -> Err
    Ok<ReadDirectory> = ReadDirectory -> Files(Folder) -> Listed(ReadDirectory -> Folders(Folder)) -> Ok
}
