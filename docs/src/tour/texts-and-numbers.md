# Cases on Texts and Numbers

The same lines work on texts and numbers. No word stands for "all the
rest", so the last case says what it leaves out. It is longer than a
catch-all. In exchange, the line is still true when read alone.

```canon,run
Body = Text
Route = Text

Route -> Body
  Body = "every note" when Route = "/notes"
  Body = "not found" when Route = (Text without ("/notes" | "/notes/1"))
  Body = "the first note" when Route = "/notes/1"

Run -> 0 ! Output
  ! new Output = old Output then Body(Route = "/notes/1") then Body(Route = "/nope")
```

A condition may compare, compute, or join several with `&`:

```canon,run
Fizz = Text

Int -> Fizz
  Fizz = "Buzz" when Remainder(Int & 3) != 0 & Remainder(Int & 5) = 0
  Fizz = "Fizz" when Remainder(Int & 3) = 0 & Remainder(Int & 5) != 0
  Fizz = "FizzBuzz" when Remainder(Int & 3) = 0 & Remainder(Int & 5) = 0
  Fizz = "{Int}" when Remainder(Int & 3) != 0 & Remainder(Int & 5) != 0

Run -> 0 ! Output
  ! new Output = old Output then Fizz(9) then Fizz(10) then Fizz(30) then Fizz(31)
```
