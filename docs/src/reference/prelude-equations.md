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

The prelude has **202 source constructor declarations**. Overloads
count separately. This inventory excludes tests, compiler intrinsics,
generated WIT bindings and helpers introduced by synthesis. The question
for each of them is who wrote the algorithm.

| Count | Constructors | Who supplies the algorithm | What is established |
| --- | --- | --- | --- |
| 24 | Primitive orders, Boolean logic, integer ranges | A search finds the decision tree | Unique answer in each cell of a closed partition |
| 15 | Every operation on maps and sets | A search finds the recursion, the cases and the helpers | Proved for every size by a separate checker, then run on real trees |
| 6 | Sum, difference, product, shift, comparison and conversion of large integers | A search finds the recursion, the cases and the carry | Identities between polynomials, for every length |
| 17 | Reading JSON, its elements, fields and parts, and white space | A search finds the states of the reader and the byte that decides each | One reading for every text, by the rules of the grammar |
| 1 | [Stable sorting](./sorting.md) | A search finds the split and the merge step. The merging loop is written in the compiler | Identities for a total preorder |
| 15 | Traversals, spans and digits | A template in the compiler, filled by the law | Side conditions of the template |
| 112 | Selected expressions, decision tables, compositions and direct expressions | The author | Tables are complete and disjoint, names are used once |
| 12 | WASI bindings in `.can` files | The host | Nothing |

So 63 of the 190 constructors in `.eq` files come from a real search.
In the 112 written by their author, an equation is another notation for
the code. A direct expression is a definition and carries no independent
proof of its meaning. Each remains for a precise reason.

| Count | Constructors | Why no search finds them |
| --- | --- | --- |
| 24 | Messages, escapes, HTTP and I/O error codes, conversions between a value and its JSON | The table or the expression is the definition. A law would repeat it |
| 21 | Shortest decimal of a `Float` | The law asks for the shortest number inside an interval. The number solver knows equalities, not a minimum |
| 17 | Text search, split, trim and the parts of a `Url` | The law says that some way to cut the text exists. The grammar solver only follows what the next byte decides |
| 17 | Files, environment, clocks and HTTP | They call the host, which no equation describes |
| 11 | Calendar dates | Months have irregular lengths. The number solver knows one base for every digit |
| 9 | Decoded JSON strings | An escape becomes another text. The grammar solver keeps text as it was written |
| 8 | Integers to and from text | The number solver yields a list of digits, not their characters |
| 5 | Equality of lists, options and results | Two values are taken apart at once. The solver takes one at a time |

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

## Texts

A reader starts at a one-based byte position and returns the position of
the first byte it did not take. Its law is the shape of the text, as a
regular expression that can name other readers and itself. A number is a
byte, `..` a range, `+` a choice, and `?`, `*` and a closing `+` repeat.

```text
Int * String => AfterWs {
    Prefix = (9..10 + 13 + 32)*
}

Int * String => ParsedArray {
    Prefix = "[" AfterWs ("]" + ParsedValue AfterWs
        ("," AfterWs ParsedValue AfterWs)* "]")
    End = "unterminated array"
    Failure = "expected comma or closing bracket in array"
}
```

Reading goes on as long as what was read can still become such a text.
It succeeds if it is one. `End` is the message where the string stops
too early and `Failure` the message on any other byte. A reader that
returns an `Int` cannot fail, so its text must be allowed to stop
anywhere. `Suffix` reads backward, which finds the end of a trimmed
string. `Whole` takes the entire string.

The states of the reader are not written. The solver starts from the
whole expression and removes one byte, or one named text, in every
possible way. What remains is the next state, and an expression seen
before is the same state. For `ParsedArray` this gives four of them. A
state then has to choose from the next byte, which is the question of
the finite observations above and gets the same smallest tree.

The build refuses a law when the next byte does not decide.

- Two choices start with the same byte.
- A repetition or a named text could take a byte that may also follow it.
- A reader would call itself before reading anything, or a repetition
  could take nothing. Either would never end.
- No text is finite, as in `"x" A` for `A` itself.

Brackets keep what a named reader takes, and the result is the list of
what was kept. When an entry has several fields, as many brackets fill
them in turn, and the build refuses a text that could stop halfway.

