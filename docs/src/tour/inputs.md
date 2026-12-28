# More Than One Input

An input is known by its type, never by its place. `Greeting & Name` is
not "first the greeting, then the name". It is a greeting and a name.

Asking for the answer gives each value its name:

```text
Line(Greeting = "hi " & Name = "ada")
```

A value that already has the right type goes in as it is, so
`Line(Greeting & Name)` is enough inside a passage that has both.

```canon,run
Greeting = Text

Greeting & Name -> Line
  Line = "{Greeting}{Name}"

Line = Text
Name = Text

Run -> Nothing ! Output
  ! new Output
    = old Output
        then Line(Greeting = "hi " & Name = "ada")
        then Line(Greeting = "hello " & Name = "grace")
```

Two points of one kind usually deserve two names, `Destination` and
`Origin`. When they really are the same, as in a comparison, the header
numbers them: `Ticket 1 & Ticket 2 -> Order`.
