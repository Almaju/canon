# Laws

A constructor without a body is defined by the equations of its file.
A type name in an equation stands for any value of that type, and
`List.1`, `List.2` for two of them. The compiler finds a body that
obeys the equations, or refuses the file. The standard library is
written this way, and so can any package. A law may name any type
that its file could, imported ones too.

```
Percent = Int

Int => Option<Percent>

Percent -> Ge(0) = True()
Percent -> Le(100) = True()
```

`Percent(101)` is `None()`. Nobody wrote the test.

A law is type checked like any body. An equation without a type name
in it is an ordinary [test](../tour/testing.md).

## The shape of a text

A text with holes says which texts belong to a type. A hole stands for
any text of its own type, and two holes of one type are numbered.

```
Column = String

ColumnByte = Byte

Columns = List<Column>

Line = String

Line => Columns

Int => Option<ColumnByte>

String => Option<Column>

String => Option<Line>

"" -> Column = "" -> Some
`{ColumnByte}{Column}` -> Column = `{ColumnByte}{Column}` -> Some
`{Column}` -> Line = `{Column}` -> Some
`{Column},{Line}` -> Line = `{Column},{Line}` -> Some
`{Column}` -> Columns = List(Column)
`{Column},{Line}` -> Columns = List(Column) -> Joined(Line -> Columns)
ColumnByte -> Ge(32) = True()
ColumnByte -> Le(255) = True()
ColumnByte -> Eq(44) = False()
```

From these the compiler builds a reader that goes through the text
once. A text of no shape is `None()`. When the constructor returns a
`Result`, the reader writes the error: where it stopped, and what it
would have read there.

```
Json("[1 2]")   MalformedJson("expected `,` or `]` at 4")
Int("12a")      MalformedInt("expected `0` to `9` or the end at 3")
```

One more law gives another error, as the last arm of a dispatch would:
`String -> Rank = Unranked("no such rank") -> Err`.

Each choice has to follow from the next byte. Without the last law a
comma could belong to a column or end it, and the file is refused.
`json.can`, `int.can` and `http/url.can` are read this way.

## The inverse of writing

One law makes a reader out of a writer:

```
Version -> String = `{Version.Major}.{Version.Minor}.{Version.Patch}`
Version -> String -> Version = Some(Version)
```

It accepts what some `Version` writes and nothing else, so `01.2.3` is
`None()`. A writer that gives two values the same text is refused.

A union is written by cases, and read back in the same way. A text may
give the length of what follows, then hold any bytes, or that many
values one after the other. This is how a Redis server answers:

```
Blob -> Frame = `${Blob -> Length}\r\n{Blob}\r\n`
Status -> Frame = `+{Status}\r\n`
Answers -> Frame = `*{Answers -> Length}\r\n{Answers -> Frames}`
List(Answer) -> Frames = Answer -> Frame
List.1 -> Joined(List.2) -> Frames = List.1 -> Frames -> Joined(List.2 -> Frames)
Answer -> Frame -> Answer = Ok(Answer)
Frame -> Answer = Err(Broken())
```

What comes from the network may stop too early, which is no mistake. One
more law tells the beginning of a `Frame` from a wrong one:

```
Answer -> Frame -> Substring(From(1) * Int -> To) -> Frame -> Answer
    = Int -> Lt(Answer -> Frame -> Length) -> (
        * False => Result<Answer, Unread> { Answer -> Ok }
        * True => Result<Answer, Unread> { Unfinished() -> Err }
    )
```

Where a text ends has to be known without what follows it: a line needs
a type without line ends, and a text of any bytes needs its length.

The other way round, a number is written from how it is read, digit by
digit:

```
Digits(`{IntDigit}`) = IntDigit -> Difference(48)
Digits(`{IntDigits}{IntDigit}`) = IntDigits -> Digits -> Product(10) -> Sum(IntDigit -> Difference(48))
Int(`{IntDigits}`) = Ok(IntDigits -> Digits)
Int(`-{IntDigits}`) = Ok(0 -> Difference(IntDigits -> Digits))
Int -> String -> Int = Ok(Int)
```

The last law is all that `int.can` says of `Int -> String`. The base, the
digits and the sign come from the others. `7` and `007` are read alike,
and the shorter is written. One more law asks for a length, and gives
`007`:

```
Int -> Padded(Width) -> Int = Ok(Int)
Int -> Padded(Width) -> Length -> Ge(Width) = True()
```

The text may also have several shapes, each a sum of digits with their
own bytes. In `utf8.can` they are the three lengths of a character:

```
CodePoint(`{Utf8Single}`) = Some(Utf8Single)
CodePoint(`{Utf8LeadOfTwo}{Utf8Next}`) = Some(Utf8LeadOfTwo -> Difference(192) -> Product(64) -> Sum(Utf8Next -> Difference(128)))
CodePoint -> Utf8 -> CodePoint = Some(CodePoint)
```

Every value has to have a text, and only one of the shortest length.
Otherwise the file is refused.

A long text is written block by block. The laws say what a few bytes
give before the rest, and what the last ones give when a block is not
full. Here `Block` writes a number in base 64, as above:

