# canon

The prelude: the types every Canon program names without an import, and one wrapper per WASI interface.

It comes with every Canon toolchain, so there is nothing to add: `Int`, `Text`, `List`, `Map`, `Sorted`, `Output`, `File` and the rest are in scope in every file.

## Example

```canon
Run -> Nothing | Text ! Output
  ! new Output = old Output then Int("21") * 2
```

`Int("21")` may refuse, which is why `Run` may answer `1`.

What lives here and what is a package: the prelude holds the language's own types and one wrapper per [WASI](https://github.com/WebAssembly/WASI) interface, nothing else. Everything a program can live without is a package of this index, added with `canon add`.

## Building the prelude

The prelude is stated by [laws](../../docs/src/reference/laws.md), and the
build finds the programs.
Run `cargo run -- doc packages/canon` from the repository root to read
the laws. The [stable sort guide](../../docs/src/reference/sorting.md) covers
custom keys, ties and the ordering of NaNs.
