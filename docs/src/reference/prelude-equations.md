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

The prelude has **246 source constructor declarations**. Overloads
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
| 7 | Ordered edits, queries and equality scans on maps and sets |
| 3 | Complementary endpoint projections and a map join |
| 90 | Complete and disjoint rows over declared observations |
| 25 | Linear composition of named intermediates |
| 31 | Direct expressions supplied by the author |
| 12 | WASI bindings supplied by the host |

Only the last 12 constructors live in `.can` files. The 234 in `.eq`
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

## Searching recursive data

The same search makes three decisions in the prelude. It chooses which
subtree to open for balancing, where to look for a key and which child
to inspect when splitting off an endpoint. An input row represents a
whole class of values. A result can be emitted only if it works for
every row still possible. Otherwise the solver tries an observation
and must solve every outcome. Opening a field can introduce several
new obligations even when the generated code needs just one arm.

The search minimizes the number of observations in the decision tree
within a depth bound. It caches equivalent subproblems. If no plan fits
the budget, the build fails. That does not establish impossibility
outside the search grammar.

### Local map repair

```text
<K, V>(Key<K> * Left<K, V> * Right<K, V> * Value<V>) => Balanced<K, V> {
    Inorder = Left ++ [Key * Value] ++ Right
    MaxGap = 1
    Helpers = RotatedLeft * RotatedRight
}
```

Assume two valid children with correct cached heights after one edit.
Their heights can differ by at most one more than the permitted gap.
Subtract the shorter height from both. These offsets cover arbitrary
heights because maximum and successor commute with translation.

The solver starts with both orientations. It tries every ordered
parenthesization of the visible subtrees, keeping each entry between
its neighbors. Each join must satisfy the gap and the resulting height
must stay the same or fall by one. If a common plan is missing, it can
compare any pair of heights or open any field proved nonempty. Opening
a field introduces every pair of child offsets consistent with its height
and the gap. A zero offset alone cannot prove nonemptiness.

For a gap of one, an imbalance exposes a taller child at offset two.
The possible inner and outer offsets are `(0, 1)`, `(1, 1)` and `(1, 0)`.
The first two cases admit one shared reconstruction. In the last case
neither three-subtree shape works. The solver discovers it must open
the inner child. Limiting the search to three subtrees fails. Four
suffice, including after a deletion with equal grandchildren.

The current emitter has space for four subtrees and uses the two
existing helper names and a shared overload. The search allows five
observations per path and supports gaps of one and two.

A separate search test keeps the AVL gap at one and starts with a
height difference of three, outside the single-edit assumption. Four
subtrees fail. With five, the same search finds a plan in each
direction. The test replays both plans over all offsets. These larger
plans are outside the current emitter and do not run in the prelude.

### Joining trees of arbitrary heights

A direct search gets expensive when many subtrees have to be opened.
The build instead looks for a recursive plan outside the local domain.
There is no extra law to write. Both inputs must already be valid and
ordered around the new entry.

Let the taller input have height H and the allowed gap be g. If the
difference exceeds g + 1, the shorter side lies strictly below both
children of the taller input. Subtract H. One side now has an unknown
height of at most −g − 2, and the two children have offsets between
−g − 1 and −1, with at least one at −1.

After opening the taller input the solver enumerates the two ordered
groupings on three subtrees. For each grouping it checks every possible
pair of child offsets. The inner call must strictly reduce the maximum
height. By induction its output height is the larger of its inputs or
one more. For **both** results, the outer call must fall inside the
local repair domain and return height H or H + 1. The outer call need
not decrease because it cannot take the recursive branch.

This covers all height differences with a finite set of obligations.
Only the decomposition and its local height argument are checked. The
implementation still relies on correct cached heights, primitive joins
and code generation. Two independently built maps can now be joined
without assuming that they were siblings.

### Ordered collections

```text
<K: Ord, V>(Insert<K, V> * Map<K, V>) => Map<K, V> {
    F(Less ++ Greater) = Less ++ [Insert] ++ Greater
    F(Less ++ [Equal] ++ Greater) = Less ++ [Insert] ++ Greater
}
```

`Less` and `Greater` are the whole blocks on either side of the key,
possibly empty. `Equal` is the stored entry in the same equivalence
class under the total preorder. The new entry is a distinct symbol.
Keeping `[Equal]` in the second image makes insertion preserve the
old value. Omitting that slot toggles membership. Both variations are
tested with fresh commands on both backends.

The solver cuts the abstract word at the current entry and compares
the required image with the effect of each available expression. A
recursive call has the specified effect by induction on a proper child.
Changing at most one child by one edit keeps the repair precondition.
In a map either child can contain a match. In a sorted chain only the
remaining suffix can. Lookup returns the value of the matching entry.

The equality-only set operations cannot assume that `Eq` and `Ord`
agree. In `F(A ++ [Equal] ++ B)`, `A` has no match and `B` is
unconstrained. Removal returns `A ++ B`, dropping the first match.

### Joining after removal

```text
<K, V>(Node<K, V>) => Lowest<K, V> {
    F([A] ++ B) = A
}

<K, V>(Map<K, V>) => LowestRemoved<K, V> {
    F([]) = []
    F([A] ++ B) = B
}

<K, V>(Left<K, V> * Right<K, V>) => Merged<K, V> {
    F(Left * Right) = Left ++ Right
}
```

The endpoint projections must reconstruct the exact concatenation.
With these laws, the join takes the first entry from the right and
reuses the left. Specifying `B ++ [A]` in both projections instead
selects the last entry from the left. Mixing ends or supplying multiple
compatible pairs fails the build. The generated helper preserves the
old overload. The two inputs must be ordered with every key on the left strictly
below every key on the right. There is no relative height restriction.

The representation, ordering laws, height cache, primitives and mapping
from symbolic actions to Canon remain trusted. Tests independently
decode actual Wasm results and check every cached height, key and value.
The notation here is private to prelude equations and remains experimental.

## Decision tables

```text
<K, V>(Map<K, V>) => Height {
    Observe Empty + Node = Map
    Empty = 0
    Node = Node.Height
}
```

Row order has no significance. An underscore skips an observation.
At each reachable prefix the rows must either all skip a column or
all use it. A missing case, an overlap, an unknown outcome or an
unused observation fails the build. Canon checks the generated matches
against the actual types. The table guarantees a single expression
per path. It cannot establish that a cached height is correct.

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
