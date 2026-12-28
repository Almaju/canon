# One Header, Three Worlds

You have now seen the whole language. What is left is how a file
becomes a program.

A **folder is a module**: a file names its own folder's declarations
and the standard library's as they are, and imports everything else,
one line per module at its top — `Id & Name from user` — which
`canon check --fix` writes for you. A **directory is a package**, `wit/`
its external imports, its `<name>@<version>` entries its dependencies.
There is no manifest and no reserved filename.

And the **header says what kind of program it is**:

| You write | You get |
|---|---|
| `Run -> Nothing ! Output & …` | a command |
| `Get("/hello/{Name}") -> 200 & Greeting` | an HTTP service |
| `Model -> Html` + `Nothing -> Init` + `Message & Model -> Model` | a page in the browser |

A command's `!` lists what it receives from the system. One that touches
nothing is `Run -> Nothing`.

```canon,run
Run -> Nothing ! Output
  ! new Output = old Output then "one language, three worlds"
```

A service is its addresses. The header of each says what can come back,
and what is kept from one request to the next is a
[place](../spec/effects-and-async.md#places), written before and after:

```canon
Clicks = Int

Clicks -> Place
  Place = "clicks.json"

Get("/hello/{Name}") -> 200 & Greeting
  Greeting = "Hello, {Name}!"

Greeting = Text
Name = Text

Post("/clicks") & Step -> (200 & new Clicks) | 400 | 409 | 500 ! Clicks
  ! new Clicks = old Clicks + Step when Step > 0
  409 when Step <= 0

Step = Int
```

Take `409` out of the header or out of the laws, and the file is refused.
To try it, put `0` in `clicks.json` first. Next:
[install the compiler](../getting-started/installation.md).
