//! What `canonc` finds from the laws of a file, for the programs of `tests/`
//! and the files below: the refusal of a declaration, or a program, of which
//! `solved_corpus.txt` keeps the key. `src/prelude_laws.txt` has the prelude's.

use canon::{
    codegen::canonc::said,
    laws::{by_type, key, question},
    settled::settled,
    syntax,
};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// Programs that the files do not say: one for each refusal, and forms that
/// no file has.
const SAID: &[&str] = &[
    r#"Price & Prices -> Cheaper

Cheaper = Prices
Price = Int
Prices = Prices(Price)
"#,
    r#"Int -> Small | Nothing

Small = Int where 9 <= Small & Small <= 1
"#,
    r#"Int -> Small | Nothing

Small = Int where Small > 3 & Small < 9 & Small != 5
"#,
    r#"Int -> Small | Nothing

Small = Int where Small > 9223372036854775807
"#,
    r#"Int -> Small | Nothing

Small = Int
"#,
    r#"Int -> Small | NotSmall
  Small >= 3

NotSmall = Text
Small = Int
"#,
    r#"Int -> Small | NotSmall
  NotSmall = "{Int} is too small"
  Small >= 3

NotSmall = Text
Small = Int
"#,
    r#"List(T) -> Twice(T)
  Twice(List(T)) = List(T)

Twice(T) = List(T)
"#,
    r#"List(T) -> Twice(T)
  Twice(List 1 then List 2) = Twice(List 1) then Twice(List 2)

Twice(T) = List(T)
"#,
    r#"List(T) -> Twice(T)
  Twice(List 1 then List 2) = Twice(List 1) then Twice(List 2)
  Twice(List(T)) = List(T)

Twice(T) = List(T)
"#,
    r#"List(T) -> Twice(T)
  Twice(List()) = List(1)
  Twice(List 1 then List 2) = Twice(List 1) then Twice(List 2)
  Twice(List(T)) = List(T)

Twice(T) = List(T)
"#,
    r#"List(T) -> Twice(T)
  Twice(List) = Twice(List)

Twice(T) = List(T)
"#,
    r#"List(T) -> Twice(T)
  Twice(List 1 then List 2) = Twice(List 1) then List 2
  Twice(List(T)) = List(T)

Twice(T) = List(T)
"#,
    r#"Each(T & U) = (T -> U)

Each(T & U) & List(T) -> List(U)
  List(Each & (List 1 then List 2)) = List(Each & List 2) then List(Each & List 1)
  List(Each & List(T)) = List(Each(T))
"#,
    r#"List(T) -> Ranked(T) where Order(T)
  Ascending(Ranked(List))

Ranked(T) = List(T)
"#,
    r#"List(T) -> Ranked(T) where Order(T)
  Ties(Tied & Ranked(List)) = Ties(Tied & List)

Ranked(T) = List(T)
Tied(T) = T
"#,
    r#"List(T) -> Ranked(T) where Order(T)
  Ascending(Ranked(List))
  Ties(Tied & Ranked(List)) = Ties(Tied & List)

Ranked(T) = List(T)
Tied(T) = T
"#,
    r#"Holds = Bool

Text 1 & Text 2 -> Holds
  Holds("{Text 1}{Text 2}" & Text 3) = True
"#,
    r#"Holds = Bool
Needle = Text

Needle & Text -> Holds
  Holds(Needle & "{Text}{Needle}") = True
"#,
    r#"Holds = Bool
Needle = Text

Needle & Text -> Holds
  Holds(Needle & "{Text 1}{Needle}{Text 2}") = True
"#,
    r#"Float -> Slice | Nothing

Slice = Float where 0.0 <= Slice <= 1.5
"#,
    r#"Float -> Slice | Nothing

Slice = Float where 2.0 <= Slice <= 1.5
"#,
    r#"Float -> Slice | Nothing

Slice = Float where Slice > 0.5
"#,
    r#"Float -> NotSlice | Slice
  NotSlice = "{Float} is no share"
  Slice >= 0.5

NotSlice = Text
Slice = Float
"#,
    r#"Digits = List(Int)

Digits -> Worth
  Worth(Digits = (Int then Digits)) = Int + Worth(Digits)
  Worth(Digits = List()) = 0

Worth = Int
"#,
    r#"Digits = List(Int)

Digits -> Worth
  Worth(Digits = (Int then Digits)) = Int * 2 + Worth(Digits) * 10
  Worth(Digits = List()) = 0

Worth = Int
"#,
    r#"Digits = List(Int)

Digits -> Worth
  Worth(Digits = (Int then Digits)) = Quotient(Int & 2)
  Worth(Digits = List()) = 0

Worth = Int
"#,
    r#"Digits = List(Int)

Digits -> Worth
  Worth(Digits = (Int then Digits)) = Int + Worth(Digits) * 10
  Worth(Digits = List()) = 1

Worth = Int
"#,
    r#"Digits = List(Int)

Digits -> Worth
  Worth(Digits = (Int then Digits)) = Int + Worth(Digits) * 10
  Worth(Digits = List()) = 0

Worth = Int
"#,
    r#"Digits = List(Int)

Digits & More -> Digits

Digits -> Worth
  Worth(Digits = (Digits then Int)) = Int + Worth(Digits) * 7
  Worth(Digits = List()) = 0
  Worth(Digits(Digits & More)) = Worth(Digits) + Worth(More)

More = Digits
Worth = Int
"#,
    r#"Digits = List(Int)

Digits & Less -> Digits

Digits -> Worth
  Worth(Digits = (Int then Digits)) = Int + Worth(Digits) * 10
  Worth(Digits = List()) = 0
  Worth(Digits(Digits & Less)) = Worth(Digits) - Worth(Less)

Less = Digits
Worth = Int
"#,
    r#"Growth = Int
Turns = Int

Turns -> Growth
  Growth(Turns = 0) = 1
  Growth(Turns = 1) = 2
  Growth(Turns = Turns 1 + Turns 2) = Growth(Turns 1) * Growth(Turns 2)
"#,
    r#"Digits = List(Int)

Digits & Twist -> Digits

Digits -> Worth
  Worth(Digits = (Int then Digits)) = Int + Worth(Digits) * 10
  Worth(Digits = List()) = 0
  Worth(Digits(Digits & Twist = 0)) = Worth(Digits)
  Worth(Digits(Digits & Twist = Twist + 1)) = Worth(Digits(Digits & Twist)) + 3

Twist = Int where Twist >= 0
Worth = Int
"#,
    r#"Digits = List(Int)

Digits -> Worth
  Worth(Digits = (Int then Digits)) = Int + Worth(Digits) * 10
  Worth(Digits = List()) = 0

Int -> Digits
  Worth(Digits(Int)) = Maximum(5 & 0)

Worth = Int
"#,
    r#"Int -> Root
  (Root * Root > Int | Root(Int) >= Root)
  Root <= 3037000499
  Root = 0
  Root >= 0
  Root(Int) * Root(Int) <= Int

Root = Int
"#,
    r#"Int -> Root
  (Root * Root > Int | Root(Int) >= Root)
  Root = 0
  Root >= 0
  Root(Int) * Root(Int) <= Int

Root = Int
"#,
    r#"Int -> Root
  Root <= 3037000499
  Root = 0
  Root >= 0
  Root(Int) * Root(Int) <= Int

Root = Int
"#,
    r#"Divisor = Int

Divisor & Int -> Sixth
  (Remainder(Sixth & Divisor) > Int | Sixth(Divisor & Int) >= Sixth)
  Remainder(Sixth(Divisor & Int) & Divisor) <= Int
  Sixth <= 1000
  Sixth = 0
  Sixth >= 0

Sixth = Int
"#,
    r#"Int -> Root
  (Root * Root > Int | Root(Int) >= Root)
  Root <= 3037000499
  Root <= 4
  Root = 0
  Root >= 0
  Root(Int) * Root(Int) <= Int

Root = Int
"#,
    r#"Ceil = Int

Int -> Ceil
  (Ceil * Ceil < Int | Ceil(Int) <= Ceil)
  Ceil <= 3037000499
  Ceil = 9
  Ceil >= 0
  Ceil(Int) * Ceil(Int) >= Int
"#,
    r#"Ceil = Int

Int -> Ceil
  (Ceil < Int | Ceil(Int) <= Ceil)
  Ceil <= 3037000499
  Ceil = 9
  Ceil >= 0
  Ceil(Int) * Ceil(Int) >= Int
"#,
    r#"Big = List(Int)

Big & BigDivisor -> BigFloor
  BigFloor <= 4294967295
  BigFloor = 0
  BigFloor >= 0
  BigFloor(Big & BigDivisor) * BigValue(BigDivisor) <= BigValue(Big)

Big & BigFactor -> Big

Big & BigPlus -> Big

Big & BigPower -> Big

Big & BigTimes -> Big

Big -> BigValue
  (BigFloor * BigValue(BigDivisor) > BigValue(Big) | BigFloor(Big & BigDivisor) >= BigFloor)
  BigValue(Big = (Big then Int)) = Int + BigValue(Big) * 7
  BigValue(Big = List()) = 0

Big 1 & Big 2 -> BigBelow
  BigBelow = (BigValue(Big 1) < BigValue(Big 2))

BigBelow = Bool
BigDivisor = Big
BigFactor = Big
BigFloor = Int
BigPlus = Big
BigPower = Int where BigPower >= 0
BigTimes = Int where 0 <= BigTimes <= 4294967295
BigValue = Int

Int -> Big
  BigValue(Big(Big & BigFactor)) = BigValue(Big) * BigValue(BigFactor)
  BigValue(Big(Big & BigPlus)) = BigValue(Big) + BigValue(BigPlus)
  BigValue(Big(Big & BigPower = 0)) = BigValue(Big)
  BigValue(Big(Big & BigPower = BigPower + 1)) = BigValue(Big(Big & BigPower)) * 10
  BigValue(Big(Big & BigTimes)) = BigValue(Big) * BigTimes
  BigValue(Big(Int)) = Maximum(Int & 0)
"#,
    r#"Int -> Letter | Nothing

Letter = Byte where 97 <= Letter <= 122

Text -> Word | Nothing
  Word("{Letter}") = "{Letter}"
  Word("{Word}{Letter}") = "{Word}{Letter}"

Word = Text
"#,
    r#"Int -> Letter | Nothing

Letter = Byte where 97 <= Letter <= 122

Text -> Word | Nothing
  Word("{Letter}{Word}") = "{Letter}{Word}"

Word = Text
"#,
    r#"Int -> Letter | Nothing

Letter = Byte where 97 <= Letter <= 122

Text -> Word | Nothing
  Word("") = ""
  Word("{Word}") = "{Word}"
  Word("{Word}{Letter}") = "{Word}{Letter}"

Word = Text
"#,
    r#"Couple = Text

Int -> Letter | Nothing

Letter = Byte where 97 <= Letter <= 122

Text -> Couple | Nothing
  Couple("{Word 1}{Word 2}") = "{Word 1}{Word 2}"

Text -> Word | Nothing
  Word("") = ""
  Word("{Word}{Letter}") = "{Word}{Letter}"

Word = Text
"#,
    r#"Int -> Letter | Nothing

Letter = Byte where 97 <= Letter <= 122

Text -> Word | Nothing
  Word("a") = "a"
  Word("ab") = "ab"

Word = Text
"#,
    r#"Text -> Weight
  Weight("") = 0
  Weight("{Text}{Byte}") = Weight(Text) + Byte

Weight = Int
"#,
    r#"Text -> Weight
  Weight("{Text}{Byte}") = Weight(Text) + Byte

Weight = Int
"#,
    r#"Text -> Weight
  Weight("") = 0
  Weight("{Byte}{Text}") = Weight(Text) * 3 + Byte

Weight = Int
"#,
    r#"Int -> Letter | Nothing

Letter = Byte where 97 <= Letter <= 122

Misfit = Text

Text -> Word | Misfit
  Misfit = "{Text} is no word"
  Word("") = ""
  Word("{Word}{Letter}") = "{Word}{Letter}"

Word = Text
"#,
    r#"Pair = Text

Text -> Pair | Nothing
  Pair("({Text})") = "({Text})"
"#,
    r#"Stripped = Text

Text -> Stripped
  Stripped(" {Text}") = Stripped(Text)
  Stripped("") = ""
"#,
    r#"Blank = Byte where Blank = 32

Int -> Blank | Nothing

Stripped = Text

Text -> Stripped
  Stripped("{Blank}{Text}") = Stripped(Text)
  Stripped(Text) = Text
"#,
    r#"Shout = Text

Text -> Shout | Nothing
  Shout("a{Shout}") = "a{Shout}"
  Shout("b{Shout}") = "b{Shout}"
"#,
    r#"Echo = Text

Text -> Echo | Nothing
  Echo("") = ""
  Echo("a{Echo}a") = "a{Echo}a"
"#,
    r#"Int -> Letter | Nothing

Letter = Byte where 97 <= Letter <= 122

Name = Text

Tail = Text

Text -> Name | Nothing
  Name("{Letter}{Tail}") = "{Letter}{Tail}"

Text -> Tail | Nothing
  Tail("") = ""
  Tail("{Tail}{Letter}") = "{Tail}{Letter}"
"#,
    r#"Amount = Int

Digit = Byte where 48 <= Digit <= 57

Int -> Digit | Nothing

Text -> Amount | Nothing
  Amount("{Amount}{Digit}") = Amount * 10 + (Digit - 48)
  Amount("{Digit}") = Digit - 48
  Amount("-{Amount}") = 0 - Amount
"#,
    r#"Mood = Glad | Sad

Text -> Mood | Nothing
  Mood("glad") = Glad
  Mood("gladly") = Sad
"#,
    r#"Mood = Glad | Sad

Text -> Mood | Nothing
  Mood("glad") = Glad
  Mood("{Text}") = Sad
"#,
    r#"Int -> OctalDigit | Nothing

OctalDigit = Byte where 48 <= OctalDigit <= 55
OctalDigits = Text

OctalDigits -> OctalWorth
  OctalWorth(OctalDigits = "{OctalDigits}{OctalDigit}") = OctalWorth(OctalDigits) * 8 + (OctalDigit - 47)
  OctalWorth(OctalDigits = "{OctalDigit}") = OctalDigit - 47

OctalWorth = Int

Text -> OctalDigits | Nothing
  OctalDigits("{OctalDigits}{OctalDigit}") = "{OctalDigits}{OctalDigit}"
  OctalDigits("{OctalDigit}") = "{OctalDigit}"
"#,
    r#"Int -> OctalDigit | Nothing

OctalDigit = Byte where 48 <= OctalDigit <= 55
OctalDigits = Text

OctalDigits -> OctalWorth
  OctalWorth(OctalDigits = "{OctalDigits}{OctalDigit}") = OctalWorth(OctalDigits) * 10 + (OctalDigit - 48)
  OctalWorth(OctalDigits = "{OctalDigit}") = OctalDigit - 48

OctalWorth = Int

Text -> OctalDigits | Nothing
  OctalDigits("{OctalDigits}{OctalDigit}") = "{OctalDigits}{OctalDigit}"
  OctalDigits("{OctalDigit}") = "{OctalDigit}"
"#,
    r#"Int -> OctalDigit | Nothing

OctalDigit = Byte where 48 <= OctalDigit <= 55
OctalDigits = Text

OctalDigits -> OctalWorth
  OctalWorth(OctalDigits = "{OctalDigits}{OctalDigit}") = OctalWorth(OctalDigits) * 8 + (OctalDigit - 48)

OctalWorth = Int

Text -> OctalDigits | Nothing
  OctalDigits("{OctalDigits}{OctalDigit}") = "{OctalDigits}{OctalDigit}"
  OctalDigits("{OctalDigit}") = "{OctalDigit}"
"#,
    r#"Int -> OctalDigit | Nothing

OctalDigit = Byte where 48 <= OctalDigit <= 55
OctalDigits = Text

OctalDigits -> OctalWorth
  OctalWorth(OctalDigits = "{OctalDigits}{OctalDigit}") = OctalWorth(OctalDigits) * 8 + (OctalDigit - 48)
  OctalWorth(OctalDigits = "{OctalDigit}") = 3

OctalWorth = Int

Text -> OctalDigits | Nothing
  OctalDigits("{OctalDigits}{OctalDigit}") = "{OctalDigits}{OctalDigit}"
  OctalDigits("{OctalDigit}") = "{OctalDigit}"
"#,
    r#"Int -> OctalDigit | Nothing

OctalDigit = Byte where 48 <= OctalDigit <= 55
OctalDigits = Text

OctalDigits -> OctalWorth
  OctalWorth(OctalDigits = "{OctalDigits}{OctalDigit}") = (OctalDigit - 48) * 8 + OctalWorth(OctalDigits)
  OctalWorth(OctalDigits = "{OctalDigit}") = OctalDigit - 48

OctalWorth = Int

Text -> OctalDigits | Nothing
  OctalDigits("{OctalDigits}{OctalDigit}") = "{OctalDigits}{OctalDigit}"
  OctalDigits("{OctalDigit}") = "{OctalDigit}"
"#,
    r#"Column = Text
ColumnByte = Byte where 32 <= ColumnByte <= 255 & ColumnByte != 44
Columns = List(Column)

Int -> ColumnByte | Nothing

Line = Text

Line -> Columns
  Columns(Line = "{Column}") = List(Column)
  Columns(Line = "{Column},{Line}") = Columns(Line) then Column

Text -> Column | Nothing
  Column("") = ""
  Column("{ColumnByte}{Column}") = "{ColumnByte}{Column}"

Text -> Line | Nothing
  Line("{Column}") = "{Column}"
  Line("{Column},{Line}") = "{Column},{Line}"
"#,
    r#"Column = Text
ColumnByte = Byte where 32 <= ColumnByte <= 255 & ColumnByte != 44
Columns = List(Column)

Int -> ColumnByte | Nothing

Line = Text

Line -> Columns
  Columns(Line = "{Column}") = List(Column)
  Columns(Line = "{Column},{Line}") = Columns(Line)

Text -> Column | Nothing
  Column("") = ""
  Column("{ColumnByte}{Column}") = "{ColumnByte}{Column}"

Text -> Line | Nothing
  Line("{Column}") = "{Column}"
  Line("{Column},{Line}") = "{Column},{Line}"
"#,
    r#"Column = Text
ColumnByte = Byte where 32 <= ColumnByte <= 255 & ColumnByte != 44
Columns = List(Column)

Int -> ColumnByte | Nothing

Line = Text

Line -> Columns
  Columns(Line = "{Column}") = List()
  Columns(Line = "{Column},{Line}") = Column then Columns(Line)

Text -> Column | Nothing
  Column("") = ""
  Column("{ColumnByte}{Column}") = "{ColumnByte}{Column}"

Text -> Line | Nothing
  Line("{Column}") = "{Column}"
  Line("{Column},{Line}") = "{Column},{Line}"
"#,
    r#"Column = Text
ColumnByte = Byte where 32 <= ColumnByte <= 255
Columns = List(Column)

Int -> ColumnByte | Nothing

Line = Text

Line -> Columns
  Columns(Line = "{Column}") = List(Column)
  Columns(Line = "{Column},{Line}") = Column then Columns(Line)

Text -> Column | Nothing
  Column("") = ""
  Column("{ColumnByte}{Column}") = "{ColumnByte}{Column}"

Text -> Line | Nothing
  Line("{Column}") = "{Column}"
  Line("{Column},{Line}") = "{Column},{Line}"
"#,
    r#"Column = Text
ColumnByte = Byte where 32 <= ColumnByte <= 255 & ColumnByte != 44
Columns = List(Column)

Int -> ColumnByte | Nothing

Line = Text

Line -> Columns
  Columns(Line = "{Column},{Line}") = Column then Columns(Line)

Text -> Column | Nothing
  Column("") = ""
  Column("{ColumnByte}{Column}") = "{ColumnByte}{Column}"

Text -> Line | Nothing
  Line("{Column}") = "{Column}"
  Line("{Column},{Line}") = "{Column},{Line}"
"#,
    r#"Column = Text
ColumnByte = Byte where 32 <= ColumnByte <= 255 & ColumnByte != 44
Columns = List(Column)

Int -> ColumnByte | Nothing

Line = Text

Line -> Columns
  Columns(Line = "{Column}") = List(Column)
  Columns(Line = "{Column},{Line}") = Column then Columns(Line)

Text -> Column | Nothing
  Column("") = ""
  Column("{ColumnByte}{Column}") = "{Column}{ColumnByte}"

Text -> Line | Nothing
  Line("{Column}") = "{Column}"
  Line("{Column},{Line}") = "{Column},{Line}"
"#,
];

