# Prelude Equations

This experiment asks how much of the prelude can be specified without
writing a separate algorithm for each constructor. Try a program that
uses five derived operations and a map insertion.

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

The prelude has **247 source constructor declarations**. Overloads
count separately. This inventory excludes tests, compiler intrinsics,
generated WIT bindings and helpers introduced by synthesis. For example,
the public `Sort` equation also generates the two cursor overloads that
used to be written by hand. The bundled API still includes all 251
constructor signatures from the previous release.

| Count | What the build establishes |
| --- | --- |
| 29 | Unique answers over closed partitions, including primitive orders, Boolean logic and integer ranges |
| 9 | Selection among supplied expressions over finite partitions |
| 7 | Traversals of lists and byte spans |
| 5 | Structural folds for maps and sets |
| 1 | [Stable sorting](./sorting.md) under a total preorder |
| 9 | Matching prefixes and suffixes |
| 9 | Cursor sequences with a single use of each stage |
| 8 | Three whole spans, three time components and two digit alphabets |
| 1 | Local map repair under height and inorder constraints |
| 100 | Complete and disjoint rows over declared observations |
| 26 | Linear composition of named intermediates |
| 31 | Direct expressions supplied by the author |
| 12 | WASI bindings supplied by the host |

Only the last 12 constructors live in `.can` files. The 235 in `.eq`
have different guarantees. In particular, a direct expression is a
definition and carries no independent proof of its meaning.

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
`Float` has three more rows where all three tests fail. A self-comparison
on each operand distinguishes left, right and both NaN. In particular,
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

## Composing parsers

```text
Int * String => ParsedArray {
    Sequence = +1 AfterWs ParsedArrayItems
}

ParseStep * String => ParsedArrayTail {
    Sequence = AfterWs ConsumedArrayTail
}
```

The first equation starts just after an opening bracket that the caller
has recognized. The second consumes the previous parser's result. An
incoming `ParseFail` passes through unchanged. Only a successful cursor
enters the remaining stages. Each stage receives the same string and the
previous result. Stage order is part of the specification.

## Local map repair

```text
<K, V>(Key<K> * Left<K, V> * Right<K, V> * Value<V>) => Balanced<K, V> {
    Inorder = Left ++ [Key * Value] ++ Right
    MaxGap = 1
    Helpers = RotatedLeft * RotatedRight
}
```

The first law keeps every entry with its value, in order. The second
bounds the difference in child heights at every join. The last line
names the two existing helper constructors for callers. No rotation
body or decision table is supplied.

The search assumes two valid children with correct cached heights.
A single insertion or removal can put their heights at most one beyond
the permitted gap. Within the gap, one join suffices. Otherwise subtract
the shorter height from all heights. With gap one, the taller child
now has height two. Its inner and outer children can only have heights
`(0, 1)`, `(1, 1)` or `(1, 0)`. These offsets cover arbitrarily tall
inputs because adding a constant commutes with maximum and successor.

The solver tries every parenthesization of the three subtrees, keeping
entries in order. It checks the gap at every new join and requires the
old height or one less at the root. The first two cases share a solution,
including equal heights after deletion. For the last case, neither shape
works. The inner child must be nonempty, so the solver opens it and
tries all five shapes on four subtrees for every permitted pair of
inner heights. A threshold on the difference between inner and outer
heights separates the cases. The other direction mirrors the word.
The build also supports a gap of two, which changes the threshold.

The generated code uses one additional overload to share the deeper
match. It rebuilds at most three nodes. This is a local argument within
a bounded search grammar. It assumes the input order, the representation,
the height calculation in `Rooted` and correct code generation. It does
not verify the whole insertion or removal algorithm.

## Decision tables

```text
<K, V>(Map<K, V>) => LowestRemoved<K, V> {
    Observe Empty + Node = Map
    Observe False + True = Node.Left -> Height -> Eq(0)
    Empty _ = Empty()
    Node False = Node.Key -> Balanced(Node.Left -> LowestRemoved -> Left * Node.Right * Node.Value)
    Node True = Node.Right
}
```

For an empty map, the second observation is skipped.
Row order has no significance. At each reachable prefix the rows must
either all skip a column or all use it. A missing case, an overlap, an
unknown outcome or an unused observation fails the build. Canon still
checks the resulting matches against actual types when loading a program.

This guarantees the choice of a single expression for each declared
path. The table alone cannot establish that the minimum was removed.
The same limit applies to JSON syntax and decimal rendering.

## Projections and expressions

```text
Unix => Minute {
    Digit = 60 mod 60
}

String => Lowercased {
    Whole = LowercasedSpan
}

Int => HexDigit {
    Alphabet = "0123456789abcdef"
}
```

A digit of weight 60 and radix 60 repeats every 3600 seconds.
The emitter reduces the input modulo 3600 and divides by 60 using
Canon's signed integer semantics. A whole span starts at byte one and
ends at the string length. A digit alphabet assigns distinct ASCII
letters or numbers to consecutive indices starting at zero.

```text
Environment => Args {
    F = @GetArguments -> Args
    @GetArguments = Environment -> GetArguments
}
```

The build works back from `F`, consuming each named intermediate once.
It rejects a cycle, a missing definition, an unused definition and a
second use. The emitted chain evaluates the intermediate once. An author
can still explicitly write two calls in an expression. Host behavior and
the expressions themselves remain assumptions. A direct equation such
as `F = GetEnvironmentItem.2` contains the entire implementation.

## Trust boundary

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
