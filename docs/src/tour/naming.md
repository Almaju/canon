# A Value Takes a Name

There is no `new`, no `let` and no variable. `=` gives a value to a
name, and the name is its type. `Answer = 42` holds because 42 is an
`Int`, and an `Answer` is one.

The same reading works for conversions, so there is no `parse`,
`toString`, `from` or `into`. `Text(Answer)` is the text of the answer.
`Text(Byte = 65)` gives 65 the name `Byte` first, so what comes back is
a character. A text shows any value in a hole.

`Answer = "forty-two"` is refused. Reading a number in a text can fail,
which is step 13.

```canon,run
Answer = Int

Run -> Nothing ! Output
  ! new Output
    = old Output then "the answer is {Answer}" then Length(Text(Answer)) then Text(Byte = 65)
  Answer = 42
```
