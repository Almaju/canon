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

The toolchain derives comparisons, character classes, byte cursors and collection
traversals from [prelude equations](../../docs/src/reference/prelude-equations.md).
Run `cargo run -- doc packages/canon` from the repository
root to see the equations and generated Canon together. The
[stable sort guide](../../docs/src/reference/sorting.md) covers custom
keys, ties and the ordering of NaNs. The build checks each family at
its own level. Direct formulas supply their implementation, and the
12 WASI bindings rely on the host.
