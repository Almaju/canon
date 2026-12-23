# Functions and Messages

What do you call an operation that takes a `Map` and returns a `Map`?
Its types cannot name it: inserting and removing both give a `Map` back.
So it gets a name of its own, in lowercase, declared by an arrow:

```text
insert<K: ord, V> = Key<K> * Map<K, V> * Value<V> => Map<K, V>

remove<K: ord, V> = K * Map<K, V> => Map<K, V>
```

A capital is a type, a lowercase name a function, and the compiler
refuses the wrong one. A function is applied by the pipe, and what comes
back is a `Map`, so chaining is free:

```canon,run
Stdout => Run {
    Map<String, String>()
        -> insert(Key("b") * Value("2"))
        -> insert(Key("a") * Value("1"))
        -> remove("b")
        -> Keys
        -> Json
        -> print(Stdout)
    Ok()
}
```

Several types can provide one function. `Map`, `Set`, `String` and
`List` each define their `length`, and a type that defines `ord` can be
sorted: `<T: ord>` asks for it. Nothing else is needed for what other
languages call a trait
([Types and Functions](../spec/types-and-functions.md#traits)).

Sometimes the argument deserves to be a value: a click in a web app is
stored, logged and replayed. Then the operation takes a **message**, a
type of its own, and its arrow has no name:

```text
Clear = Unit

Clear * Todos => Todos { ... }

todos -> Clear
```

That is what makes a web app's update a fold over its messages
([Worlds](./worlds.md)). A message is never a *part* of the value it
applies to.
