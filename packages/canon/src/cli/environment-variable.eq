EnvironmentVariable = String

EnvironmentVariableName = String

GetEnvironmentItem => EnvironmentVariable {
    F = GetEnvironmentItem.2
}

Environment * String => Option<EnvironmentVariable> {
    Observe None + Some<GetEnvironmentItem> = Environment -> GetEnvironment
        -> Filter((GetEnvironmentItem) => Bool {GetEnvironmentItem -> EnvironmentVariableName
        -> Eq(String)}) -> At(1)
    None = None()
    Some<GetEnvironmentItem> = GetEnvironmentItem -> EnvironmentVariable -> Some
}

GetEnvironmentItem => EnvironmentVariableName {
    F = GetEnvironmentItem.1
}
