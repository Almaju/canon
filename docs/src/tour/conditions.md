# A Condition Is a Type

`where` says which values belong to a type. `Percent(150)` is `Nothing`,
and every caller has to say what happens then.

An invalid `Percent` cannot exist anywhere in the program. Not because a
rule says so, but because there is no way to make one. There is no
`private`, no getter, no constructor to write: the condition is the
type.

```canon,run
Int -> Percent | Nothing

Int -> Shown
  Shown = "rejected" when Percent(Int) = Nothing
  Shown = "{Percent} %" when Percent(Int) = Percent

Percent = Int where 0 <= Percent <= 100

Run -> Nothing ! Output
  ! new Output = old Output then Shown(42) then Shown(150)

Shown = Text
```

A text is stated the same way, by the shapes it may take
([Laws](../reference/laws.md#the-shape-of-a-text)). When the refusal
should say why in your own words, the header names it. Name it after
**what failed** — `InvalidUrl`, `MalformedJson` — not after who raised
it.

```canon,run
Address = Text
InvalidAddress = Text

Run -> Nothing ! Output
  ! new Output = old Output then Shown("ada@canon.org") then Shown("ada")

Shown = Text

Text -> Address | InvalidAddress
  Address = Text when Contains(Text & "@") = True
  InvalidAddress = "{Text} has no @" when Contains(Text & "@") = False

Text -> Shown
  Shown = Address when Address(Text) = Address
  Shown = InvalidAddress when Address(Text) = InvalidAddress
```
