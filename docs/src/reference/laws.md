# Laws

A constructor or a function without a body is defined by the equations of
its file.
A type name in an equation stands for any value of that type, and
`List.1`, `List.2` for two of them. The compiler finds a body that
obeys the equations, or refuses the file. The standard library is
written this way, and so can any package. A law may name any type
that its file could, imported ones too.

```canon
Percent = Int

Int => Option<Percent>

Percent -> ge(0) = True()
Percent -> le(100) = True()
```

`Percent(101)` is `None()`. Nobody wrote the test. A constructor that
returns a `Result` needs one more law, with its error for any other
number:

```
Int -> Percent = NotPercent(`{Int} is no percentage`) -> Err
```

A law is type checked like any body. An equation without a type name
in it is an ordinary [test](../tour/testing.md). The [tour](../tour/stating-laws.md)
has a first example to run, and the sections below go through the kinds
of law the compiler reads.

## The shape of a text

A text with holes says which texts belong to a type. A hole stands for
any text of its own type, and two holes of one type are numbered.

```canon
Column = String

ColumnByte = Byte

Columns = List<Column>

Line = String

String => Option<Column>

Int => Option<ColumnByte>

Line => Columns

String => Option<Line>

Column("") = Some("")
Column(`{ColumnByte}{Column}`) = Some(`{ColumnByte}{Column}`)
ColumnByte -> eq(44) = False()
ColumnByte -> ge(32) = True()
ColumnByte -> le(255) = True()
Columns(`{Column},{Line}`) = List(Column) -> joined(Line -> Columns)
Columns(`{Column}`) = List(Column)
Line(`{Column},{Line}`) = Some(`{Column},{Line}`)
Line(`{Column}`) = Some(`{Column}`)
```

From these the compiler builds a reader that goes through the text
once. A text of no shape is `None()`. When the constructor returns a
`Result`, the reader writes the error: where it stopped, and what it
would have read there.

```text
Json("[1 2]")   MalformedJson("expected `,` or `]` at 4")
Int("12a")      MalformedInt("expected `0` to `9` or the end at 3")
```

One more law gives another error, as the last arm of a dispatch would:
`String -> Rank = Unranked("no such rank") -> Err`.

Each choice has to follow from the next byte. Without the law on byte 44,
a comma could belong to a column or end it, and the file is refused.
`json.can`, `int.can` and `http/url.can` are read this way.

A `String` has no law, and two shapes cover it: it is empty, or a text and
a byte. A number follows from any text:

```canon
Seed = Int

String => Seed

Seed("") = 0
Seed(`{String}{Byte}`) = String
    -> Seed
    -> product(31)
    -> sum(Byte)
```

## The inverse of writing

One law makes a reader out of a writer:

```canon
Major = Int

Minor = Int

Patch = Int

Version = Major * Minor * Patch

Version => String

String => Option<Version>

Version -> String -> Version = Version -> Some
Version -> String = `{Version.Major}.{Version.Minor}.{Version.Patch}`
```

It accepts what some `Version` writes and nothing else, so `01.2.3` is
`None()`. A writer that gives two values the same text is refused.

A union is written by cases, and read back in the same way. A text may
give the length of what follows, then hold any bytes, or that many
values one after the other. This is how a Redis server answers:

```text
Blob -> Frame = `${Blob -> length}\r\n{Blob}\r\n`
Status -> Frame = `+{Status}\r\n`
Answers -> Frame = `*{Answers -> length}\r\n{Answers -> Frames}`
List(Answer) -> Frames = Answer -> Frame
List.1 -> joined(List.2) -> Frames = List.1 -> Frames -> joined(List.2 -> Frames)
Answer -> Frame -> Answer = Answer -> Ok
Frame -> Answer = Broken() -> Err
```

What comes from the network may stop too early, which is no mistake. One
more law tells the beginning of a `Frame` from a wrong one:

```text
Answer -> Frame -> substring(From(1) * Int -> To) -> Frame -> Answer
    = Int -> lt(Answer -> Frame -> length) -> (
        * False => Result<Answer, Unread> { Answer -> Ok }
        * True => Result<Answer, Unread> { Unfinished() -> Err }
    )
```

Where a text ends has to be known without what follows it: a line needs
a type without line ends, and a text of any bytes needs its length.

The other way round, a number is written from how it is read, digit by
digit. This is `int.can`:

```canon
Digits(`{IntDigits}{IntDigit}`) = IntDigits
    -> Digits
    -> product(10)
    -> sum(IntDigit -> difference(48))
Digits(`{IntDigit}`) = IntDigit -> difference(48)
Int -> Padded(Width) -> Int = Int -> Ok
Int -> Padded(Width) -> length -> ge(Width) = True()
Int -> String -> Int = Int -> Ok
Int(`-{IntDigits}`) = 0
    -> difference(IntDigits -> Digits)
    -> Ok
Int(`{IntDigits}`) = IntDigits
    -> Digits
    -> Ok
```

