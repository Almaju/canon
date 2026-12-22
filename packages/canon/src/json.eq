AfterWs = Int

CodePoint = Int

CodeUnit = Int

Decoded = String

Elements = List<Json>

Encoded = Json

Field = Json

FieldName = String

FieldValue = String

Fields = List<JsonField>

HexDigit = String

HexDigits = Int

HexQuad = Bool

Json = String

JsonField = FieldName * FieldValue

JsonKey = String

Members = String

Number = Int

ParsedArray = ParseStep

ParsedColon = ParseStep

ParsedFalse = ParseStep

ParsedNull = ParseStep

ParsedNumber = ParseStep

ParsedObject = ParseStep

ParsedOpenArray = ParseStep

ParsedOpenObject = ParseStep

ParsedString = ParseStep

ParsedTrue = ParseStep

ParsedValue = ParseStep

QuoteChecked = Decoded

Unescaped = Decoded

UnescapedEscape = Decoded

UnescapedTail = Decoded

UnescapedUnicode = Decoded

Utf8 = String

Utf8Three = Utf8

Validated = ParseStep

Int * String => AfterWs {
    Prefix = (9..10 + 13 + 32)*
}

Json => Result<Bool, MalformedJson> {
    Observe "false" + "true" + String = Json -> String
    "false" = False() -> Ok
    "true" = True() -> Ok
    String = MalformedJson(`expected true or false, got {String}`) -> Err
}

CodeUnit * HexDigits * Int * Json => CodePoint {
    Observe False + True = HexDigits -> Eq(4)
    Observe None + Some<Byte> = Json -> ByteAt(Int -> Sum(HexDigits))
    False None = CodeUnit -> CodePoint
    False Some<Byte> = CodeUnit -> Product(16) -> Sum(Byte -> HexVal) -> CodeUnit
        -> CodePoint(HexDigits -> Sum(1) -> HexDigits * Int * Json)
    True _ = CodeUnit -> CodePoint
}

Json => Result<Decoded, MalformedJson> {
    F = @AfterWs -> QuoteChecked(Json)
    @AfterWs = 1 -> AfterWs(Json)
}

Json => Result<Elements, MalformedJson> {
    Whole = AfterWs ParsedOpenArray AfterWs ("]" + [ParsedValue] AfterWs
        ("," AfterWs [ParsedValue] AfterWs)* "]") AfterWs
    End = "unterminated array"
    Failure = "expected comma or closing bracket in array"
}

Int => Encoded {
    F = Int -> String
}

Json => Encoded {
    F = Json
}

String => Encoded {
    F = `"{String -> EscapedSpan(From(1) * String -> Length -> To)}"`
}

Float => Encoded {
    Observe False + True = Float -> Difference(Float) -> Eq(0.0)
    False = "null"
    True = Float -> String
}

Json * String => Result<Field, MalformedJson> {
    Observe None + Some<JsonField> = Json -> Fields? -> Filter((JsonField) => Bool {
        JsonField.FieldName -> Eq(`"{String}"`) }) -> First
    None = MalformedJson(`field \`{String}\` not found`) -> Err
    Some<JsonField> = JsonField.FieldValue -> Field -> Ok
}

Json => Result<Fields, MalformedJson> {
    Whole = AfterWs ParsedOpenObject AfterWs ("}" + [ParsedString] AfterWs ParsedColon
        AfterWs [ParsedValue] AfterWs ("," AfterWs [ParsedString] AfterWs ParsedColon AfterWs
        [ParsedValue] AfterWs)* "}") AfterWs
    End = "unterminated object"
    Failure = "expected comma or closing brace in object"
}

Int => HexDigit {
    Alphabet = "0123456789abcdef"
}

HexDigits * Int * Json => HexQuad {
    Observe False + True = HexDigits -> Eq(4)
    Observe None + Some<Byte> = Json -> ByteAt(Int -> Sum(HexDigits))
    Observe False + True = Byte -> IsHex
    False None _ = False()
    False Some<Byte> False = False()
    False Some<Byte> True = HexDigits -> Sum(1) -> HexDigits -> HexQuad(Int * Json)
    True _ _ = True()
}

<T>(List<T>) => Json {
    Observe Members = List -> Folded(Members("") * (Members * T) => Members {Members -> (* "" {T
        -> Encoded -> Members} * Members {`{Members},{T -> Encoded}`})})
    Members = `[{Members}]`
}

String => Result<Json, MalformedJson> {
    F = @Validated -> Json(String)
    @Validated = String -> Validated
}

ParseStep * String => Result<Json, MalformedJson> {
    Observe ParseFail + ParsePos = ParseStep
    ParseFail = ParseFail.String -> MalformedJson -> Err
    ParsePos = String -> Ok
}

Json => Result<Number, MalformedJson> {
    Observe Err<MalformedInt> + Ok<Int> = Json -> String -> Int
    Err<MalformedInt> = MalformedInt -> MalformedJson -> Err
    Ok<Int> = Int -> Number -> Ok
}

Int * String => ParsedArray {
    Prefix = "[" AfterWs ("]" + ParsedValue AfterWs ("," AfterWs ParsedValue AfterWs)* "]")
    End = "unterminated array"
    Failure = "expected comma or closing bracket in array"
}