```text
JsonField = FieldName * FieldValue

Json => Result<Fields, MalformedJson> {
    Whole = AfterWs ParsedOpenObject AfterWs ("}" + [ParsedString]
        AfterWs ParsedColon AfterWs [ParsedValue] AfterWs ("," AfterWs
        [ParsedString] AfterWs ParsedColon AfterWs [ParsedValue]
        AfterWs)* "}") AfterWs
    End = "unterminated object"
    Failure = "expected comma or closing brace in object"
}
```

The JSON grammar of the prelude is fifteen laws. A test compares it with a
reader written in Rust from RFC 8259 on 400 valid and damaged texts, on
both backends. The messages are the author's choice.

## One view, many operations

A recursive type says once which sequence each of its variants stands
for. `Ascending` orders the entries by a field and `MaxGap` bounds the
difference between the sizes of two children.

```text
Map<K, V> {
    Empty = []
    Node = Left ++ [Key * Value] ++ Right
    Ascending = Key
    MaxGap = 1
}
```

An operation then states what happens to the sequence. The build refuses
a result that may be out of order or hold a key twice. It never mentions
a rotation, a traversal or the operations it needs.

```text
<K: Ord, V>(Map<K, V> * Remove<K>) => Map<K, V> {
    F(Less ++ Greater) = Less ++ Greater
    F(Less ++ [Equal] ++ Greater) = Less ++ Greater
}

<K, V>(Map<K, V>) => Keys<K> {
    F(A ++ B) = F(A) ++ F(B)
    F([Key * Value]) = [Key]
}
```

`Less` and `Greater` are the blocks on either side of the key, possibly
empty. `Equal` is the stored entry with an equivalent key. Without
`Ascending` only `Eq` can be used, and `A ++ [Equal] ++ B` matches the
first equal entry. The size cached in a field is a law too.

```text
<K, V>(Map<K, V>) => Height {
    F(Empty) = 0
    F(Node) = F(Left) -> Maximum(F(Right)) -> Sum(1)
}
```

### How a body is found

The solver works on classes of inputs. A class is a sequence of visible
entries and opaque blocks, with a size for each collection. Opening a
field replaces a block by every way of cutting it that the view and the
gap allow. Expressions are built from the constructors of the type, the
operations already derived and calls to the unknown operation. Such a
call has the specified effect by induction. It must receive strictly
fewer entries, or a proper part of an input and no other entry.

An expression is accepted for the classes on which its sequence equals
the required one and no constructor breaks an invariant. If no
expression covers every class, the solver observes something. It opens
a field, compares two keys or two sizes, or names an intermediate
result. Each outcome becomes a smaller problem.

The order of discovery is not declared. An operation that cannot be
derived waits until others are known. If a round adds nothing, the
build stops. The search is bounded, so a failure does not prove that no
program exists.

### Helpers nobody wrote

`MaxGap` cannot survive an insertion unless something repairs the tree.
When the declared operations are not enough, the solver states helpers of
its own from the view: fill a variant, join its factors whatever their
sizes, join two collections, and take the first entry apart. They go
through the same search and the same proof. The module keeps those that
serve. For the map these are `NodeBalanced`, `MapJoined` and the two
halves of its first entry, and `map.eq` mentions none of them.

Two collections of any sizes need another induction. The solver first
derives the join of trees with equal sizes and records how much taller
than its inputs the result can be. It uses these bounds for a difference
of one, then two, until they stop changing. Then it asks for one plan
that meets the bounds at every difference. For `NodeBalanced` this gives a
recursive join with single and double rotations. No rotation is known
to the compiler.

### Checking every size

The search works on collections of small sizes, so its answer could fail
on larger ones. A second program, which shares no reasoning with the
search, reads the finished plan and the laws. It follows the plan once
on inputs of unknown content and unknown size.

- A sequence is a product of entries and blocks. Opening a collection
  replaces a block by its parts, and two results are equal when the
  products are.
- A size is an unknown integer. `Maximum`, `MaxGap` and every comparison
  add linear inequalities, and a branch whose inequalities contradict
  each other is never taken.
- A call has the effect that its law states and nothing more. A call of
  the plan to itself must receive fewer entries, or as many in fewer
  variants, or two collections closer in size.

It then has to prove that the result is the sequence of the law, that
the entries stay in order, that every construction respects the gap and
that the plan ends. For `NodeBalanced` it also proves by induction how much
taller than its inputs the result can be. If one proof fails, the plan
is discarded and the build derives nothing from it.

A test sabotages each plan of the map, the set and the rope in every
place, one variable, operation, bound or branch at a time. No plan that
gives a wrong result on a real tree is accepted. The checker also refuses
wrong plans that the trees do not catch, such as a `Contains` that looks
for the entry of the collection instead of the key it was given.