fn can_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("a directory").flatten() {
        let path = entry.path();
        if path.is_dir() {
            can_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "can") {
            out.push(path);
        }
    }
}

/// Files with a piece of their laws written otherwise: the file, the piece and
/// what stands for it.
const ALTERED: &[(&str, &str, &str)] = &[
    ("../../../packages/canon/src/map.can", "Height(Right(Node))) + 1", "Height(Right(Node)))"),
    ("../../../packages/canon/src/map.can", "Ascending(Keys(Map))\n    & ", ""),
    ("../../../packages/canon/src/map.can", "Distinct(Keys(Map))\n    & ", ""),
    ("../../../packages/canon/src/map.can", "    & Height(Left(Node)) <= Height(Right(Node)) + 1\n", ""),
    ("../../../packages/canon/src/map.can", "then Entry(Key(Node) & Value(Node)) then", "then"),
    ("../../../packages/canon/src/map.can", "then Entries(Right(Node))", "then Entries(Left(Node))"),
    ("../../../packages/canon/src/map.can", "Node(K & V) = Height & ", "Node(K & V) = "),
    ("../../../packages/canon/src/map.can", "  Entries(Removed(K & Map)) = Filtered(Entries(Map) & Test = (Entry -> Bool = Key(Entry) != K))", "  Entries(Removed(K & Map)) = Entries(Removed(K & Map))"),
    ("../../../packages/canon/src/map.can", "  Entries(Removed(K & Map)) = Filtered(Entries(Map) & Test = (Entry -> Bool = Key(Entry) != K))", "  Entries(Removed(K & Map)) = Entries(Map) then Entries(Map)"),
    ("../../../packages/canon/src/map.can", "    = Filtered(Entries(Map) & Test = (Entry -> Bool = Key(Entry) < Key))\n        then Entry(Key & Value)\n        then Filtered(Entries(Map) & Test = (Entry -> Bool = Key(Entry) > Key))", "    = Entries(Map) then Entry(Key & Value)"),
    ("../../../packages/canon/src/map.can", "Height(Left(Node)) <= Height(Right(Node)) + 1\n    & Height(Right(Node)) <= Height(Left(Node)) + 1", "Height(Left(Node)) <= Height(Right(Node)) + 0\n    & Height(Right(Node)) <= Height(Left(Node)) + 0"),
    ("../../../packages/canon/src/set.can", "  Items(Absent) = List()\n", ""),
    ("../../../packages/canon/src/set.can", "  Distinct(Items(Set)) = True\n", ""),
    ("../../../packages/canon/src/set.can", "  Ascending(Items(Set)) = True\n", ""),
    ("../../../packages/canon/src/set.can", "where Order(T)\n  Items(Added", "\n  Items(Added"),
    ("../../../packages/canon/src/set.can", "Item(Present) then Items(Remaining(Present))", "Items(Remaining(Present)) then Item(Present)"),
    ("../../../packages/canon/src/set.can", "Item != T", "Item = T"),
    ("../../../packages/canon/src/set.can", "Items(Set) when Contains", "List() when Contains"),
    ("../shelf.can", "Title != Lifted", "Title < Lifted"),
    ("../shelf.can", "Contains(T & Titles(Shelf))", "Contains(T & Titles(Shelf)) = False"),
    ("tags.can", "  Items(Tags()) = List()\n", ""),
    ("tags.can", "Item(Present) then Items(Remaining(Present))", "Item(Present)"),
    ("heading.can", "\"west\"", "\"east\""),
    ("heading.can", "\"west\"", "\"{Text(North)}\""),
    ("heading.can", "Heading(Text(Heading)) = Heading", "Heading(\"\") = North"),
    ("octal.can", "Shift >= 0", "Shift <= 9"),
    ("octal.can", "Shift(Bits = \"\") = 0", "Shift(Bits = \"\") = 1"),
    ("octal.can", "  Length(Octet(Shift & Size)) >= Size\n", ""),
    ("pairs.can", "  PairsWritten(\"{Byte}\") = \"{Pair(PairNumber = Byte & PairWidth = 2)}.\"\n", ""),
    ("pairs.can", "PairsWritten(\"\") = \"\"", "PairsWritten(\"{Byte 1}{Byte 2}\") = \"\""),
    ("pairs.can", "PairWidth = 4", "PairWidth = 3"),
    ("pairs.can", "PairWidth = 2)}.", "PairWidth = 4)}"),
    ("pairs.can", "PairWidth = 2)}.", "PairWidth = 2)}"),
    ("pairs.can", "* 256", "* 128"),
    ("pairs.can", "PairNumber = Byte & PairWidth = 2)}.", "PairNumber = 7 & PairWidth = 2)}."),
    ("pairs.can", "PairsRead | PairsFailure\n  PairsRead(", "PairsRead | Nothing\n  PairsRead("),
    ("shade.can", "<= 271", "<= 272"),
    ("shade.can", "  Shade(\"#{Hex}\") =", "  Shade(\"0{Hex 1}{Hex 2}\") = HexWorth(Hex 1) * 16 + HexWorth(Hex 2) + 16\n  Shade(\"#{Hex}\") ="),
    ("version.can", "{Patch(Version)}", "{Minor(Version)}"),
    ("version.can", ".{Patch(Version)}", ""),
    ("version.can", ".{Minor(Version)}", "{Minor(Version)}"),
    ("version.can", "Patch = Int", "Patch = Text"),
    ("version.can", "Patch = Int", "Patch = Bool"),
    ("version.can", "{Patch(Version)}", "{Patch(Version) + 1}"),
    ("../wire/answer.can", "\"${Length(Blob)}\\r\\n{Blob}\\r\\n\"", "\"${Length(Blob)}{Blob}\""),
    ("../wire/answer.can", "\"${Length(Blob)}\\r\\n{Blob}\\r\\n\"", "\"${Length(Blob)}\\r\\n{Blob}\""),
    ("../wire/answer.can", "\"${Length(Blob)}\\r\\n{Blob}\\r\\n\"", "\"${Blob}\\r\\n\""),
    ("../wire/answer.can", "$-1", "$3"),
    ("../wire/answer.can", "+{Status}\\r\\n", "+{Status}"),
    ("../wire/answer.can", "\":{Number}\\r\\n\"", "\"\""),
    ("../wire/answer.can", "  Unread = Broken\n", ""),
    ("../wire/answer.can", "To = Int)) = Unfinished\n    when Int < Length", "To = Int)) = Broken\n    when Int < Length"),
];