Int * String => ParsedColon {
    Prefix = ":"
    Failure = "expected colon after key"
}

Int * String => ParsedFalse {
    Prefix = "false"
    Failure = "expected false"
}

Int * String => ParsedNull {
    Prefix = "null"
    Failure = "expected null"
}

Int * String => ParsedNumber {
    Prefix = "-"? ("0" + 49..57 48..57*) ("." 48..57+)?
        ((69 + 101) (43 + 45)? 48..57+)?
    Failure = "expected digit"
}

Int * String => ParsedObject {
    Prefix = "{" AfterWs ("}" + ParsedString AfterWs ParsedColon AfterWs ParsedValue AfterWs
        ("," AfterWs ParsedString AfterWs ParsedColon AfterWs ParsedValue AfterWs)* "}")
    End = "unterminated object"
    Failure = "expected comma or closing brace in object"
}

Int * String => ParsedOpenArray {
    Prefix = "["
    Failure = "expected an array"
}

Int * String => ParsedOpenObject {
    Prefix = "{"
    Failure = "expected object"
}

Int * String => ParsedString {
    Prefix = 34 (32..33 + 35..91 + 93..255 + 92 0..255)* 34
    End = "unterminated string"
    Failure = "unescaped control character"
}

Int * String => ParsedTrue {
    Prefix = "true"
    Failure = "expected true"
}

Int * String => ParsedValue {
    Prefix = ParsedArray + ParsedFalse + ParsedNull + ParsedNumber + ParsedObject
        + ParsedString + ParsedTrue
    End = "unexpected end of input"
    Failure = "expected digit"
}

Int * Json => Result<QuoteChecked, MalformedJson> {
    Observe False + True = Json -> ByteAt(Int) -> Required("expected string")? -> Eq(34)
    False = MalformedJson("expected string") -> Err
    True = Int -> Sum(1) -> UnescapedTail(Json * Unescaped(""))
}

Int * Json * Unescaped => Result<UnescapedEscape, MalformedJson> {
    Observe None + Some<Byte> = Json -> ByteAt(Int)
    Observe EscapeOther + EscapePlain + EscapeUnicode = Byte -> EscapeChar
    None _ = MalformedJson("truncated escape") -> Err
    Some<Byte> EscapeOther = MalformedJson("bad escape") -> Err
    Some<Byte> EscapePlain = Int -> Sum(1) -> UnescapedTail(Json * Unescaped -> Joined(Byte
        -> EscapedMeaning) -> Unescaped)
    Some<Byte> EscapeUnicode = Int -> Sum(1) -> UnescapedUnicode(Json * Unescaped)
}

Int * Json * Unescaped => Result<UnescapedTail, MalformedJson> {
    Observe None + Some<Byte> = Json -> ByteAt(Int)
    Observe False + True = Byte -> Eq(34)
    Observe False + True = Byte -> Eq(92)
    None _ _ = MalformedJson("unterminated string") -> Err
    Some<Byte> False False = Int -> Sum(1) -> UnescapedTail(Json * Unescaped -> Joined(Json
        -> Substring(Int -> From * Int -> To)) -> Unescaped)
    Some<Byte> False True = Int -> Sum(1) -> UnescapedEscape(Json * Unescaped)
    Some<Byte> True _ = Unescaped -> Ok
}

Int * Json * Unescaped => Result<UnescapedUnicode, MalformedJson> {
    Observe False + True = HexDigits(0) -> HexQuad(Int * Json)
    False = MalformedJson("bad \\u escape") -> Err
    True = Int -> Sum(4) -> UnescapedTail(Json * CodeUnit(0) -> CodePoint(HexDigits(0) * Int * Json)
        -> Utf8(Unescaped) -> Unescaped)
}

CodePoint * Unescaped => Utf8 {
    Observe False + True = CodePoint -> Lt(128)
    Observe False + True = CodePoint -> Lt(2048)
    Observe False + True = CodePoint -> Ge(55296)
    Observe False + True = CodePoint -> Le(57343)
    False False False _ = CodePoint -> Utf8Three(Unescaped)
    False False True False = CodePoint -> Utf8Three(Unescaped)
    False False True True = CodePoint(65533) -> Utf8Three(Unescaped)
    False True _ _ = Unescaped -> Joined(192 -> Sum(CodePoint -> Quotient(64)) -> Byte -> String)
        -> Joined(128 -> Sum(CodePoint -> Remainder(64)) -> Byte -> String)
    True _ _ _ = Unescaped -> Joined(CodePoint -> Byte -> String)
}

CodePoint * Unescaped => Utf8Three {
    F = Unescaped -> Joined(224 -> Sum(CodePoint -> Quotient(4096)) -> Byte -> String) -> Joined(128
        -> Sum(CodePoint -> Quotient(64) -> Remainder(64)) -> Byte -> String) -> Joined(128
        -> Sum(CodePoint -> Remainder(64)) -> Byte -> String)
}

String => Validated {
    Whole = AfterWs ParsedValue AfterWs
    Failure = "trailing characters"
}
