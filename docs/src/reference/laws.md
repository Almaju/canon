# Laws

The lines under a header are laws: each says something true of the answer,
for every input. The compiler finds a program that obeys them, or refuses
the file. The standard library is written this way, and so can any package.

A type name in a law stands for any value of that type, and `List 1`,
`List 2` for two of them. The [tour](../tour/stating-laws.md) has a first
example to run. This page goes through the kinds of law the compiler reads,
and says what it proves and what it takes your word for.

## The Condition of a Type

```canon
Int -> Percent | Nothing

Percent = Int where 0 <= Percent <= 100
```

The condition is the law of every `Percent`. Nothing is written under the
header: the condition already says when the answer is `Nothing`.

## The Shape of a Text

A text with holes says which texts belong to a type. A hole stands for
any text of its own type, and two holes of one type are numbered.

```canon
Column = Text
ColumnByte = Byte where 32 <= ColumnByte <= 255 & ColumnByte != 44
Columns = List(Column)

Int -> ColumnByte | Nothing

Line = Text

Line -> Columns
  Columns("{Column}") = List(Column)
  Columns("{Column},{Line}") = List(Column) then Columns(Line)

Text -> Column | Nothing
  Column("") = ""
  Column("{ColumnByte}{Column}") = "{ColumnByte}{Column}"

Text -> Line | Nothing
  Line("{Column}") = "{Column}"
  Line("{Column},{Line}") = "{Column},{Line}"
```

From these the compiler builds a reader that goes through the text
once. A text of no shape is `Nothing`. When the passage answers with a
refusal made of a text instead, the reader writes it: where it stopped,
and what it would have read there.

```text
Json("[1 2]")   expected `,` or `]` at 4
Int("12a")      expected `0` to `9` or the end at 3
```

Each choice has to follow from the next byte. Without `!= 44`,
a comma could belong to a column or end it, and the file is refused.
`json.can`, `int.can` and `http/url.can` are read this way.

A plain `Text` has two shapes that cover it: it is empty, or a text and
a byte. A number follows from any text:

```canon
Seed = Int

Text -> Seed
  Seed("") = 0
  Seed("{Text}{Byte}") = Seed(Text) * 31 + Byte
```

## The Inverse of Writing

One law makes a reader out of a writer:

```canon
Major = Int
Minor = Int
Patch = Int

Text -> Version | Nothing
  Version(Text(Version)) = Version

Version = Major & Minor & Patch

Version -> Text
  Text = "{Major(Version)}.{Minor(Version)}.{Patch(Version)}"
```

It accepts what some `Version` writes and nothing else, so `01.2.3` is
`Nothing`. A writer that gives two values the same text is refused.

A choice is written case by case, and read back in the same way. A text may
give the length of what follows, then hold any bytes, or that many
values one after the other. This is how a Redis server answers:

```text
Answer -> Frame
  Frame(Answers) = "*{Length(Answers)}\r\n{Frames(Answers)}"
  Frame(Blob) = "${Length(Blob)}\r\n{Blob}\r\n"
  Frame(Status) = "+{Status}\r\n"

Frame -> Answer | Unread
  Answer(Frame(Answer)) = Answer
  Unread = Broken

List(Answer) -> Frames
  Frames(List 1 then List 2) = "{Frames(List 1)}{Frames(List 2)}"
  Frames(List(Answer)) = Frame(Answer)
```

What comes from the network may stop too early, which is no mistake. Two
more laws tell the beginning of a `Frame` from a wrong one:

```text
  Answer(Frame = Substring(Frame(Answer) & From = 1 & To = Int)) = Answer
    when Int >= Length(Frame(Answer))
  Answer(Frame = Substring(Frame(Answer) & From = 1 & To = Int)) = Unfinished
    when Int < Length(Frame(Answer))
```

Where a text ends has to be known without what follows it: a line needs
a type without line ends, and a text of any bytes needs its length.

The other way round, a number is written from how it is read, digit by
digit. This is in `int.can`:

