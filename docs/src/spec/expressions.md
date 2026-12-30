# Values and Holes

What stands on the right of a law, after `when`, and in a hole is a
value. There are few ways to write one.

## Asking (`X(Y)`)

`X(Y)` is the X of Y. It is the one form for four things, because they
read the same:

- a **part**: `Username(User)`;
- the answer of a **passage**: `Fee(Order)`, or
  `Line(Greeting & Name)` when it takes several things;
- a value of a type, **made**: `User(Birthday & Username)`, `Status(200)`;
- the X of **each item**, when Y is a list: `Title(Todos)`.

`X()` is what X gives from [nothing](./types.md#empty-values).

### Naming What Is Given

Between the parentheses, `Name = Value` gives the value its type:

```canon
Greeting = Text

Greeting & Name -> Line
  Line = "{Greeting}{Name}"

Line = Text
Name = Text

Run -> Nothing ! Output
  ! new Output = old Output then Line(Greeting = "hi " & Name = "ada")
```

1. **A value whose type is asked for goes in as it is.** Inside a passage
   that has both, `Line(Greeting & Name)` is enough.
2. **One value left without a name takes the one place left**:
   `Line(Name = "ada" & "hi ")`.
3. **Anything else is refused.** `Line("hi " & "ada")` does not say which
   is the `Greeting` and which is the `Name`.

4. **An input left out is refused.** Where the header is
   `Country & Price -> Fee`, `Fee(Price)` misses `Country`, and never makes
   the price a fee: that is a name, `Fee = Price`.

What is given may be written in any order, and `canon check --fix` leaves
it as written. When a header [numbers its inputs](./passages.md#two-of-one-type),
they are filled in the order given: `Order(3 & 5)` is `Less`.

## A Name on a Line

A line of a passage may give a value a name, to be used as often as
needed. The name is a type, and the value takes it:

```canon
Run -> Nothing ! Output
  ! new Output = old Output then Word then Length(Word)
  Word = Trimmed("  hello  ")

Word = Text
```

The value is computed once.

## Then

`then` puts texts and lists end to end, and an item at the end of a
list. It is how a list of several items is written:

```canon
Run -> Nothing ! Output
  ! new Output = old Output then Json(1 then 2 then 3) then Json(List(7))
```

`List(7)` is the list of one, `List()` the empty one. Indexing is
**1-based** everywhere: `At(List & 1)` is the first item, `ByteAt(Text & 1)`
the first byte.

## Comparisons and Conditions

`=`, `!=`, `<`, `<=`, `>` and `>=` compare two values of one type, and `&`
and `|` join comparisons. Two values of parts, or two choices, are equal
when everything they hold is, unless the type says otherwise with a
passage to `Same`.

A comparison is a `Bool`. Where it could be read as naming a value, it
takes parentheses: `Kept = (Done(Todo) = False)`. A `Bool` is asked as it
is, `when Done(Todo)`, and its opposite is `Done(Todo) = False`:
`canon check --fix` removes `= True`. The comparison stays where the answer
may be missing, `At(Live & 3) = True`.

A comparison hides no refusal: where `Int(Text)` may be `MalformedInt`,
`Text(Int(Text) = 3)` is refused, and a `when` that asks `Int(Text) != 3`
lets the refusal climb.

`A & B` and `A | B` look at `B` only when `A` leaves the answer open.
What a condition may say of a value is on the page about
[cases](./passages.md#cases).

## What Runs First

Lines have no order, so nothing depends on it: a line that needs a value
waits for it, and a value nobody asks for is not a program (it is
[unused](./types.md#nothing-unused)). Lines that touch
[the world](./effects-and-async.md) put what must follow in one line:
`old Output then First then Second`.

## Holes

Texts, JSON and HTML are written as they are, and `{…}` in them holds any
value:

- in a text, it is shown as `Text(X)` would show it;
- in JSON, it is written as `Encoded(X)` would write it;
- in HTML, it is escaped, unless it is `Html` already.

A real brace is `{{` or `}}` in a text and in HTML. A hole that would push
its line past the width limit opens onto lines of its own; the text
around it is content, and never moves.

**The literal is the only spelling of a static document.** Feeding
`Json("…")` or `Html("…")` a text without holes is refused: the literal
says the same and can never fail. Those are for texts that come from
elsewhere.

### Texts

```canon
Greeting = Text
Name = Text

Name -> Greeting
  Greeting = "hello, {Name}! You have {Length(Name)} letters."
```

### JSON

```canon
Answered = Json

Int -> Answered
  Answered = {"answer":Int,"doubled":Int * 2,"ok":True}
```

In an object, any value may stand after the `:` without braces. What is
fixed bakes into a constant, so a literal without holes costs nothing at
run time. Layout is canonical like all Canon code: no spaces after `:` or
`,`.

### HTML

An HTML literal starts at a `<` followed by a lowercase tag name, and
holds one root element, closing tag included. Everything that is not a
hole (attributes, quotes, nested tags, void elements) is markup:

```canon
Listing = Html
Row = Html

Row & Title -> Listing
  Listing = <section title="{Title}">
      <h1>{Title}</h1>
      <ul>{Row}</ul>
  </section>

Title = Text
```

`Title` is escaped, in the attribute too, and `Row` goes through as it
is, so putting pages together never escapes twice. A text written where
`Html` is expected is markup in the same way, for what has no root
element: in `Html = "<b>{Title}</b>, {Row}"` too, `Title` is escaped.

A text never becomes `Html` by itself: `Html = Title` is refused.
`Escaped(Title)` shows it as a text, and `Html(Title)` takes it as markup.
That call is the one place where a page can be given raw text, so a review
looks for it. HTML literals power the
[web target](../reference/web-target.md).
