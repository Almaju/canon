# The Header Says What It Touches

A passage that touches the world says so after `!`, and so does every
passage that calls it. One with no `!` only computes. There is no
permission system and nothing to inject.

What can be touched comes from the system the program runs on: `Output`,
`Input`, `Clock`, `Random`, `Environment`, `Disk` for files, `Client` for
HTTP, `Network` for sockets.
Only the entry receives them, and it hands them on to whatever asks. A
line that touches one starts with `!`, so in a review the lines that act
stand out from the lines that compute.

```canon,run
Greeted = Nothing
Name = Text

Name -> Greeted ! Output
  ! new Output = old Output then "hello, {Name}"
  Greeted = Nothing

Run -> Nothing ! Output
  ! Greeted(Name = "ada")
```

Take `! Output` out of the header of `Greeted` and the file is refused.

The discipline survives compilation: the finished component can do
nothing beyond the WASI interfaces its host chooses to give it.
