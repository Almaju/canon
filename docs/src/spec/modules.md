# Modules and Packages

## Files and Modules

- Source files are named in **kebab-case**: `note.can`,
  `http-server.can`, `io-error.can`.
- A file **must declare the type or function it is named after**:
  `http-server.can` declares `HttpServer`, `ends-with.can` declares
  `endsWith`. The conversion to kebab-case is mechanical.
- A **module is a folder**. There is no `mod` declaration; directory
  structure is the module structure, and a package is the root folder
  of its tree of modules. Two modules may declare the same name.
- A package's entry point is found by **shape, not filename**: the
  `src/` file that declares a world-shaped entry
  ([Functions](./functions.md)) is the entry file, whatever it is
  called. No filename is reserved — entry declarations are anonymous
  in the language, and the filesystem follows the same rule.

## Imports

A file names three kinds of declaration. Its **own folder's** it
reaches by the name -> file convention: mentioning `User` loads the
`user.can` beside it. The **prelude's** (`canon`) are global. Every
other one -- from another folder of its package, a dependency, or the
project's bindings -- it **imports**, one line per module at the top
of the file, the names it takes from there joined by `*`:

```text
Shouted <- greet
Id * Name <- user

Stdout => Run {
    Id("ada") -> print(Stdout)
    Name("Ada") -> print(Stdout)
    Shouted("hello") -> print(Stdout)
    Ok()
}
```

`Id * Name <- user` reads "`Id` and `Name` come from `user`" -- the
`*` of a product, read as *and*. The path names a
folder from its package's root: folder names as written, in
kebab-case and without their `@version`, joined by dots (`north.user`,
`wasi.clocks.monotonic-clock`), and the root itself by the package's
name. In another package the path starts with that package's name --
`canon` for the standard library, the `<name>` of a
`<name>@<version>` dependency (`greet`, `greet.loud`); the local
package's name is its directory's. An import
loads the files of that folder that declare the name, binding files
and dependencies included.

The lines are derived, not chosen: a file imports exactly the names
it takes from outside its folder and the prelude, a line per module
sorted by path, its names sorted, and
`canon check --fix` writes them. A missing line, a line nothing uses,
and a line that restates what resolves without it are each an error
the fix repairs. A name two modules declare that the file doesn't
import is ambiguous -- only the author can pick, so the error lists
the imports that would. After its import a name is written bare
throughout the file, so a file names one declaration per name: to use
two `Id`s, split the file.
A field read needs no import: it is reached through its record, so
`Row.Value` reads the `Value` that `Row` declares, whichever module
that is from.

A type the file's own package declares shadows the prelude's -- in the
file's own folder bare, in another folder through its import: a project
is free to name its types without consulting the standard library's
list. A dependency's type does not shadow it: where a dependency and the
prelude both declare a name, the name is ambiguous in the local package
until a file imports the one it means (`Key <- redis` or `Key <- canon`),
so a package may use the prelude's names and a program never takes the
wrong one silently. Two declarations with the same body in one package are one type
wherever they sit (`Length = Int` in two files). Constructor families
span files: a file's `Model => Html` constructs whichever `Html` the
file names, and an import brings the name with its constructors and,
for a union, its variants -- no wildcards, no aliasing. A name that
resolves nowhere is left for the checker, which reports the undefined
name with full type context -- unless a file in the folder *declares*
that name without being named after it, which the loader reports
directly: the fix is the file's name, not the call site the checker
would point at.

Version pins live in the filesystem, never in source: a dependency is
the entry `<name>@<version>` of `src/`, its name is the pin, and an
import of `Decoder` carries no `@version`.

## Visibility

