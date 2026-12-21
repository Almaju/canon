# Stable Sort

`list -> Sort` puts the smallest elements first. Tickets **A** and **C**
below both have priority 2. **B** moves ahead of them and **A** stays
ahead of **C**. The program prints `BAC`.

```canon,run
Id = String

Priority = Int

Ticket = Id * Priority

Ticket^2 => Ord {
    Ticket.1.Priority -> Ord(Ticket.2.Priority)
}

Stdout => Run {
    List(
        Id("A") -> Ticket(Priority(2))
        * Id("B") -> Ticket(Priority(1))
        * Id("C") -> Ticket(Priority(2))
    )
        -> Sort
        -> Folded("" * (String * Ticket) => String { `{String}{Ticket.Id}` })
        -> Print(Stdout)
    Ok()
}
```

`Ticket^2 => Ord` chooses the key. Swap `.1` and `.2` in that line's
body to get decreasing priority. The output becomes `ACB`. Reversing
the sorted list would produce `CAB` and break the tie.

## Which comparisons work?

An order for sorting may tie distinct values. Every pair must be
comparable, comparing a value with itself must give `Equal`, exchanging
the inputs must exchange `Less` and `Greater`, and the induced “at most”
relation must be transitive. This is a **total preorder**.

The prelude's `<T: Ord>` bound is used by sorting and ordered operations
on maps and sets.

- The build checks the comparison tables for `Int`, `String` and `Float`.
  A newtype inherits its base comparison unless it supplies one.
- Comparing the same ordered field on both operands, in either
  direction, inherits the field's laws. Returning `Equal()` for every
  pair puts all keys in one group.
- Returning `Greater()` or `Less()` for every pair violates reflexivity.
  The compiler rejects these contradictions at the bound. It accepts
  custom bodies outside the projection rules, including lexicographic
  comparisons. Their authors must establish the preorder laws. The
  guarantee for `Sort` is conditional on those laws.

For floats the numeric values come first, with the two signed zeros tied.
All NaNs form a single group after positive infinity. Sorting preserves
their relative order. Map lookup and set insertion treat NaNs as one key. Set
membership and removal still use IEEE `Eq`, so a NaN fails those checks
even when a NaN is present.

## What the prelude author writes

Two of the [prelude specifications](./prelude-equations.md) in
`packages/canon/src/` concern sorting.
Application code still uses ordinary Canon and `list -> Sort`.
Equations in `.can` files keep their existing test semantics.

In `ord.eq`, each equation says exactly when an output tag holds.

```text
Ord = Equal + Greater + Less

Int^2 => Ord {
    Greater = Int.2 -> Lt(Int.1)
    Less = Int.1 -> Lt(Int.2)
}
```

There are three possible observations of the two strict comparisons.
For each row the build requires exactly one of `Less`, `Equal`, and
`Greater`. It checks inversion and transitivity of the induced
non-strict comparison. Three ranks cover every ordering of a triple,
assuming the primitive strict order on integers and strings. Adding
an unordered value exposes the problem with these equations on
`Float`. They would identify `1` with `NaN` and `NaN` with `0` while
still putting `1` after `0`. The prelude supplies the missing cases.

```text
Float^2 => Ord {
    Greater = Float.2 -> Lt(Float.1) + LeftNaN
    Less = Float.1 -> Lt(Float.2) + RightNaN
}
```

`LeftNaN` and `RightNaN` each mean exactly one NaN. When both operands
are NaNs the only remaining answer is `Equal`.

In `sort.eq`, `List` denotes the input and `Sort` denotes the unknown output.

```text
<T: Ord>(List<T>) => Sort<T> {
    Sort -> Ascending = True()
    (Pivot<T>) => (Sort -> Ties(Pivot) = List -> Ties(Pivot))
}
```

- `Ascending` means each element is at most its successor.
  The experiment also understands `Descending`.
- For **every** pivot of type `T`, `Ties` selects the complete sequence
  of elements that compare `Equal` to that pivot. Equality here preserves
  each element and its position within the group. For tickets A, B, C
  with priorities 2, 1, 2, the only valid result is B, A, C.

For a total preorder, the groups partition the input. The first law
fixes the order of the groups and the second fixes their contents,
including duplicates. This characterizes a unique stable sort.
The guarantee concerns one input and its output. Picking the right
key for a business rule remains the author's decision.

## What runs at build time

The search enumerates list expressions of up to eight nodes on small
inputs. The examples guide the search. A separate check admits only
plans it can justify by induction.

1. Below length two, return the input. Otherwise the two pieces must
   cover it in order without overlap. Recursive calls must shrink,
   and each piece must be ordered before the two cursors start.
2. Each step emits one head and advances that cursor. The checker
   enumerates the relative ranks of both heads and an arbitrary
   element of the opposite suffix. The emitted head must be no greater
   than any remaining element. A right head may cross only strictly
   greater left elements. With either side exhausted, append the other.
3. Of the accepted plans, the build prefers balanced recursion.
   The generated programs in Cargo's `OUT_DIR` use ordinary Canon.
   The emitter, cursor arithmetic and WebAssembly lowering are trusted.
   The checker establishes the abstract plan's obligations only.

The observations are part of this small build-time experiment. They
have no runtime representation. The generated `Sort<T>` alias preserves
the existing call syntax. A value carrying that name alone provides
no guarantee that a particular input was sorted.

## Inspect the result

From a checkout, run the following commands.

```sh
cargo run -- doc packages/canon
cargo run -- run tests/runtime/stable_tickets.can
cargo test --test prelude_equations
```

Open `packages/canon/build/doc/type/Sort.html` or `Ord.html` to compare
the equations with the generated declarations. The old handwritten
sort chose a midpoint, recursed on both halves and advanced cursors.
The equations mention none of these choices. The compiler still knows
how to lower a two-cursor plan. It cannot discover an arbitrary new
algorithm from a mathematical statement.
