# Loops Without Loops

Canon has no loop. A passage written for one value works on a list of
them: `Double(Scores)` is the double of each score.

A type may contain itself. `Chain` does, and its size has one law per
case: a `Link` is one longer than the rest of its chain, and `Stop` has
no length. Forget a case and the file is refused. There is no counter
and no exit condition to get wrong.

```canon,run
Chain = Link | Stop

Chain -> Size
  Size = 0 when Chain = Stop
  Size = 1 + Size(Next(Link)) when Chain = Link

Double = Int
Label = Text
Link = Label & Next
Next = Chain

Run -> Nothing ! Output
  ! new Output = old Output then Json(Double(Scores)) then Size(Chain)
  Chain = Link(Label = "a" & Next = Link(Label = "b" & Next = Stop))
  Scores = Score(1) then Score(2) then Score(3)

Score = Int

Score -> Double
  Double = Score * 2

Scores = List(Score)
Size = Int
```

Recursive types are boxed for you, and a recursion whose last step is
the call itself runs in constant stack: counting down from ten million
costs no more stack than from ten.

An effect is not repeated either. The list of lines is computed, then
the screen changes once. `Filtered` and `Folded` take a passage, written
where it is used:

```canon,run
Lines = Text

Run -> Nothing ! Output
  ! new Output = old Output then Lines
  Lines = Folded((1 then 2 then 3) & Lines = "" & (Int & Lines -> Lines = "{Lines}line {Int}\n"))
```
