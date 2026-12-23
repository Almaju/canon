# Stable Sort

`list -> sort` puts the smallest elements first. Tickets **A** and **C**
below both have priority 2. **B** moves ahead of them and **A** stays
ahead of **C**. The program prints `BAC`.

```canon,run
Id = String

Priority = Int

Ticket = Id * Priority

ord = Ticket^2 => Order {
    Ticket.1.Priority -> ord(Ticket.2.Priority)
}

Stdout => Run {
    List(
        Id("A") -> Ticket(Priority(2))
        * Id("B") -> Ticket(Priority(1))
        * Id("C") -> Ticket(Priority(2))
    )
        -> sort
        -> folded("" * (String * Ticket) => String { `{String}{Ticket.Id}` })
        -> print(Stdout)
    Ok()
}
```

`ord = Ticket^2 => Order` chooses the key. Swap `.1` and `.2` in that line's
body to get decreasing priority. The output becomes `ACB`. Reversing
the sorted list would produce `CAB` and break the tie.

## Which comparisons work?

An order for sorting may tie distinct values. Every pair must be
comparable, comparing a value with itself must give `Equal`, exchanging
the inputs must exchange `Less` and `Greater`, and the induced “at most”
relation must be transitive. This is a **total preorder**.

The prelude's `<T: ord>` bound is used by sorting and ordered operations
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
  guarantee for `sort` is conditional on those laws.

For floats the numeric values come first, with the two signed zeros tied.
All NaNs form a single group after positive infinity. Sorting preserves
their relative order. Map lookup and set insertion treat NaNs as one key. Set
membership and removal still use IEEE `eq`, so a NaN fails those checks
even when a NaN is present.

## The laws

`sort.can` gives `sort<T: ord> = List<T> => List<T>` two [laws](./laws.md) and
no body:

```canon
List -> sort -> Ascending = True()
List -> sort -> Ties(T) = List -> Ties(T)
```

- `Ascending` means each element is at most its successor.
- `Ties` selects the complete sequence of elements that compare `Equal`
  to a value, whichever it is. For tickets A, B, C with priorities 2, 1,
  2, the only valid result is B, A, C.

For a total preorder, the groups partition the input. The first law
fixes the order of the groups and the second fixes their contents,
including duplicates. This characterizes a unique stable sort.
Picking the right key for a business rule remains the author's decision.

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

`canon doc packages/canon` shows the laws beside the body found. They
mention no midpoint, recursion or cursor. The compiler knows how to lower
a two-cursor plan. It cannot discover an arbitrary new algorithm from a
mathematical statement.
