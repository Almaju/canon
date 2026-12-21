AfterDigits = Int

AfterSign = Int

AfterWs = Int

ParsedFalse = ParseStep

ParsedNull = ParseStep

ParsedTrue = ParseStep

RequiredDigits = ParseStep

Int * String => AfterDigits {
    Prefix = IsDigit*
}

Int * String => AfterSign {
    Prefix = IsSign?
}

Int * String => AfterWs {
    Prefix = IsWs*
}

Int * String => ParsedFalse {
    Prefix = "false"
    Failure = "expected false"
}

Int * String => ParsedNull {
    Prefix = "null"
    Failure = "expected null"
}

Int * String => ParsedTrue {
    Prefix = "true"
    Failure = "expected true"
}

Int * String => RequiredDigits {
    Prefix = IsDigit+
    Failure = "expected digit"
}
