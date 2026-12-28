# Branching Is One Law per Case

There is no `if`, no `else`, and no `switch`. A law may say when it
holds, and each case has its own line. A line can be read, moved or
deleted alone, and it stays true.

Every value must have exactly one answer. That is the entire point: add
a case to `Level` and every passage that forgot it stops compiling.
Delete the `Warn` line below and run it — the error tells you exactly
what is missing.

```canon,run
Level = Debug | Error | Warn

Level -> Line
  Line = "debug" when Level = Debug
  Line = "error" when Level = Error
  Line = "warn" when Level = Warn

Line = Text

Run -> Nothing ! Output
  ! new Output = old Output then Line(Level = Warn)
```

A value used several times has a line of its own, under its type:

```canon,run
Run -> Nothing ! Output
  ! new Output = old Output then Word then Length(Word)
  Word = Trimmed("  hello  ")

Word = Text
```
