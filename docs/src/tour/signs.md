# The Signs

A few signs carry the whole language, one job each:

| Sign | Job |
|---|---|
| `->` | from this to that: the header of a **passage** |
| `=` | is, or is one of |
| `&` | and |
| `|` | or |
| `!` | touches the world |
| `X(Y)` | the X of Y |

`Whisper -> Loud` says that every whisper has a loud version. The
passage has no name, because its two types already say what it does.
The lines under it are laws, and each one is true on its own.

There is no `return`, no semicolon and no order to the lines.
`Loud(Whisper)` needs `Whisper`, so it waits for it.

```canon,run
Loud = Text

Run -> 0 ! Output
  ! new Output = old Output then Loud(Whisper)
  Whisper = "keep it down"

Whisper = Text

Whisper -> Loud
  Loud = Uppercased(Whisper)
```

The file is alphabetical, and in a passage the lines that act come
first. You never sort by hand: `canon check --fix` does it.
