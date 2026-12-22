AfterWs = Int

ClosedOrKey = Json

CodePoint = Int

CodeUnit = Int

ColonChecked = Json

Decoded = String

Element = Json

ElementTail = Int

Elements = List<Json>

ElementsAfter = List<Element>

ElementsBody = List<Element>

ElementsFrom = List<Element>

ElementsOpen = List<Element>

ElementsTail = List<Element>

Encoded = Json

Field = Json

HexDigit = String

HexDigits = Int

HexQuad = Bool

Json = String

JsonKey = String

KeyEq = Bool

KeyExpected = Json

KeyParsed = Json

KeyStart = Int

Members = String

Number = Int

OpenedObject = Json

ParsedArray = ParseStep

ParsedColon = ParseStep

ParsedFalse = ParseStep

ParsedNull = ParseStep

ParsedNumber = ParseStep

ParsedObject = ParseStep

ParsedString = ParseStep

ParsedTrue = ParseStep

ParsedValue = ParseStep

QuoteChecked = Decoded

TailChecked = Json

Unescaped = Decoded

UnescapedEscape = Decoded

UnescapedTail = Decoded

UnescapedUnicode = Decoded

Utf8 = String

Utf8Three = Utf8

Validated = ParseStep

ValueEnded = Json

ValueParsed = Json

ValueStart = Int

Int * String => AfterWs {
    Prefix = (9..10 + 13 + 32)*
}