```canon
IntDigits -> Digits
  Digits(IntDigits = "{IntDigits}{IntDigit}") = Digits(IntDigits) * 10 + (IntDigit - 48)
  Digits(IntDigits = "{IntDigit}") = IntDigit - 48
```

```canon
Int -> Text
  Int(Text(Int)) = Int
```

This one law is all it says of `Int -> Text`. The base, the digits and the
sign come from the others. `7` and `007` are read alike, and the shorter is
written. A text worth more than an `Int` holds is read as any other text,
here a `MalformedInt`. `Padded` has one more law, which asks for a length,
and gives `007`.

The text may also have several shapes, each a sum of digits with their
own bytes. In `utf8.can` they are the four lengths of a character:

```canon
CodePoint -> Utf8
  CodePoint(Utf8(CodePoint)) = CodePoint
```

```canon
Text -> CodePoint | Nothing
  CodePoint("{Utf8LeadOfFour}{Utf8Next 1}{Utf8Next 2}{Utf8Next 3}") = (Utf8LeadOfFour - 240) * 262144 + (Utf8Next 1 - 128) * 4096 + (Utf8Next 2 - 128) * 64
    + (Utf8Next 3 - 128)
  CodePoint("{Utf8LeadOfThree}{Utf8Next 1}{Utf8Next 2}") = (Utf8LeadOfThree - 224) * 4096 + (Utf8Next 1 - 128) * 64 + (Utf8Next 2 - 128)
  CodePoint("{Utf8LeadOfTwo}{Utf8Next}") = (Utf8LeadOfTwo - 192) * 64 + (Utf8Next - 128)
  CodePoint("{Utf8Single}") = Utf8Single
```

Every value has to have a text, and only one of the shortest length.
Otherwise the file is refused.

A long text is written block by block: the laws say what a few bytes
give before the rest, and what the last ones give when a block is not
full. The `encoding` package says so of base 64, and its decoder is one
law, the inverse of writing. An end that could be taken for a block is
refused.

## The Image of the Parts

A passage over a text or a list may be known by what it gives for one
element and for two parts put together.

```canon
Text -> Lowercased
  Lowercased("{Text 1}{Text 2}") = "{Lowercased(Text 1)}{Lowercased(Text 2)}"
  Lowercased(Text(Byte)) = LowercasedByte(Byte)
```

What the compiler finds halves the text. The same kind of law with the
parts exchanged gives `Reversed`:

```canon
List(T) -> Reversed(T)
  Reversed(List 1 then List 2) = Reversed(List 2) then Reversed(List 1)
  Reversed(List()) = List()
  Reversed(List(T)) = List(T)
```

The other inputs stay as they are, and an answer made of parts has the
laws of each part:

```canon
Large = List(Int)

List(Int) & Pivot -> Parts
  Large(Parts((List 1 then List 2) & Pivot))
    = Large(Parts(List 1 & Pivot)) then Large(Parts(List 2 & Pivot))
  Large(Parts(List() & Pivot)) = List()
  Large(Parts(List(Int) & Pivot)) = List() when Int < Pivot
  Large(Parts(List(Int) & Pivot)) = List(Int) when Int >= Pivot
  Small(Parts((List 1 then List 2) & Pivot))
    = Small(Parts(List 1 & Pivot)) then Small(Parts(List 2 & Pivot))
  Small(Parts(List() & Pivot)) = List()
  Small(Parts(List(Int) & Pivot)) = List() when Int >= Pivot
  Small(Parts(List(Int) & Pivot)) = List(Int) when Int < Pivot

Parts = Large & Small
Pivot = Int
Small = List(Int)
```

A law may also describe where a value is found, and a text of which
nothing says so gives `False`:

```canon
Text 1 & Text 2 -> Contains
  Contains("{Text 1}{Text 2}{Text 3}" & Text 2) = True

Text 1 & Text 2 -> EndsWith
  EndsWith("{Text 1}{Text 2}" & Text 2) = True

Text 1 & Text 2 -> StartsWith
  StartsWith("{Text 1}{Text 2}" & Text 1) = True
```

## One Element More

A law may say what one more element changes, at either end of a list:

