# Types and Functions

A Canon program names two things: **types** and **functions**. There is
no keyword to tell them apart, because the right side of `=` does. An
arrow there makes a function, anything else makes a type, and the case
of the name follows:

```
Percent = Int                              # a type: a set of values
take<T> = Int * List<T> => List<T>         # a function: from values to values
```

A capital on a function, or a lowercase type, is a compile error. So a
name read anywhere says which it is: `list -> take(3)` applies
something, `42 -> Percent` builds a `Percent`.

"Names lie; types don't" still rules out every other name. There are no
local variables and no parameter names; a body reads each input by its
type.

## Constructor or Function

What an arrow gives back decides whether it needs a name.

- **Something new is constructed.** The result type is the name, so the
  arrow has none:

  ```
  String => Result<Url, InvalidUrl> { ... }        # the Url constructor
  <K, V>(Unit) => Map<K, V> { ... }                # the empty-map constructor
  Request => Response { ... }                      # an entire HTTP service
  ```

  The constructed type is the return type with
  `Result`/`Option`/`Future` peeled. In expression position the same
  arrow is a lambda, and every dispatch arm is one.
- **Otherwise the types cannot name it.** `sort` and `reverse` are both
  `List<T> => List<T>`, and `contains` answers a `Bool` as `ge` does. These
  are functions, and the name says which one
  ([Functions § Named Functions](./functions.md#named-functions)).

**Both form families.** `Json` has a constructor from `Bool`, `Float`,
`Int` and `String`; `length` is defined for `Map`, `Set`, `String` and
`List`. There is at most one implementation per (name, input product)
pair in the whole program. Overloads and traits are this one concept.

## Traits

A **trait** is a function that several types provide, declared over a
bare type parameter:

```canon
Side = Int

Square = Side

large<T: size> = T => Bool

size<T> = T => Int

size = Square => Int

Square -> size = Square.Side -> product(Square.Side)
T -> large = T -> size -> gt(5)
```

`size<T> = T => Int` says what the function takes and gives, `size =
Square => Int` provides it for `Square`, and the bound `<T: size>` asks
for it. The prelude's `ord` works this way: `ord = Ticket^2 => Order`
makes a list of tickets sortable.

## Three Operators

| Symbol | Job | Editor completion after it |
|---|---|---|
| `->` | **execute** -- the only call / pipe / construct / dispatch form | functions whose input product contains the left value's type |
| `.` | **read** -- field access only | the value's fields/components |
| `=>` | **declare** -- every function / constructor / lambda / dispatch arm | -- |

`.` and `->` do not compete to mean "call", so `.` completion offers
fields and `->` completion offers every operation reachable from the
value's type. A `->` at a declaration site is a parse error:

```
(From * String * To) => Slice { ... }          # declare
string -> substring(From(1) * To(4))           # execute
```

## What Replaces Each Kind of Function

- **Conversions and creations** are constructors: `openFile` ->
  `File(Path)` ([Types § Conversions](./types.md#conversions)).
- **Accessors** construct the accessed thing: `map -> Value("k")?`
  reads "the Value in this Map at this key, which might not exist."
- **Operations that give a type back**, and questions answered by a
  `Bool` or an `Int`, are functions.
- **Commands whose argument is data** take a
  [message](./functions.md#messages).
- **Effects produce evidence**: a write returns `Written = Path`; a
  function accepting `(Written)` requires proof the write happened
  ([Effects](./effects-and-async.md)).
- **Entry points** are world shapes selected by signature
  ([Functions § The Entry Point](./functions.md#the-entry-point)); a
  literal `main` name is an error.
- **The FFI boundary**: generated bindings mint a result newtype per
  WIT function (`Int => ExitWithCode { "exit-with-code" }`)
  ([Compilation § Binding Files](./compilation.md#binding-files)).

## Name Resolution

Names recur across files (`Value`, `Key`, `length`), so:

1. **Structurally identical types are one type**: `Key<K> = K` in two
   files merges, and the constructors beside them become one family.
   *Differing* bodies under one name are a hard error.
2. **Functions co-resolve across files**; the error is input overlap,
   not co-declaration.