CodeUnit * HexDigits * Int * Json => CodePoint {
    Observe False + True = HexDigits -> Eq(4)
    Observe None + Some<Byte> = Json -> ByteAt(Int -> Sum(HexDigits))
    False None = CodeUnit -> CodePoint
    False Some<Byte> = CodeUnit -> Product(16) -> Sum(Byte -> HexVal) -> CodeUnit
        -> CodePoint(HexDigits -> Sum(1) -> HexDigits * Int * Json)
    True _ = CodeUnit -> CodePoint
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

Json => Result<Bool, MalformedJson> {
    Observe "false" + "true" + String = Json -> String
    "false" = False() -> Ok
    "true" = True() -> Ok
    String = MalformedJson(`expected true or false, got {String}`) -> Err
}

Int * Json * String => Result<ClosedOrKey, MalformedJson> {
    Observe False + True = Json -> ByteAt(Int) -> Required("unterminated object")? -> Eq(125)
    False = Int -> KeyExpected(Json * String)
    True = MalformedJson(`field \`{String}\` not found`) -> Err
}

Int * KeyEq * Json * String => Result<ColonChecked, MalformedJson> {
    Observe False + True = Json -> ByteAt(Int) -> Required("expected colon after key")? -> Eq(58)
    False = MalformedJson("expected colon after key") -> Err
    True = Int -> Sum(1) -> AfterWs(Json) -> ValueParsed(KeyEq * Json * String)
}

Json => Result<Decoded, MalformedJson> {
    F = @AfterWs -> QuoteChecked(Json)
    @AfterWs = 1 -> AfterWs(Json)
}

Json => Result<Elements, MalformedJson> {
    F = @Elements -> Ok
    @AfterWs = 1 -> AfterWs(Json)
    @ElementsOpen = @AfterWs -> ElementsOpen(Json)?
    @Elements = @ElementsOpen -> Elements
}

Int * Json * ParseStep => Result<ElementsAfter, MalformedJson> {
    Observe ParseFail + ParsePos = ParseStep
    ParseFail = ParseFail -> MalformedJson -> Err
    ParsePos = ParsePos -> AfterWs(Json) -> ElementTail -> ElementsTail(Json * Json -> Substring(Int
        -> From * ParsePos -> Difference(1) -> To))? -> ElementsAfter -> Ok
}

AfterWs * Json => Result<ElementsBody, MalformedJson> {
    Observe False + True = Json -> ByteAt(AfterWs) -> Required("unterminated array")? -> Eq(93)
    False = AfterWs -> ElementsFrom(Json)? -> ElementsBody -> Ok
    True = List() -> ElementsBody -> Ok
}

Int * Json => Result<ElementsFrom, MalformedJson> {
    F = @ElementsFrom -> Ok
    @ParsedValue = Int -> ParsedValue(Json)
    @ElementsAfter = @ParsedValue -> ElementsAfter(Int * Json)?
    @ElementsFrom = @ElementsAfter -> ElementsFrom
}

AfterWs * Json => Result<ElementsOpen, MalformedJson> {
    Observe False + True = Json -> ByteAt(AfterWs) -> Required("expected an array")? -> Eq(91)
    False = MalformedJson("expected an array") -> Err
    True = AfterWs -> Sum(1) -> AfterWs(Json) -> ElementsBody(Json)? -> ElementsOpen -> Ok
}

ElementTail * Json * String => Result<ElementsTail, MalformedJson> {
    Observe None + Some<Byte> = Json -> ByteAt(ElementTail)
    Observe 44 + 93 + Byte = Byte
    None _ = MalformedJson("unterminated array") -> Err
    Some<Byte> 44 = List(String -> Element) -> Joined(ElementTail -> Sum(1) -> AfterWs(Json)
        -> ElementsFrom(Json)?) -> ElementsTail -> Ok
    Some<Byte> 93 = List(String -> Element) -> ElementsTail -> Ok
    Some<Byte> Byte = MalformedJson("expected comma or closing bracket in array") -> Err
}

Json * String => Result<Field, MalformedJson> {
    F = @AfterWs -> OpenedObject(Json * String)
    @AfterWs = 1 -> AfterWs(Json)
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

Int * Json * String => Result<KeyExpected, MalformedJson> {
    F = @ParsedString -> KeyParsed(Int -> KeyStart * Json * String)
    @ParsedString = Int -> ParsedString(Json)
}

ParseStep * KeyStart * Json * String => Result<KeyParsed, MalformedJson> {
    Observe ParseFail + ParsePos = ParseStep
    ParseFail = ParseFail.String -> MalformedJson -> Err
    ParsePos = ParsePos.Int -> AfterWs(Json) -> ColonChecked(Json -> Substring(KeyStart -> Sum(1)
        -> From * ParsePos.Int -> Difference(2) -> To) -> Eq(String) -> KeyEq * Json * String)
}

Json => Result<Number, MalformedJson> {
    Observe Err<MalformedInt> + Ok<Int> = Json -> String -> Int
    Err<MalformedInt> = MalformedInt -> MalformedJson -> Err
    Ok<Int> = Int -> Number -> Ok
}

Int * Json * String => Result<OpenedObject, MalformedJson> {
    Observe False + True = Json -> ByteAt(Int) -> Required("expected object")? -> Eq(123)
    False = MalformedJson("expected object") -> Err
    True = Int -> Sum(1) -> AfterWs(Json) -> ClosedOrKey(Json * String)
}

Int * Json => Result<QuoteChecked, MalformedJson> {
    Observe False + True = Json -> ByteAt(Int) -> Required("expected string")? -> Eq(34)
    False = MalformedJson("expected string") -> Err
    True = Int -> Sum(1) -> UnescapedTail(Json * Unescaped(""))
}

Int * Json * String => Result<TailChecked, MalformedJson> {
    Observe None + Some<Byte> = Json -> ByteAt(Int)
    Observe False + True = Byte -> Eq(44)
    Observe False + True = Byte -> Eq(125)
    None _ _ = MalformedJson("expected comma or closing brace in object") -> Err
    Some<Byte> False False = MalformedJson("expected comma or closing brace in object") -> Err
    Some<Byte> False True = MalformedJson(`field \`{String}\` not found`) -> Err
    Some<Byte> True _ = Int -> Sum(1) -> AfterWs(Json) -> KeyExpected(Json * String)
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

ParseStep * ValueStart * KeyEq * Json * String => Result<ValueEnded, MalformedJson> {
    Observe ParseFail + ParsePos = ParseStep
    Observe False + True = KeyEq
    ParseFail _ = ParseFail.String -> MalformedJson -> Err
    ParsePos False = ParsePos.Int -> AfterWs(Json) -> TailChecked(Json * String)
    ParsePos True = Json -> Substring(ValueStart -> From * ParsePos.Int -> Difference(1) -> To) -> Ok
}

Int * KeyEq * Json * String => Result<ValueParsed, MalformedJson> {
    F = @ParsedValue -> ValueEnded(Int -> ValueStart * KeyEq * Json * String)
    @ParsedValue = Int -> ParsedValue(Json)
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