```canon
List(T) -> Unique(T)
  Unique(List then T) = Unique(List) then T when Contains(T & List) = False
  Unique(List then T) = Unique(List) when Contains(T & List) = True
  Unique(List()) = List()

Unique(T) = List(T)
```

Or at both ends of a text, and then a text of one byte needs its law too:

```canon
Palindrome = Bool

Text -> Palindrome
  Palindrome("") = True
  Palindrome("{Byte 1}{Text}{Byte 2}") = False when Byte 1 != Byte 2
  Palindrome("{Byte 1}{Text}{Byte 2}") = Palindrome(Text) when Byte 1 = Byte 2
  Palindrome("{Byte}") = True
```

## A Sort

A sort ascends, and keeps in their order the elements that share a key:

```canon
List(Player) -> Ranking
  Ascending(Points(Ranking(List))) = True
  Filtered(Ranking(List) & Test = (Player -> Bool = Points(Player) = Points)) = Filtered(List & Test = (Player -> Bool = Points(Player) = Points))

Name = Text
Player = Name & Points
Points = Int
Ranking = List(Player)
```

## The Greatest Value That Obeys

A passage may answer the greatest `Int` for which something holds,
or the least. Here is the whole square root of an `Area`:

```canon
Area = Int

Area -> Root
  (Root * Root > Area | Root(Area) >= Root)
  Root <= Area
  Root = 0
  Root >= 1
  Root(Area) * Root(Area) <= Area

Root = Int
```

`Root(Area)` is the answer, and a bare `Root` any candidate. The last law
says what the answer obeys, and the first that every greater value fails.
Two bound the search, and `Root = 0` says what to
give when no value obeys. The compiler tries the values in order, or
halves the range when it sees from the laws that what holds of a value
holds of every smaller one.

Where what holds of a value holds of every smaller one, it is enough to say
that the next value fails:

```canon
Area = Int where Area >= 0

Area -> Root
  (Root(Area) + 1) * (Root(Area) + 1) > Area
  Root(Area) * Root(Area) <= Area
  Root(Area) >= 0

Int -> Area | Nothing

Root = Int
```

Without the law on greater values several roots would obey and the file is refused.
`Year`, `Month`, the place where `Split` cuts, the quotient of two large
integers and the shortest decimal of a `Float` are found this way.

## A View of a Type

A type that contains itself is known by the list it stands for. The laws of
`Map` give the entries of `Empty` and of `Node`, say that they ascend and
that two heights differ by at most one, and define each operation on that
list:

```canon
K & Map(K & V) -> Removed(K & V) where Order(K)
  Entries(Removed(K & Map)) = Filtered(Entries(Map) & Test = (Entry -> Bool = Key(Entry) != K))
```

No law mentions a rotation. The compiler searches for a program, invents
the helpers it needs, proves the result for trees of every size and then
runs it on real ones. It ships when both agree.

Large integers have a view too. `limbs.can` says what a list of digits
in base 2^30 is worth, and that the worth of a sum is the sum of the
worths. In these laws an `Int` has no bound. Carries follow, and so does
the quotient, the greatest number that goes into another:

```canon
Limbs & LimbsDivisor -> LimbsFloor
  (LimbsFloor * LimbsValue(LimbsDivisor) > LimbsValue(Limbs)
     | LimbsFloor(Limbs & LimbsDivisor) >= LimbsFloor)
  LimbsFloor <= 4294967295
  LimbsFloor = 0
  LimbsFloor >= 0
  LimbsFloor(Limbs & LimbsDivisor) * LimbsValue(LimbsDivisor) <= LimbsValue(Limbs)
```

A power is known by the power of a sum:

```canon
FloatExponent -> FloatPower
  FloatPower(FloatExponent = 0 - 1) = 0.5
  FloatPower(FloatExponent = 0) = 1.0
  FloatPower(FloatExponent = 1) = 2.0
  FloatPower(FloatExponent = FloatExponent 1 + FloatExponent 2) = FloatPower(FloatExponent 1) * FloatPower(FloatExponent 2)
```

The compiler halves the exponent, and knows that such a power only
rises. The exponent of a `Float` is then the least one that keeps the
number under a power, found by halving too.

