# canon

The prelude: the types every Canon program names without an import, and one wrapper per WASI interface.

It comes with every Canon toolchain, so there is nothing to add: `Int`, `String`, `List`, `Option`, `Result`, `Map`, `Print`, `File` and the rest are in scope in every file.

## Example

```canon
Stdout => Run {
    Int("21")?
        -> Product(2)
        -> String
        -> Print(Stdout)
    Ok()
}
```

`Int("21")` is a `Result`, `?` leaves `Run` with its error, and the rest pipes the value through prelude constructors.

What lives here and what is a package: the prelude holds the language's own types and one wrapper per [WASI](https://github.com/WebAssembly/WASI) interface, nothing else. Everything a program can live without is a package of this index, added with `canon add`.

## Building the prelude

No constructor of the prelude has a body: they are stated by
[laws](../../docs/src/reference/laws.md), and the build finds the bodies.
Run `cargo run -- doc packages/canon` from the repository root to read
the laws. The [stable sort guide](../../docs/src/reference/sorting.md) covers
custom keys, ties and the ordering of NaNs.
