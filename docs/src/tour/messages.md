# Operations and Messages

What do you call an operation that takes a `Map` and gives a `Map` back?
Its types cannot say which one it is. So its answer has a name, a noun
or a participle, that is itself a `Map`:

```text
Inserted(K & V) = Map(K & V)

K & Map(K & V) -> Removed(K & V) where Order(K)

Key(K) & Map(K & V) & Value(V) -> Inserted(K & V) where Order(K)
```

An `Inserted` goes wherever a `Map` is expected, so one operation feeds
the next:

```canon,run
Letters = Map(Text & Text)

Run -> Nothing ! Output
  ! new Output = old Output then Json(Keys(Letters)) then Json(Keys(Removed("b" & Letters)))
  Letters = Inserted(Inserted(Key = "b" & Map(Text & Text)() & Value = "2") & Key = "a" & Value = "1")
```

`where Order(K)` asks for keys that can be put in order. A type gives
its own order with a passage, `Ticket 1 & Ticket 2 -> Order`, and can
then be sorted. Nothing else is needed for what other languages call a
trait.

Sometimes the operation itself deserves to be a value: a click in a web
app is stored, logged and replayed. Then it is a **message**, one more
input:

```canon,run
Clear = Nothing

Clear & Todos -> Todos
  Todos = Skipped(Todos & Length(Todos))

Put = Text

Put & Todos -> Todos
  Todos = Todos then Put

Run -> Nothing ! Output
  ! new Output
    = old Output then Length(Todos(Put = "sleep" & Todos)) then Length(Todos(Clear & Todos))
  Todos = "read" then "write"

Todos = List(Text)
```

That is what makes a web app's update one passage per message
([Worlds](./worlds.md)).
