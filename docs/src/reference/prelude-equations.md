# Prelude Equations

This experiment asks how much of the prelude can be specified without
writing a separate algorithm for each constructor. Try a program that
uses five derived operations, alongside a handwritten insertion.

```canon,run
Stdout => Run {
    Map<String, String>()
        -> Insert(Key("b") * Value("blue"))
        -> Insert(Key("a") * Value("amber"))
        -> Keys
        -> Reverse
        -> Json
        -> Print(Stdout)
    IsHex(65)
        -> And(65 -> Ge(48))
        -> Print(Stdout)
    Ok()
}
```

The map gives its keys in ascending order. Reversing them prints
`["b","a"]`. The second line prints `True` because byte 65 is ASCII
`A`, a hexadecimal digit, and 65 is at least 48.

Only the toolchain build reads `.eq` files in `packages/canon/src`.
It writes ordinary Canon, runs the canonical formatter and bundles the
result. Equations in application `.can` files remain tests. The result
name still routes a call. The laws determine the generated body.

## Which operations fit?

The experiment covers **59 of 248 constructor declarations**. The
inventory counts overloads separately, including internal helpers and
WASI wrappers. It excludes tests, generated WIT bindings, compiler
intrinsics and helpers introduced by synthesis.

| Declarations | What the build derives |
| --- | --- |
| 28 | Decisions over a closed set of results, including comparisons, Boolean logic, integer bounds and character classes |
| 9 | Decisions between supplied Canon expressions, including case conversion and escaping |
| 7 | Traversals of lists and byte spans |
| 5 | Structural folds for maps and sets |
| 1 | [Stable sort](./sorting.md), with its own search and proof rules |
| 9 | Byte cursors for JSON and whitespace trimming |
| 189 | Handwritten Canon |

## Finite observations

In `classifiers.eq`, each equation describes the complete set of inputs
for a result. Ranges include both ends and `+` denotes union.

```text
IsHex = Bool

Int => IsHex {
    True = 48..57 + 65..70 + 97..102
}
```

The endpoints partition the entire signed integer domain, including
the two tails. Membership is constant within each cell. The build
requires one answer per cell, searches for a decision tree using
primitive tests, then checks the tree on every cell. It minimizes the
number of branches, breaking ties by depth. The current bit mask
allows at most 63 cells.

For pairs, the observations are both strict comparisons and equality.
`Float` has an extra row where all three tests fail. In particular,
`Ge` cannot be defined as the negation of `Lt` on floats.

```text
Ge = Bool

Float^2 => Ge {
    True = Float.1 -> Eq(Float.2) + Float.2 -> Lt(Float.1)
}
```

For an open result domain, the author provides the leaf expressions.
An underscore denotes the complement of the other rows.

```text
UppercasedByte = String

Int => UppercasedByte {
    Int -> Difference(32) -> Byte -> String = 97..122
    Int -> Byte -> String = _
}
```

The proof establishes which expression runs. The author still supplies
the ASCII offset, and the expression itself can be wrong.

## Sequences and recursive data

`F` denotes the unknown transformation, brackets a singleton, and
`++` concatenation. The same law with the factors exchanged gives a
different traversal.

```text
<T>(List<T>) => Reverse<T> {
    F(A ++ B) = F(B) ++ F(A)
    F([T]) = [T]
}
```

The empty input maps to the empty output. Its length must equal twice
itself. For longer inputs the equations determine the result by
induction. The compiler can split in half and join the two recursive
results in reverse order. Pointwise images and guards use a forward
fold. For example, `[T | T -> Filter]` contributes a singleton when
the predicate holds and the empty list otherwise.

The same reasoning applies to a word exposed by a recursive type.
In `map-folds.eq` the author specifies the traversal and the observation.

```text
<K, V>(Map<K, V>) => Keys<K> {
    F(Node) = F(Left ++ [Node] ++ Right)
    F(A ++ B) = F(A) ++ F(B)
    F([Node]) = [Node.Key]
}
```

The build checks the declared field types and requires one visit to
each recursive child and to the node. It fuses the observation with
the traversal. No intermediate list of nodes is built. For `Length`,
each node contributes 1 and the results combine by addition.
The traversal order is supplied. The proof assumes the map already
satisfies its ordering invariant.

## Byte cursors

A scan describes the longest match starting at a one-based byte
position. `Prefix` reads forward. `Suffix` reads backward, including
the byte at the cursor. The result points to the first unconsumed
byte. For example, starting at position 2 in `"x123!"` gives 5.

```text
Int * String => AfterDigits {
    Prefix = IsDigit*
}

Int * String => RequiredDigits {
    Prefix = IsDigit+
    Failure = "expected digit"
}
```

A star accepts zero or more bytes. A question mark accepts at most
one, so `IsSign?` consumes just the first sign in `"++"`. At the first
mismatch or end of input both leave the cursor where it is. Each
successful step removes one byte from the available span. This also
derives both ends of whitespace trimming from `Blank*`.

A plus requires a first match. The build finds the unique forward
star law for the same predicate in the module, independently of the
constructor name and declaration order. It rejects a missing or
ambiguous continuation. Failure returns the declared `ParseFail`.

```text
Int * String => ParsedTrue {
    Prefix = "true"
    Failure = "expected true"
}
```

A nonempty literal either advances by its full byte length or fails.
The current fragment accepts printable ASCII without escapes and
uses the prelude's `Matches`. The cursor rules assume correct byte
predicates, matching and indexing. They do not verify a complete
JSON grammar or prove the correctness of the chosen error message.

## Where the experiment stops

The 189 remaining declarations include 56 in `json.can`, 34 in the
floating-point implementation, 18 in map and set updates and queries,
16 in time modules, 33 in CLI, filesystem, HTTP and WASI modules, and
32 elsewhere. This is a source inventory, not an impossibility result.

A complete parser still needs laws for composition and recursive failure.
A balanced tree update needs a representation invariant. For an HTTP
request, the result alone cannot distinguish sending once from sending
twice. Giving each of these a dedicated generator would defeat the
experiment. Even sorting still needs a specialized proof about ties.

The checker reasons about partitions and abstract traversals. Primitive
operations, the emitter and Wasm lowering remain trusted. Both backends
already optimize some operations directly, including short-circuit
Boolean calls. The tests use fresh names as well as prelude calls to
exercise generated code independently of these shortcuts.

## Reproduce the inventory

```sh
cargo test --test prelude_equations -- --nocapture
cargo run -- test packages/canon/src
CANON_REFERENCE=1 cargo run -- test packages/canon/src
cargo run -- doc packages/canon
```

Inspect `packages/canon/build/doc/type/Keys.html` for the equations and
their generated constructor. The module page shows the entire family.