Everything is **public**. There is no `pub`, no private modifier.
Encapsulation matters in one place, protecting a type's invariants, and
that is handled by [validated constructors](./types.md#validated-constructors):
declaring a constructor replaces the implicit total one, and only
functions in the type's own file can touch the raw representation.

## No Manifest

There is **no package manifest**: wherever a config file would
restate what the file structure already says, Canon keeps the file
structure and removes the file (the toolchain keeps its `use` registry
outside the project for the same reason). A project is defined
entirely by its layout:

| Path | Meaning |
|---|---|
| `src/` | the package's sources — a `src/` tree of `.can` files makes the directory a package; the directory's name is the package's name. Entry files are discovered by shape: one file declaring a world-shaped entry is the program; a file declaring an HTTP entry beside a file declaring the web triple is a **fullstack package** (`canon run` serves both on one address, `canon build` writes both artifacts into `build/`); zero entries is a **library**, whose files at the top of `src/` `canon build` makes a component exporting their constructors ([Publishing a library](../reference/deploying.md#publishing-a-library)); two of the same world is an error |
| `wit/` | external imports: every immediate entry is a WIT source — a `.wit` file, a directory of them, or a `.wasm` component |
| `bindgen/` | bindings `canon install` materialized from `wit/` (derived; conventionally gitignored) |
| `components/` | components the package ships, `.wasm` files exporting interfaces its `wit/` declares; linked into every program built with the package |
| `build/` | compiler output (gitignored) |

The nearest ancestor directory carrying one of these markers is the
project root; `wit/` and `bindgen/` are resolved there. A dependency
keeps its own `wit/` and `bindgen/` at its root.

## External Imports (`wit/`)

Dropping a WIT source under `wit/` *is* the import declaration.
`canon install` (run explicitly, or implicitly by
`canon build`/`run`/`check`/`test` when the bindings are stale)
materializes every source into `bindgen/` as binding files
([Compilation and the ABI](./compilation.md#binding-files)), laid out
as `bindgen/<ns>/<pkg>@<version>/<iface>/main.can` — one module per
interface, so two interfaces may declare the same name; versions come
from the WIT sources themselves. A `.wasm` component under `wit/` is recorded
as deferred until build-time composition lands. Each vendored dependency's
`wit/` is installed the same way into its own `bindgen/`, a module tree of
its package, so its sources import its bindings by the path they use in its
own repository; the program imports the WIT of every package it is built
from.

A package may also ship what it imports: each component under
`components/`, the project's own or a dependency's, is linked into the
program by `canon build`, `run` and `test`, so the interfaces it exports
become part of the built `.wasm` instead of imports a host must provide.
The `sqlite` package works this way: its `wit/` declares `spin:sqlite`, and its
`components/sqlite.wasm`, SQLite built for WASI, exports it. Under any
WASI runtime, a database is then a file in the program's directory.

## Dependencies

A dependency is an entry of `src/` named `<name>@<version>`, the name
being the pin — there is no `canon.lock`. The entry is either a
directory, the other package's sources in place, or a **pin**: a file
whose one line is the git repository the package comes from. The two
are the same to a program — `Shouted <- greet` either way — as a
folder of one's own sources and a module are; a version in the name is
what makes it another package, whose imports start from its own root.

```text
src/
  main.can
  user/            a module of this package
  crypto@0.1.0/    a dependency, in place
  mcp@0.2.0        a dependency, pinned: https://github.com/Almaju/canon-packages//mcp
```

A pin is fetched on first use, by `canon check`, `build`, `run` or
`test`: the repository is cloned at the tag `v<version>` (for a
`<git-url>//<folder>` pin, the folder's own tag `<folder>@v<version>`)
and its `src/`, `wit/` and `components/` land once in a store,
`~/.canon/deps/` (`$CANON_INSTALL/deps/`). A dependency's own
dependencies are entries of its `src/` like any other, so they come
with it: depending on a package commits one line. A project holds one
version of each package; two entries reaching one at two versions are
an error.

`canon add` writes the entry. `canon add <ns>/<name>` copies a package
that ships with the toolchain (`canon add` alone lists them) at the
toolchain's version; `canon add <git-url>@<tag>` fetches the tag and
writes the pin (`https://github.com/acme/greet@v1.2.0` writes
`src/greet@1.2.0`), so publishing a package is pushing a tag. A
repository holding several packages names one by its folder after
`//`, and versions each folder by its own tag `<folder>@<tag>`:
`https://github.com/acme/packages//rust@v0.1.0` fetches the tag
`rust@v0.1.0` and writes `src/rust@0.1.0`. An entry at another version
is replaced, and removing a dependency is deleting its entry.

## Workspaces

A workspace is a directory of packages: any directory that is not
itself a package but whose immediate subdirectories include packages.
There is no member list — adding a package subdirectory adds a member.
`canon build` builds every member (each into its own `build/`);
`canon run -p foo` selects one.

## Bundled Packages

The standard library is the bundled package named `canon` — the
namespace alone, no second segment — and ships inside the compiler
binary. It is pre-installed but
indistinguishable from any other package at the language level: it
vendors its WIT imports under `wit/wasi/`, and its bindings are
generated by the same `canon install` mechanism user packages use.
There is no privileged stdlib path.

The packages beside it in the binary — `canon/<name>`, the ecosystem
built on the prelude — are not resolved by name: a program sees one
once `canon add` has put it in `src/`. The prelude's names
are the only global ones.
