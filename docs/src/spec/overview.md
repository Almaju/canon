# Language Specification

This section defines Canon's rules: what a source file may hold, how
types are built, what a law says, what the compiler enforces, and what a
compiled program *is* at the WebAssembly Component level. The
[Tour](../tour/hello.md) motivates; this section defines.

The chapters (in the sidebar, in reading order) are self-contained and
cross-referenced: lexical structure, types, numerics, values and cases,
passages, ordering, modules, the world and waiting, compilation and the
ABI.

## Status and Authority

Canon is an experimental language. This specification describes the
**reference implementation as it exists**, not a finished standard, and
is the canonical design document for the language. When prose here and
compiler behaviour disagree, the compiler is the fact and this text has
a bug: [file an issue](https://github.com/Almaju/canon/issues).
