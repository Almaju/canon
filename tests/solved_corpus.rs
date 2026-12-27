//! What `canonc` finds from the laws of a file is what `canon` does, for the
//! prelude, the programs of `tests/` and the files below: the same program,
//! or the same refusal of the same declaration.

use canon::{
    ast::{Item, Module},
    error::CanonError,
    laws,
    packed::packed,
    settled::settled,
    syntax,
};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The files whose balanced trees take `canonc` more memory than it has.
const LEFT: &[&str] = &[
    "packages/canon/src/map.can",
    "tests/laws/agenda.can",
    "tests/laws/playlist.can",
];

/// Programs that the files do not say: one for each refusal, and forms that
/// no file has.
const SAID: &[&str] = &[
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

/// Programs, `beside`, then the ones whose types they may name.
const MAIN: &str = r#"Acquaintances & Archives & Solved & Unlawful from solved
Arrow & Cursor & ExprAt & HeadAt & ItemAt & Kind & Signature & Source from canonc
Equation & Packed & Statement & Statements & Tenor & Upshot from core

Acquaintances & Paths -> Verdicts | IoError
  Verdicts = "" when First(Paths) = Nothing
  Verdicts = "{Verdict(Acquaintances & Statements = Statements(Source = Text(Read(File = Text))))}\u0000{
    Verdicts(Acquaintances & Paths = Skipped(Paths & 1))
  }"
    when First(Paths) = Text

Acquaintances & Statements -> Verdict
  Verdict = "!{Rank(Unlawful)}:{Reproof(Unlawful)}"
    when Solved(Acquaintances & Statements) = Unlawful
  Verdict = "{Packed(Statements = Solved)};" when Solved(Acquaintances & Statements) = Solved

Answered = ExprAt
Asked = List(Text)

Cursor & Item & Source -> Lettered
  HeadAt = HeadAt(Cursor = Cursor + 1 & Source)
  Lettered = Item when Item = (Item without Signature)
  Lettered = Item(
    Signature = Signature(
      Arrow = Arrow(Arrow(Signature) & Parameters(HeadAt))
      & Named(HeadAt)
      & Operation(Signature)
    )
  )
    when Item = Signature

Cursor & Source & Statements -> StatementsAt
  Answered = ExprAt(Cursor(ExprAt) & Source)
  ExprAt = ExprAt(Cursor = Cursor + 1 & Source)
  ItemAt = ItemAt(Cursor & Source)
  StatementsAt = Statements when Kind(Cursor & Source) = ";"
  StatementsAt = StatementsAt(
    Cursor(ExprAt = Answered)
    & Source
    & Statements = (Statements then Statement(Equation(Tenor = Expr(ExprAt) & Upshot = Expr(ExprAt = Answered))))
  )
    when Kind(Cursor & Source) = "="
  StatementsAt = StatementsAt(
    Cursor(ItemAt)
    & Source
    & Statements = (Statements then Statement(Item = Lettered(Cursor & Item(ItemAt) & Source)))
  )
    when Kind(Cursor & Source) != ";" & Kind(Cursor & Source) != "="

Lettered = Item
Library = Archives
Paths = List(Text)

Paths -> Asked
  Asked = List() when First(Paths) = Nothing
  Asked = List() when First(Paths) = Text & Text = "beside"
  Asked = Text then Asked(Paths = Skipped(Paths & 1)) when First(Paths) = Text & Text != "beside"

Paths -> Library | IoError
  Library
    = List(Statements(Source = Text(Read(File = Text)))) then Library(Paths = Skipped(Paths & 1))
    when First(Paths) = Text
  Library = List() when First(Paths) = Nothing

Paths -> Told | IoError
  Asked = Asked(Paths)
  Told = Verdicts(
    Acquaintances = Acquaintances(Archives = Library(Paths = Skipped(Paths & Length(Asked) + 1)))
    & Paths = Asked
  )

Run -> 0 | 1 ! Environment & Output
  ! new Output = old Output then Told(Paths = Args(Environment))

Source -> Statements
  Statements = StatementsAt(Cursor = 1 & Source & Statements = List())

StatementsAt = Statements
Told = Text
Verdict = Text
Verdicts = Text
"#;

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

