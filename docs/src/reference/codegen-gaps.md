# Known Codegen Gaps

A few features parse and type-check structurally but are not implemented by
the code generator yet. Accepting them would be a silent trap — the program
passes `canon check`, then fails (or miscompiles) at `canon build`. So the
checker rejects them: reaching one of these features from the entry point is
a hard error, the accepted language and the implemented language stay the
same set, and a clean check guarantees the build won't fail in code
generation. Each gap below is a self-contained future PR; closing one
deletes its error.

This page is the canonical list. The checker's messages
(`canonc/src/checked/`) name the rejected features by their heading here, `canon install`'s skip
reasons (`canonc/src/bindings/`) mirror the unbindable WIT shapes, and tests
pin both to this page, so the list stays in one place.

## binding parameters and results beyond the lowered shapes

A binding's result is read back from its WIT, whatever it nests:
scalars of every width, strings, resource handles, lists, options,
results, records, variants, enums, and lists of tuples whose parts
share one type land in Canon's own layout, so `List(Row) | Error` from a
database interface is answered like any Canon value. Its parameters are a scalar, a string, a handle, or a list
of any value a result can be, written out in the WIT's layout (a
statement's `list<value>` of a variant, a `list<u8>`). A binding past
either — a record, option or variant parameter outside a list, a tuple
of mixed types, flags or `char` anywhere — is rejected.

## `Stream<T>` beyond `Stream<String>`

A `Stream(Text)` is a value: `Read(Input)`, `Read(File)` and the body of a
request give one, a list of texts becomes one, and `First`, `Folded`,
`Mapped`, `Taken` and `Text` read it — see
[Streams](../spec/effects-and-async.md#streams). It holds where its pieces
come from, and gives the next one when asked:

- **Standard input, files and sockets** give a `stream<u8>` with a future
  that says how it ended. The code generator reads a chunk per pull
  through the canonical ABI's `stream.read`, and drops both handles at the
  end.
- **Standard output** takes one: `Printed(Stream)` is pumped, each chunk
  pulled written into a fresh byte stream, then the completion future read.
  A response whose body is `Chunks` is pumped the same way, after the
  response has been handed to the host.
- **`wasi:http/client`'s `send`** is one round trip: the request is built
  from texts, its body written while `send` is in flight, and the response
  body drained into the `Fetched` text.
- **`wasi:filesystem`** opens the file under the first preopened directory
  (`open-at`), then hands back the read stream, writes the contents, or
  drains the folder's entries into the `Files` and `Folders` of `Listed`.
- **`wasi:sockets`' TCP** looks the host up, connects to its first IPv4
  address, and keeps the send and receive streams beside the handle.
  Listening, IPv6 and UDP are still the gap.

Everything else about streams is still the gap: a `Stream<T>` whose
element is not a `Text` (`Stream = (1 then 2)`, a `Mapped` whose passage
answers an `Int`), a `stream<T>` of any other element type in a
binding's WIT, a stream or future in a *parameter* of any other
binding, a `future` returned on its own, and the HTTP client's body
streamed rather than drained. Any such
program is a checker error; `canon install` skips the WIT shapes it
cannot spell.

## a function made anew at each turn of a recursion

A passage that receives a function may hand it on, as it is or wrapped in
another: the code generator writes a copy of the passage for each function
it is given. A passage that wraps the function it receives, then hands the
new one back to itself, would need a copy for every turn:

```
Falling(Int = Int - 1 & (Int -> Bool = Test(Int = Int + 1)))
```

Handing `Test` on as it is, with what changes beside it as a value, says
the same and builds.

## WIT shapes `canon install` skips

Some WIT shapes can't be spotted from Canon source at all — they depend on
type detail the checker never sees (Canon has only `Int`, not `u8`/`u16`/…).
These never enter the accepted language: `canon install` refuses to bind them, reporting the
skip on stderr, so no generated declaration exists to reach. Each skip
reason is a gap in the WIT→Canon emitter:

- **async** — an `async` function; its lowering is the fused shapes'
  alone (see above).
- **parameter** — a parameter the extern lowering can't pass, as listed
  under the binding-shape gap (a hand-written binding to one is a
  checker error where a program reaches it).
- **already names another declaration** — two functions of one
  interface whose bindings would give one name (`[method]a.close`
  and `[method]b.close`, both `Close`): the interface is one module, so
  the second is skipped.