`Int -> String -> Int = Int -> Ok` is all it says of `Int -> String`. The
base, the digits and the sign come from the others. `7` and `007` are
read alike, and the shorter is written. A text worth more than an `Int`
holds is read as any other text, here a `MalformedInt`. `Padded` has one
more law, which asks for a length, and gives `007`.

The text may also have several shapes, each a sum of digits with their
own bytes. In `utf8.can` they are the three lengths of a character:

```canon
CodePoint -> Utf8 -> CodePoint = CodePoint -> Some
CodePoint -> ge(0) = True()
CodePoint -> le(65535) = True()
CodePoint(`{Utf8LeadOfThree}{Utf8Next.1}{Utf8Next.2}`) = Utf8LeadOfThree
    -> difference(224)
    -> product(4096)
    -> sum(Utf8Next.1 -> difference(128) -> product(64))
    -> sum(Utf8Next.2 -> difference(128))
    -> Some
CodePoint(`{Utf8LeadOfTwo}{Utf8Next}`) = Utf8LeadOfTwo
    -> difference(192)
    -> product(64)
    -> sum(Utf8Next -> difference(128))
    -> Some
CodePoint(`{Utf8Single}`) = Utf8Single -> Some
```

Every value has to have a text, and only one of the shortest length.
Otherwise the file is refused.

A long text is written block by block. The laws say what a few bytes
give before the rest, and what the last ones give when a block is not
full. The `encoding` package says so of base 64, where `Base64Block`
writes a number as above:

```text
Base64Encoded("") = ""
Base64Encoded(`{Byte.1}{Byte.2}`) = `{
    Byte.1
        -> product(1024)
        -> sum(Byte.2 -> product(4))
        -> Base64Number
        -> Base64Block(Base64Width(3))
}=`
Base64Encoded(`{Byte.1}{Byte.2}{Byte.3}{String}`) = `{
    Byte.1
        -> product(65536)
        -> sum(Byte.2 -> product(256))
        -> sum(Byte.3)
        -> Base64Number
        -> Base64Block(Base64Width(4))
}{String -> Base64Encoded}`
Base64Encoded(`{Byte}`) = `{Byte -> product(16) -> Base64Number -> Base64Block(Base64Width(2))}==`
String -> Base64Encoded -> Base64Decoded = String -> Ok
```

The last law is all there is to say of the decoder. It accepts what
`Base64Encoded` writes and nothing else, and says where another text goes
wrong. An end that could be taken for a block is refused.

## The image of the parts

A function over a text or a list may be known by what it gives for one
entry and for two parts put together.

```canon
Byte -> String -> lowercased = Byte -> LowercasedByte
Byte -> String -> uppercased = Byte -> UppercasedByte
String.1 -> joined(String.2) -> lowercased
    = String.1 -> lowercased -> joined(String.2 -> lowercased)
String.1 -> joined(String.2) -> uppercased
    = String.1 -> uppercased -> joined(String.2 -> uppercased)
```

The body halves the text. The same kind of law with the parts exchanged
gives `reverse`:

```canon
List() -> reverse = List()
List(T) -> reverse = List(T)
List.1 -> joined(List.2) -> reverse = List.2 -> reverse -> joined(List.1 -> reverse)
```

A law may also describe where a value is found, and a text of which
nothing says so gives `False()`:

```canon
String.1 -> joined(String.2) -> endsWith(String.2) = True()
String.1 -> joined(String.2) -> joined(String.3) -> contains(String.2) = True()
String.1 -> joined(String.2) -> startsWith(String.1) = True()
```

## The greatest value that obeys

A constructor or a function may return the greatest `Int` for which something holds,
or the least. Here is the whole square root of an `Area`:

```canon
Area = Int

Root = Int

Area => Root

Area -> Root -> product(Area -> Root) -> le(Area) = True()
Area -> Root = 0
Root -> ge(1) = True()
Root -> le(Area) = True()
Root -> product(Root) -> le(Area) -> not -> or(Area -> Root -> ge(Root)) = True()
```

The first law says what the answer obeys, and the last that every
greater value fails. Two bound the search, and the second says what to
give when no value obeys. The compiler tries the values in order, or
halves the range when it sees from the laws that what holds of a value
holds of every smaller one.

Without the last law several roots would obey and the file is refused.
`Year`, `Month`, the place where `Split` cuts, the quotient of two large
integers and the shortest decimal of a `Float` are found this way.

## A view of a type

