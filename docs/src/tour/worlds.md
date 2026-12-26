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
| `Run -> 0 ! Output & …` | a command |
| `Request -> Response` | an HTTP service |
| `Model -> Html` + `Nothing -> Init` + `Message & Model -> Model` | a page in the browser |

A command's `!` lists what it receives from the system. One that touches
nothing is `Run -> 0`. Next:
[install the compiler](../getting-started/installation.md).

```canon,run
Run -> 0 ! Output
  ! new Output = old Output then "one language, three worlds"
```
