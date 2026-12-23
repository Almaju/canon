# Known Codegen Gaps

A few features parse and type-check structurally but are not implemented by
the code generator yet. Accepting them would be a silent trap — the program
passes `canon check`, then fails (or miscompiles) at `canon build`. So the
checker rejects them: reaching one of these features from the entry point is
a hard error, the accepted language and the implemented language stay the
same set, and a clean check guarantees the build won't fail in code
generation. Each gap below is a self-contained future PR; closing one
deletes its error.

This page is the canonical list. The checker's `CODEGEN_GAPS` table
(`src/checker/mod.rs`) mirrors the rejected features, `canon install`'s skip
reasons (`src/bindgen/emit.rs`) mirror the unbindable WIT shapes, and tests
pin both to this page, so the list stays in one place.

## binding parameters and results beyond the lowered shapes

A binding's result is read back from its WIT, whatever it nests:
scalars of every width, strings, resource handles, lists, options,
results, records, variants, enums, and lists of tuples whose parts
share one type (each a named `T^N`) land in Canon's own layout, so
`Result<List<Row>, Error>` from a database interface dispatches like any
Canon value. Its parameters are a scalar, a string, a handle, or a list
of any value a result can be, written out in the WIT's layout (a
statement's `list<value>` of a variant, a `list<u8>`). A binding past
either — a record, option or variant parameter outside a list, a tuple
of mixed types, flags or `char` anywhere — is rejected.

## fused and stream-carrying bindings in the `wasi:http/service` world

An HTTP handler program (`Request => Response`) imports any binding a CLI
program can, past the `wasi:http/service` world's own interfaces: the
component then needs a host that provides them (Spin provides
`spin:sqlite`, for instance). The exceptions are the sequences codegen
fuses for the CLI world — a file's `Read` and `Write`, a
`Socket`, the `Bytes` written to it and what it has `Received`, a `Stream<String>` piped to stdout — and any binding whose WIT carries a
`stream` or `future`, such as `Stdin -> Read`. The restriction applies to the
externs a handler can *reach*: codegen compiles the reachable set, so a
binding's unreached siblings are neither linked nor reported.

## `Stream<T>` beyond `Stream<String>`

`Stream<String>` is a value: `Stdin -> Read`, `file -> Read` and
`Request.body()` produce one, a
`List<String>` becomes one with `-> Stream`, and `first`, `folded`,
`mapped`, `take` and the drain into a `String` consume it — see
[Streams](../spec/effects-and-async.md#streams). Its lowering is a
pull-based stage struct: a `wasi:*` binding whose WIT returns
`tuple<stream<u8>, future<result<_, error-code>>>` and takes no stream
or future — `wasi:cli/stdin`'s `read-via-stream`, and the filesystem and
socket functions of the same shape — is spelled `Unit => Result<Stdin,
IoError>` with `Stdin = Stream<String>`, and the code generator imports
the canonical-ABI `stream.read` and `stream.drop-readable` builtins,
reads a chunk per pull, and drops both handles at the end. The one
binding taking a stream, `wasi:cli/stdout`'s `write-via-stream`
(`Stream<String> => Result<Printed, IoError>`), is pumped: codegen makes
a fresh byte stream through the stdout builtins it already imports,
writes each chunk pulled into it, drops the writer, and reads the
completion future. An HTTP handler's `Chunks` response body is pumped the same
way into the response's contents stream, after `task.return` hands the
response to the host.

`wasi:http/client`'s `send` is fused into one round trip: the stdlib
binding takes the request as strings (`Authority * Body * Method *
PathWithQuery * RequestHeaders * Scheme`), codegen builds the `request`
resource through `wasi:http/types`, writes the body into its stream
while the async `send` is in flight, and drains the response body into
the `Fetched` string — so `Url -> Fetched(Client)?` imports only the standard
interfaces.

`wasi:filesystem`'s `read-via-stream`, `write-via-stream` and
`read-directory` are fused the same way: the stdlib binding takes the
path (and the contents),
codegen opens the file under the first preopened directory (`open-at`,
async), then hands back the read stream as a `Stream<String>` — the
descriptor is dropped with it at its end — or writes the contents into
a fresh stream and reads the completion future, or drains the
folder's `directory-entry` stream into one string the stdlib sorts
into `Files` and `Folders`.

`wasi:sockets`' TCP is fused into three bindings over a socket the
generated code keeps beside the handle: `Host * Port => Result<Socket,
SocketError>` looks the host up (`resolve-addresses`, async), creates a
socket and connects it (async) to the first IPv4 address; the command `Bytes *
Socket => Result<Socket, SocketError>` hands `send` a byte stream on
the first write and fills it on every write; `Socket => Result<Received,
SocketError>` takes the stream `receive` hands back on the first read
and reads up to 64 KiB of what has arrived on every read. Listening,
IPv6 and UDP are still the gap.

Everything else about streams is still the gap: a `Stream<T>` whose
element is not a `String` (`List(1 * 2) -> Stream`, a `mapped` lambda
answering an `Int`), a `stream<T>` of any other element type in a
binding's WIT, a stream or future in a *parameter* of any other
binding, a `future` returned on its own, and the HTTP client's body
streamed rather than drained. Any such
program is a checker error; `canon install` skips the WIT shapes it
cannot spell.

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
  interface whose bindings would construct one name (`[method]a.close`
  and `[method]b.close`, both `Close`): the interface is one module, so
  the second is skipped. A resource's constructor, statics and methods
  otherwise bind under their bare name, the resource handle one more
  input (`Connection * Statement => Result<Query, Error>`).