A recursive type is known by the list it stands for. The laws of `Map`
give the entries of `Empty` and of `Node`, say that they ascend and that
two heights differ by at most one, and define each operation on that
list:

```canon
Map -> remove(K) -> Entries = Map -> Entries -> filter((Entry) => Bool { Entry.Key -> ne(K) })
```

No law mentions a rotation. The compiler searches for a body, invents
the helpers it needs, proves the result for trees of every size and then
runs it on real ones. A body ships when both agree.

Large integers have a view too. `limbs.can` says what a list of digits
in base 2^30 is worth, and that the worth of a sum is the sum of the
worths. In these laws an `Int` has no bound. Carries follow, and so does
the quotient, the greatest number that goes into another:

```canon
Limbs -> LimbsFloor(LimbsDivisor) -> product(LimbsDivisor -> LimbsValue) -> le(Limbs -> LimbsValue)
    = True()
Limbs -> LimbsFloor(LimbsDivisor) = 0
```

A power is known by the power of a sum:

```canon
FloatExponent(0) -> FloatPower = 1.0
FloatExponent(1) -> FloatPower = 2.0
FloatExponent.1 -> sum(FloatExponent.2) -> FloatExponent -> FloatPower
    = FloatExponent.1 -> FloatPower -> product(FloatExponent.2 -> FloatPower) -> FloatPower
```

The compiler halves the exponent, and knows that such a power only
rises. The exponent of a `Float` is then the least one that keeps the
number under a power, found by halving too.

## Definitions

A law may also give the value outright, by cases if need be:

```canon
Chain = Link + Stop

Len = Int

Link = Next

Next = Chain

Chain => Len

Link -> Len = Link.Next -> Len -> sum(1)
Stop() -> Len = 0
```

Every case has to be covered once, and a law that only repeats itself is
refused. This is a definition: the compiler has nothing to find.

A definition may say what comes first and leave the rest to itself. This
one splits a text at each separator:

```canon
Separator -> Scanned(Position * String)
    = Separator -> Cut(Position * String) -> (
        * 0 => Scanned {
            List(String -> substring(Position -> From * String -> length -> To)) -> Scanned
        }
        * Int => Scanned {
            List(String -> substring(Position -> From * Int -> difference(1) -> To))
                -> joined(
                    Separator -> Scanned(Int -> sum(Separator -> length) -> Position * String)
                )
                -> Scanned
        }
    )
```

The order in which lists are joined does not matter, so the compiler
hands the pieces found so far to the next step and adds each one at
their end. A long list needs neither a deep stack nor a copy per piece.

## When the file is refused

A law that is missing, that contradicts another or that no solver reads
is an error of `canon check`, at the declaration it leaves undefined.
There is no default body.

| What the laws say | The error |
|---|---|
| a sort that ascends, and nothing of its content | `missing Ties: [] and [a] both satisfy the order for [a]` |
| a length for `Stop()` and none for `Link` | `no law says what it returns for Link` |
| a column whose bytes include the comma | `byte 44 may continue ColumnRead or follow it` |
| `Int -> Quarter = Int -> Quarter` | `Int -> Quarter = Int -> Quarter says nothing` |
| a square root, without the law on greater values | `several values may obey … no law says which` |
| a kind of law not on this page | `no solver reads these laws` or `cannot use …` |

The last row is a limit of the compiler, and says nothing of the law.
State it as a definition, or give it a body.

## What is found and what is written

The prelude has 207 constructors and functions of its own, and none has
a body. The
bodies of 100 are found from laws of the kinds above. The other 107 are
definitions. Some have nothing to find, such as `ne` as the opposite of
`eq` or a call to the host. Others are as short as any law we know for
them: the point of a `Float` goes between its first digits and the rest,
and saying so by reading the text back takes more words.

`canon doc packages/canon` shows the laws of each type.

## What is trusted

How sure a body is depends on the kind of law it comes from:

- A body found for a **view** of a type is checked for every size by a
  proof separate from the search, then run on real collections.
- The **readers** of texts, the numbers and the balanced recursions are
  correct by the way they are built. Tests compare them with independent
  programs, which is not a proof.
- A **definition** is what you wrote. Nothing checks it against anything
  else.

The compiler still has to translate the body correctly, as for any Canon
program, and none of this leaves a certificate that another tool could
check.

## What is left to test

A law replaces the tests that repeat it. A few are still worth writing:

- **An example per law**, because a law can be wrong or say less than
  you meant. The compiler proves that the body follows the law, and
  cannot know what you had in mind.
- **Definitions**, as any body.
- **Effects**: the network, a database, a clock.

An example goes in a `*_test.can` file, where `canon test` runs it. In a
program, an equation that is no law is refused, because nothing would
run it.