## Definitions

A law may also give the answer outright, by cases if need be:

```canon
Chain = Link | Stop

Chain -> Len
  Len = 0 when Chain = Stop
  Len = Len(Next(Link)) + 1 when Chain = Link

Len = Int
Link = Next
Next = Chain
```

Where the inputs are choices, the cases may be said on the left. Two of
one type are told apart by their number:

```canon
(T | Nothing) & (T | Nothing) -> Alike
  Alike(Nothing & Nothing) = True
  Alike(Nothing & T) = False
  Alike(T & Nothing) = False
  Alike(T 1 & T 2) = (T 1 = T 2)

Alike = Bool
```

Every case has to be answered once, and a law that only repeats itself is
refused. This is a definition: the compiler has nothing to find.

A comparison of numbers may stand beside a definition. It is checked in
each case, from the bounds of the case, and refused when one breaks it:

```canon
Amount = Int

Amount -> Due
  Due <= Amount
  Due = Amount - 100 when Amount >= 500
  Due = Amount - 20 when 200 <= Amount < 500
  Due = Amount when Amount < 200

Due = Int
```

A definition may say what comes first and leave the rest to itself. This
one splits a text at each separator:

```canon
Position & Separator & Text -> Scanned
  Scanned
    = Substring(Text & From = Position & To = Cut(Separator & Position & Text) - 1)
        then Scanned(
               Separator
               & Position = Cut(Separator & Position & Text) + Length(Separator)
               & Text
             )
    when Cut(Separator & Position & Text) != 0
  Scanned = List(Substring(Text & From = Position & To = Length(Text)))
    when Cut(Separator & Position & Text) = 0
```

The order in which lists are joined does not matter, so the compiler
hands the pieces found so far to the next step and adds each one at
their end. A long list needs neither a deep stack nor a copy per piece.

## When the File Is Refused

A law that is missing, that contradicts another or that no solver reads
is an error of `canon check`, at the passage it leaves undefined.
There is no default answer.

| What the laws say | The error |
|---|---|
| a sort that ascends, and nothing of its content | ``missing `Ties`: [] and [a] both satisfy the order for [a]`` |
| a length for `Stop` and none for `Link` | `no law says what it gives` |
| a column whose bytes include the comma | `byte 44 may continue … or follow it` |
| `Quarter(Int) = Quarter(Int)` | `this law says nothing` |
| a square root, without the law on greater values | ``several `Root` may obey these laws, none says which`` |
| `Due <= Amount` beside `Due = Amount + 20` | ``other laws give `Due` already, and it does not follow from them`` |
| a kind of law not on this page | `cannot use this law; read here: …`, then the kind that is read there |

The last row is a limit of the compiler, and says nothing of the law.
State it as a definition.

## What Is Found and What Is Defined

The prelude has 207 passages of its own. What answers 100 of them is found
from laws of the kinds above. The other 107 are
definitions. Some have nothing to find, such as `Different` as the opposite
of `Same`, or a call to the host. Others are as short as any law we know for
them: the point of a `Float` goes between its first digits and the rest,
and saying so by reading the text back takes more words.

`canon doc packages/canon` shows the laws of each type.

## What Is Trusted

How sure an answer is depends on the kind of law it comes from:

- What is found for a **view** of a type is checked for every size by a
  proof separate from the search, then run on real collections.
- The **readers** of texts, the numbers and the balanced recursions are
  correct by the way they are built. Tests compare them with independent
  programs, which is not a proof.
- A **definition** is what you wrote. Nothing checks it but the
  comparisons beside it.

The compiler still has to translate what it found correctly, as for any
Canon program, and none of this leaves a certificate that another tool could
check.

## What Is Left to Test

A law replaces the tests that repeat it. A few are still worth writing:

- **An example per law**, because a law can be wrong or say less than
  you meant. The compiler proves that the program follows the law, and
  cannot know what you had in mind.
- **Definitions**, as any program.
- **The world**: the network, a database, a clock.

An example goes in a `*_test.can` file, where [`canon
test`](../tour/testing.md) runs it. Elsewhere it is refused, because
nothing would run it.
