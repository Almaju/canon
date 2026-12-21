TestResult = Result<Unit, String>

Bool => TestResult {
    Err("") = False
    Ok() = True
}
