# Types Are the Vocabulary

Two signs build every type in Canon. `|` means **or**, `&` means
**and**. There is no `enum`, no `struct`, no `class`, no `interface`.

- `Plan = Free | Pro` is a choice: a value is one *or* the other.
- `User = Birthday & Username` is both at once.
- `Username = Text` is a type of its own. A `Username` goes where a
  `Text` is expected. A `Text` becomes a `Username` only through `=`.

A part is read by its type, never by a name of its own:
`Username(User)` is the username of the user. That is why small types
matter: they are what other languages spend variable names on.

```canon,run
Birthday = Text
Line = Text

Run -> Nothing ! Output
  ! new Output = old Output then Line(User)
  Birthday = "1815-12-10"
  User = User(Birthday & Username)
  Username = "ada"

User = Birthday & Username

User -> Line
  Line = "{Username(User)}, born {Birthday(User)}"

Username = Text
```
