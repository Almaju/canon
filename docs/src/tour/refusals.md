# A Refusal Climbs

A header lists every answer, good or bad: `Text -> Int | MalformedInt`.
There is no exception, no `null` and nothing to unwrap.

A refusal climbs by itself, and every header it goes through must list
it. For `Run` it becomes the `Text`: its message goes to the error output and
the program exits with 1. A line stops it by naming it, as the two lines
of `Reading` do here.

```canon,run
Reading = Text

Run -> Nothing | Text ! Output
  ! new Output = old Output then Reading("4x") then Total
  Total = Int("42") + 8

Text -> Reading
  Reading = "not a number" when Int(Text) = MalformedInt
  Reading = "{Int}" when Int(Text) = Int

Total = Int
```

Write `Int("4x")` on the line of `Total`: the program now stops with a
message. Everything that can go wrong is in the header.

What may be missing is `Nothing`. `At(List & 9)` is an element or
`Nothing`, and a line names both cases the same way. `Required` turns
the absence into a refusal that says what was missing:

```canon,run
Run -> Nothing | Text ! Output
  ! new Output
    = old Output
        then Required(At(List(7) & 1) & "empty list")
        then Required(At(List(7) & 2) & "no second element")
```
