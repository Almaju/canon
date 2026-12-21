Args = List<String>

Environment => Args {
    F = @GetArguments -> Args
    @GetArguments = Environment -> GetArguments
}