```
Encoded("") = ""
Encoded(`{Byte.1}{Byte.2}{Byte.3}{String}`) = `{Byte.1 -> Product(65536) -> Sum(Byte.2 -> Product(256)) -> Sum(Byte.3) -> Number -> Block(Width(4))}{String -> Encoded}`
Encoded(`{Byte.1}{Byte.2}`) = `{Byte.1 -> Product(1024) -> Sum(Byte.2 -> Product(4)) -> Number -> Block(Width(3))}=`
Encoded(`{Byte}`) = `{Byte -> Product(16) -> Number -> Block(Width(2))}==`
String -> Encoded -> Decoded = Ok(String)
```

The last law is all there is to say of the decoder. It accepts what
`Encoded` writes and nothing else, and says where another text goes
wrong. An end that could be taken for a block is refused.

## The image of the parts

A function over a text or a list may be known by what it gives for one
entry and for two parts put together.

```
Byte -> String -> Lowercased = Byte -> LowercasedByte
String.1 -> Joined(String.2) -> Lowercased = String.1 -> Lowercased -> Joined(String.2 -> Lowercased)
```

The body halves the text. The same laws with the two sides exchanged
give `reverse`. A law may also describe where a value is found, and a
text of which nothing says so gives `False()`:

```
String.1 -> Joined(String.2) -> StartsWith(String.1) = True()
```

## The greatest value that obeys

A constructor may return the greatest `Int` for which something holds,
or the least. One law says what the answer obeys, one that every greater
value fails, two bound the search, and the last says what to give when
no value obeys.

```
Year -> Ge(0) = True()
Year -> Le(Days -> Quotient(365)) = True()
Days -> Year -> YearStart -> Le(Days) = True()
Year -> YearStart -> Le(Days) -> Not -> Or(Days -> Year -> Ge(Year)) = True()
Days -> Year = 0
```

The compiler tries the values in order. Here it sees from the law of
`YearStart` that a later year never starts earlier, and halves the range
instead. Without the fourth law several years would obey and the file is
refused. `Month`, the place where `Split` cuts, the quotient of two large
integers and the shortest decimal of a `Float` are found this way.

## A view of a type

A recursive type is known by the list it stands for. The laws of `Map`
give the entries of `Empty` and of `Node`, say that they ascend and that
two heights differ by at most one, and define each operation on that
list:

```
Map -> Remove(Remove) -> Entries = Map -> Entries -> Filter((Entry) => Bool { Entry.Key -> Ne(Remove) })
```

No law mentions a rotation. The compiler searches for a body, invents
the helpers it needs, proves the result for trees of every size and then
runs it on real ones. A body ships when both agree.

Large integers have a view too. `limbs.can` says what a list of digits
in base 2^30 is worth, and that the worth of a sum is the sum of the
worths. In these laws an `Int` has no bound. Carries follow, and so does
the quotient, the greatest number that goes into another:

```
Limbs -> LimbsFloor(LimbsDivisor) -> Product(LimbsDivisor -> LimbsValue) -> Le(Limbs -> LimbsValue) = True()
```

A power is known by the power of a sum:

```
FloatExponent(0) -> FloatPower = 1.0
FloatExponent(1) -> FloatPower = 2.0
0 -> Difference(1) -> FloatExponent -> FloatPower = 0.5
FloatExponent.1 -> Sum(FloatExponent.2) -> FloatExponent -> FloatPower
    = FloatExponent.1 -> FloatPower -> Product(FloatExponent.2 -> FloatPower)
```

The compiler halves the exponent, and knows that such a power only
rises. The exponent of a `Float` is then the least one that keeps the
number under a power, found by halving too.

## Definitions

A law may also give the value outright, by cases if need be:

```
False() -> And(Bool.2) = False()
True() -> And(Bool.2) = Bool.2
```

Every case has to be covered once, and a law that only repeats itself is
refused. This is a definition: the compiler has nothing to find.

A definition may say what comes first and leave the rest to itself. This
one splits a text at each separator:

```
Separator -> Scanned(Position * String)
    = Separator -> Cut(Position * String) -> (
        * 0 => Scanned { List(String -> Substring(Position -> From * String -> Length -> To)) -> Scanned }
        * Int => Scanned {
            List(String -> Substring(Position -> From * Int -> Difference(1) -> To))
                -> Joined(Separator -> Scanned(Int -> Sum(Separator -> Length) -> Position * String))
                -> Scanned
        }
    )
```

The order in which lists are joined does not matter, so the compiler
hands the pieces found so far to the next step and adds each one at
their end. A long list needs neither a deep stack nor a copy per piece.

## What is found and what is written

The prelude has 207 constructors of its own and none has a body. The
bodies of 100 are found from laws of the kinds above. The other 107 are
definitions. Some have nothing to find, such as `Ne` as the opposite of
`Eq` or a call to the host. Others are as short as any law we know for
them: the point of a `Float` goes between its first digits and the rest,
and saying so by reading the text back takes more words.

`canon doc packages/canon` shows the laws beside the bodies found.

## What is trusted

A body found for a view of a type is checked by a proof separate from
the search. The readers of texts and the balanced recursions are correct
by the way they are built, and tests compare them with independent
programs. The compiler still has to translate the body correctly, as for
any Canon program.