The checker trusts three things: the laws themselves, the meaning of the
primitives, and the translation of a plan to Canon and then to Wasm. The
tests of generated programs cover that last step for the inputs they
run, not for all of them.

Every plan also runs during the build on real collections, all the small
ones and the sparsest and fullest of each height up to eight.
The runs also count steps. After every operation is known, the solver
looks for a plan that replaces a costly recursion by other operations.
`MapJoined` first descends one side and repairs at every level. The second
plan removes the lowest entry of the right side and repairs once. It
takes 40,892 steps instead of 75,728 on the same samples and is kept.

### Changing the type or the laws

The names carry no meaning. A test renames every type and operation of
the map and sets the gap to two. The trees it builds are decoded and
checked on both backends. Three other types have no counterpart in the
prelude.

- A list that grows at its end.
- A tree without a balance invariant. Its operations compare no sizes.
- A rope, whose entries are in its leaves. The join found for it has
  double rotations and keeps the balance.

Changing the image of an operation changes the program. Keeping
`[Equal]` in the image of an insertion preserves the old value, and
leaving it out toggles membership. A missing variant, a repeated child,
an unordered image, overlapping laws or a size that no field caches fail
the build.

A view needs an entry with the same fields in every variant. Sizes
combine with `Maximum` and `Sum` only, and an operation takes at most
one key. The representation, the primitives, the mapping from plans to
Canon and Wasm lowering remain trusted. The notation is private to
prelude equations and remains experimental.

## Numbers written as digits

A list can stand for an integer instead of a sequence. The view gives
the value of a list once.

```text
Limbs {
    [] = 0
    [Int] ++ Limbs = Int + 1073741824 * Limbs
    Int = 0..1073741823
    LimbsShift = 0..
    LimbsTimes = 0..1073741823
}

Limbs * LimbsMinus => Limbs {
    F = Limbs - LimbsMinus
    LimbsMinus = 0..Limbs
}

Limbs * LimbsPlus => Limbs {
    F = Limbs + LimbsPlus
}

Limbs * LimbsShift => Limbs {
    F = Limbs * 2^LimbsShift
}

Limbs^2 => LimbsBelow {
    F = Limbs.1 < Limbs.2
}
```

The float printer rests on these operations. No equation mentions a
carry, a borrow or a recursion.

The solver works on polynomials over the values of the inputs. Opening
a list replaces its value by a digit plus the base times the rest. The
part without lists, modulo the base, is the digit of the result. What is
left over, divided by the base, must be the polynomial of a call on
shorter lists.

For an addition that polynomial has one more term, the quotient of two
digits. No operation accepts it. The solver then introduces one with an
extra input, `LimbsPlusCarry`, and looks for its body in the same way.
The range of the carry grows until no call leaves it. It is 0 to 1 for
an addition and -1 to 0 for a subtraction or a comparison, which is the
borrow. For the shift, the solver also moves 30 bits at a time, because
the power of two that divides the base is 2^30.

Each step is an identity between polynomials and the induction is on
the length of a list, so nothing bounds the size of the numbers. The
range of every intermediate integer is computed and must fit 64 bits.
The product by an unbounded `LimbsTimes` is refused for that reason. A
subtraction that does not state `LimbsMinus = 0..Limbs` is refused
because its result could be negative.

Among the programs found, the solver keeps the one that takes fewer
steps on small and extreme inputs, unless a smaller program is nearly as
fast. The same runs check the results. The solver derives the six
operations in 0.3 seconds.

A test changes the base to 7, 1000 and 2^30, puts the digit of weight
one at either end and compares both backends with the integers of Rust.
It also asks for `F = Digits * Times`, which the prelude does not have.
The solver finds long multiplication from the addition and the product
by a digit.

## Decision tables

```text
<T, E>(List<E> * Result<T, E>) => Eq {
    Observe Err<E> + Ok<T> = Result
    Err<E> = List -> Eq(List(E))
    Ok<T> = False()
}
```

Row order has no significance. An underscore skips an observation.
At each reachable prefix the rows must either all skip a column or
all use it. A missing case, an overlap, an unknown outcome or an
unused observation fails the build. Canon checks the generated matches
against the actual types. The table guarantees a single expression
per path. It cannot establish that the expression is right.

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

Outside maps, sets and numbers, the checks reason about partitions and
abstract traversals. Primitive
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