#[test]
fn canonc_finds_these_programs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let is_test = |path: &PathBuf| path.to_string_lossy().ends_with("_test.can");
    let mut beside = Vec::new();
    can_files(&root.join("packages/canon/src"), &mut beside);
    beside.retain(|path| !is_test(path));
    beside.sort();
    let mut files = Vec::new();
    let laws = root.join("tests/laws/package");
    beside.push(laws.join("letter.can"));
    for tree in ["laws", "checker/ok", "checker/fail", "runtime", "canon"] {
        can_files(&root.join("tests").join(tree), &mut files);
    }
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("solved_corpus");
    std::fs::create_dir_all(folder.join("said")).unwrap();
    for (at, said) in SAID.iter().enumerate() {
        let path = folder.join(format!("said/{at}.can"));
        std::fs::write(&path, said).unwrap();
        files.push(path);
    }
    for (at, (file, piece, other)) in ALTERED.iter().enumerate() {
        let said = std::fs::read_to_string(laws.join(file)).unwrap();
        assert!(said.contains(piece), "{file} does not say {piece}");
        let path = folder.join(format!("said/altered-{at}.can"));
        std::fs::write(&path, said.replace(piece, other)).unwrap();
        files.push(path);
    }
    files.sort();
    let trees: Vec<_> = beside
        .iter()
        .map(|path| {
            let text = std::fs::read_to_string(path).unwrap();
            (path, syntax::read(&text, 7).unwrap())
        })
        .collect();
    let module = |path: &PathBuf| {
        let text = std::fs::read_to_string(path).unwrap();
        let find = |name: &str| {
            let others = trees.iter().filter(|(other, _)| *other != path);
            others
                .flat_map(|(_, tree)| syntax::declaring(tree, name).cloned())
                .collect()
        };
        let mut module = settled(syntax::module(&text, 0, &find).ok()?);
        module.imports.clear();
        Some(module)
    };
    let near = by_type(beside.iter().filter_map(module).map(Rc::new));
    let mut asked = Vec::new();
    for path in &files {
        let Some(module) = module(path) else {
            assert!(!path.starts_with(&folder), "{path:?} is not read");
            continue;
        };
        if let Some(question) = question(&module, &|name| near.get(name).cloned()) {
            let base = [&root, &folder];
            let name = base.iter().rev().find_map(|b| path.strip_prefix(b).ok());
            asked.push((name.unwrap().display().to_string(), question));
        }
    }
    let next = AtomicUsize::new(0);
    let solve = || {
        let mut out = Vec::new();
        while let Some((name, question)) = asked.get(next.fetch_add(1, Relaxed)) {
            let found = said("solved", question.clone());
            let found = found.unwrap_or_else(|| panic!("canonc stopped on {name}"));
            let told = match found.starts_with('!') {
                true => found,
                false => key(&found),
            };
            out.push(format!("{name} {told}\n"));
        }
        out
    };
    let mut found: Vec<String> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..3).map(|_| s.spawn(solve)).collect();
        let each = threads.into_iter().flat_map(|t| t.join().unwrap());
        each.collect()
    });
    found.sort();
    let found = found.concat();
    let golden = root.join("tests/solved_corpus.txt");
    if std::env::var_os("CANON_UPDATE_FIXTURES").is_some() {
        std::fs::write(golden, found).unwrap();
        return;
    }
    let golden = std::fs::read_to_string(golden).unwrap();
    let mut otherwise = found.lines().zip(golden.lines()).filter(|(a, b)| a != b);
    assert_eq!(otherwise.next(), None, "told otherwise");
    assert_eq!(found.lines().count(), golden.lines().count());
}
