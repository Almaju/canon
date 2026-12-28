# Stable Sort

`Sorted(List)` puts the smallest elements first. Tickets **A** and **C**
below both have priority 2. **B** moves ahead of them and **A** stays
ahead of **C**. The program prints `BAC`.

```canon,run
Id = Text
Priority = Int

Run -> Nothing ! Output
  ! new Output
    = old Output
        then Folded(
               Sorted(
                 Ticket(Id = "A" & Priority = 2)
                   then Ticket(Id = "B" & Priority = 1)
                   then Ticket(Id = "C" & Priority = 2)
               )
               & Shown = ""
               & (Shown & Ticket -> Shown = "{Shown}{Id(Ticket)}")
             )

Shown = Text
Ticket = Id & Priority

Ticket 1 & Ticket 2 -> Order
  Order = Order(Priority(Ticket 1) & Priority(Ticket 2))
```

`Ticket 1 & Ticket 2 -> Order` chooses the key. Swap `Ticket 1` and
`Ticket 2` in its law to get decreasing priority: the output becomes `ACB`.
Reversing the sorted list would give `CAB` and break the tie.

## Which Comparisons Work?

An order for sorting may tie distinct values. Every pair must be
comparable, a value compared with itself must be `Equal`, exchanging
the inputs must exchange `Less` and `Greater`, and "at most" must be
transitive. This is a **total preorder**.

Sorting, and the ordered operations on maps and sets, ask for one with
`where Order(T)`.

- The build checks the comparison tables for `Int`, `Text` and `Float`.
  A type made of one of them takes its order unless it says another.
- Comparing the same part of both values, in either direction, is as sound
  as the order of that part. Answering `Equal` for every pair puts them all
  in one group.
- Answering `Greater` or `Less` for every pair contradicts itself, and is
  refused. Any other comparison is accepted as written, one by name then
  by date for instance: its author answers for it, and what is guaranteed
  of `Sorted` depends on it.

For floats the numeric values come first, with the two signed zeros tied.
All NaNs form a single group after positive infinity. Sorting preserves
their relative order. Looking up in a map and adding to a set treat NaNs as
one key. Asking a set whether it contains one, and removing it, still use
IEEE equality, so a NaN fails those checks even when a NaN is present.

## The Laws

`sort.can` gives `List(T) -> Sorted(T) where Order(T)` two
[laws](./laws.md) and nothing else:

```canon
  Ascending(Sorted(List)) = True
  Ties(Tied = T & Sorted(List)) = Ties(Tied = T & List)
```

- `Ascending` means each element is at most the next.
- `Ties` selects the complete sequence of elements that compare `Equal`
  to a value, whichever it is. For tickets A, B, C with priorities 2, 1,
  2, the only valid result is B, A, C.

For a total preorder, the groups partition the input. The first law
fixes the order of the groups and the second fixes their contents,
including duplicates. This characterizes a unique stable sort.
Picking the right key for a business rule remains the author's decision.

## What Runs at Build Time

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

`canon doc packages/canon` shows the laws. They
mention no midpoint, recursion or cursor. The compiler knows how to lower
a two-cursor plan. It cannot discover an arbitrary new algorithm from a
mathematical statement.