/// `canonc` with an entry that writes what it finds from the laws of a program.
fn built(root: &Path) -> PathBuf {
    let package = Path::new(env!("CARGO_TARGET_TMPDIR")).join("solved_corpus/canonc");
    let _ = std::fs::remove_dir_all(&package);
    let from = root.join("canonc/src");
    let mut files = Vec::new();
    can_files(&from, &mut files);
    files.retain(|path| !path.to_string_lossy().ends_with("_test.can"));
    for path in files {
        let to = package.join("src").join(path.strip_prefix(&from).unwrap());
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(&path, to).unwrap();
    }
    std::fs::write(package.join("src/main.can"), MAIN).unwrap();
    let mut canon = Command::new(env!("CARGO_BIN_EXE_canon"));
    let built = canon.arg("build").arg(&package).output().unwrap();
    assert!(built.status.success(), "{built:?}");
    package.join("build/canonc.wasm")
}

/// Files with a piece of their laws written otherwise: the file, the piece and
/// what stands for it.
const ALTERED: &[(&str, &str, &str)] = &[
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

fn written(folder: &Path, at: usize, module: &Module) -> PathBuf {
    std::fs::create_dir_all(folder).unwrap();
    let path = folder.join(format!("{at}.txt"));
    std::fs::write(&path, packed(module).expect("a program that packs")).unwrap();
    path
}

#[test]
fn canonc_finds_the_same_programs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let canonc = built(&root);
    let is_test = |path: &PathBuf| path.to_string_lossy().ends_with("_test.can");
    let mut beside = Vec::new();
    can_files(&root.join("packages/canon/src"), &mut beside);
    beside.retain(|path| !is_test(path));
    beside.sort();
    let mut files = beside.clone();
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
    files.retain(|path| !LEFT.iter().any(|left| path.ends_with(left)));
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
                .flat_map(|(_, tree)| syntax::declaring(tree, name))
                .collect()
        };
        let mut module = settled(syntax::module(&text, 0, &find).ok()?);
        module.imports.clear();
        for (at, item) in module.items.iter_mut().enumerate() {
            match item {
                Item::TypeDef(def) => def.span.line = at as u32 + 1,
                Item::Function(f) => f.span.line = at as u32 + 1,
            }
        }
        Some(module)
    };
    let known: std::collections::BTreeMap<_, _> = beside
        .iter()
        .filter_map(module)
        .flat_map(laws::types_of)
        .collect();
    let (mut asked, mut expected) = (Vec::new(), Vec::new());
    for path in &files {
        let Some(module) = module(path) else {
            assert!(!path.starts_with(&folder), "{path:?} is not read");
            continue;
        };
        let found = match laws::expand(&module, &|name| known.get(name).cloned()) {
            Ok(None) => continue,
            Ok(Some(found)) => packed(&found),
            Err(CanonError::CheckError { message, span }) => {
                Some(format!("!{}:{message}", span.line))
            }
            Err(error) => panic!("{path:?}: {error}"),
        };
        asked.push((path, written(&folder, asked.len(), &module)));
        expected.push(found.expect("a program that packs"));
    }
    let library = beside.iter().filter_map(module).enumerate();
    let library: Vec<_> = library
        .map(|(at, module)| written(&folder.join("beside"), at, &module))
        .collect();
    // A run never gives its memory back: a few files each.
    let mut said = Vec::new();
    for few in asked.chunks(16) {
        let ran = Command::new(env!("CARGO_BIN_EXE_canon"))
            .arg("run")
            .arg(&canonc)
            .args(few.iter().map(|(_, file)| file))
            .arg("beside")
            .args(&library)
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&ran.stderr);
        assert!(ran.status.success(), "{error}");
        let ran = String::from_utf8(ran.stdout).expect("utf-8");
        let found = ran.trim_end().split_terminator('\0').map(String::from);
        said.extend(found);
    }
    assert_eq!(said.len(), asked.len(), "one program for each file");
    let alike = said
        .iter()
        .zip(&expected)
        .map(|(said, found)| said == found);
    let otherwise = alike.zip(&asked).filter(|(is_alike, _)| !is_alike);
    let otherwise: Vec<_> = otherwise
        .map(|(_, (path, _))| path.strip_prefix(&root).unwrap_or(path).to_str().unwrap())
        .collect();
    assert!(otherwise.is_empty(), "told otherwise: {otherwise:?}");
}
