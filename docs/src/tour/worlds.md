# One Arrow, Three Worlds

You have now seen the whole language. What is left is how a file
becomes a program.

A **folder is a module**: a file names its own folder's declarations
and the standard library's as they are, and imports everything else,
one line per module at its top — `Id * Name <- user`, `Shouted <- greet` —
which `canon check --fix` writes for you. A
**directory is a package**, `wit/` its external imports, its
`<name>@<version>` entries its dependencies. There is no manifest and no reserved filename.

And the **entry point is a signature** — exactly one arrow in a program
may return a world type:

| You write | You get |
|---|---|
| `Stdout * … => Run` | a CLI command |
| `Request => Response` | an HTTP service |
| `Model => Html` + `Unit => Init` + `Model * Msg => Model` | a browser app |

The CLI entry's inputs are the capabilities it receives, and it hands
them on to whatever needs them. The arguments are read from one of them,
`Environment -> Args`. An entry that touches nothing is `Unit => Run`. Next:
[install the compiler](../getting-started/installation.md).

```canon,run
Stdout => Run {
    "one language, three worlds" -> print(Stdout)
    Ok()
}
```
