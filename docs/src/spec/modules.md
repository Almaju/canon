# Modules and Packages

## Files and Modules

- Source files are named in **kebab-case**: `note.can`,
  `http-server.can`, `io-error.can`.
- A file **must declare the type it is named after**: `http-server.can`
  declares `HttpServer`. The kebab-case name is the mechanical
  conversion of the PascalCase type name.
- A **module is a folder**. There is no `mod` declaration; directory
  structure is the module structure, and a package is the root folder
  of its tree of modules. Two modules may declare the same name.
- A package's entry point is found by **shape, not filename**: the
  `src/` file that declares a world-shaped entry
  ([Functions](./functions.md)) is the entry file, whatever it is
  called. No filename is reserved — entry declarations are anonymous
  in the language, and the filesystem follows the same rule.

## Imports

There is **no import statement**. A reference *is* the import:
mentioning `User` in a file that doesn't define it loads `user.can`.
Wherever choice is discretionary, Canon removes the concept -- and an
import line is pure ceremony once files are named after what they
declare.

For a reference to a name `Z` the current file does not define, the
loader searches:

| Location | Rule |
|---|---|
| the file's own directory tree | name -> file convention: `z.can` or `z/main.can` (kebab-case of `Z`), recursively, skipping `deps/` and `bindgen/` |
| the project's `bindgen/` tree | by declared name -- binding files declare functions whose names don't kebab back to their file (`getRandomU64` lives in `random.can`) |
| the project's `deps/` tree | vendored packages, by declared name |
| the bundled packages (`canon`) | by declared name; the stdlib's hand-written wrappers shadow its internal bindgen substrate |

**A name resolves in three circles: the file's own module, the rest
of its package, then every other package.** The first circle that
declares the name wins; two declarations in one circle are ambiguous,
and the error names the spellings that reach each one. So a module's
own declaration shadows its sibling modules', and a package's shadows
every other package's -- a project is free to name its types without
consulting the standard library's list -- but no module of a package
outranks another, and no package outranks another: a type two *other*
packages declare (the prelude and a dependency, or two dependencies) is
ambiguous. Two declarations with the same body are one type wherever
they sit (`Length = Int` in two files), so only differing ones contest
a name. Constructor families are exempt: a file's `Model =>
Html` constructs whichever `Html` its package resolves to, and members
load from every package that declares one. A name that resolves
nowhere is left for the checker, which reports the undefined name with
full type context -- unless a file in the tree *declares* that name
without being reachable under it, which the loader reports directly:
the fix is the file's name, not the call site the checker would point at.

## Qualified Names

A shadowed or ambiguous declaration is reached by its **qualified
name**: module names as written -- folders in kebab-case, without
their `@version` -- each followed by a dot, then the type. The
qualifier is the shortest run of folders, ending at the declaration's
own, that no other declaration of the name in its package ends with;
it starts with the package's name when another package declares the
name too -- `canon` for the standard library, the `<name>` of
`deps/<ns>/<name>@<version>/` for a dependency, the project
directory's name for the local package. A declaration at a package's
root is spelled by the package's name alone.

```canon
Key = Int

Unit => Program {
    Key(7) -> Print
    Map<String, String>()
        -> Insert(canon.Key("a") * Value("1"))
        -> Keys
        -> Json
        -> Print
    Ok()
}
```

Within one package, two modules each declaring `Id` -- `user/id.can`
and `billing/id.can` -- are `user.Id` and `billing.Id` from anywhere
but their own folders, where the plain `Id` is the folder's own. Were
there `north/user/id.can` and `south/user/id.can`, the run would grow
to `north.user.Id`. The prelude's two clocks are `monotonic-clock.Now`
and `system-clock.Now`, its five WASI error codes `cli.types.ErrorCode`,
`filesystem.types.ErrorCode`, `http.types.ErrorCode`,
`sockets.types.ErrorCode` and `ip-name-lookup.ErrorCode`.

The qualified spelling is one token, usable wherever a type name is:
in a signature, a product, a dispatch pattern, a pipe target, or a
constructor call. It reaches a declaration and never makes one --
`canon.Key = Int` is a parse error -- and it is the *only* spelling
of a contested name: `canon.Padded` when nothing shadows `Padded` is an
error, because the plain name is the one form, and so is a qualifier
longer or shorter than the shortest run that tells the declarations
apart. Alphabetical order places a qualified name where its plain name
would go.

A resolved reference brings the type **with its constructor and
methods** (no wildcards, no aliasing -- there is nothing to write).
This is why the naming convention has teeth: files are
`kebab-case.can` of the PascalCase type they declare, so "which file
defines `HttpServer`?" has exactly one mechanical answer, and the
compiler applies it so you never write it down.

Version pins live in the filesystem, never in source: a vendored
package occupies `deps/<ns>/<name>@<version>/`, the directory name is
the pin, and a reference to `Decoder` carries no `@version`.

## Visibility

Everything is **public**. There is no `pub`, no private modifier.
Encapsulation matters in one place, protecting a type's invariants, and
that is handled by [validated constructors](./types.md#validated-constructors):
declaring a constructor replaces the implicit total one, and only
functions in the type's own file can touch the raw representation.

## No Manifest

There is **no package manifest**. `canon.toml` left the language the
same way the import statement did: wherever a config file would
restate what the file structure already says, Canon keeps the file
structure and removes the file (the toolchain keeps its `use` registry
outside the project for the same reason). A project is defined
entirely by its layout:

| Path | Meaning |
|---|---|
| `src/` | the package's sources — a `src/` tree of `.can` files makes the directory a package; the directory's name is the package's name. Entry files are discovered by shape: one file declaring a world-shaped entry is the program; a file declaring an HTTP entry beside a file declaring the web triple is a **fullstack package** (`canon run` serves both on one address, `canon build` writes both artifacts into `build/`); zero entries, or two of the same world, is an error |
| `wit/` | external imports: every immediate entry is a WIT source — a `.wit` file, a directory of them, or a `.wasm` component |
| `bindgen/` | bindings `canon install` materialized from `wit/` (derived; conventionally gitignored) |
| `deps/` | vendored Canon-package dependencies, `deps/<ns>/<name>@<version>/` — the directory name is the pin |
| `build/` | compiler output (gitignored) |

The nearest ancestor directory carrying one of these markers is the
project root; `wit/`, `bindgen/`, and `deps/` are resolved there.

## External Imports (`wit/`)

Dropping a WIT source under `wit/` *is* the import declaration.
`canon install` (run explicitly, or implicitly by
`canon build`/`run`/`check`/`test` when the bindings are stale)
materializes every source into `bindgen/` as binding files
([Compilation and the ABI](./compilation.md#binding-files)), laid out
as `bindgen/<ns>/<pkg>@<version>/<iface>/main.can` — one module per
interface, so two interfaces may declare the same name; versions come
from the WIT sources themselves. A `.wasm` component under `wit/` is recorded
as deferred until build-time composition lands.

## Dependencies (`deps/`)

A dependency is a Canon package vendored under
`deps/<ns>/<name>@<version>/`. **The directory tree is the lockfile**:
the version pin is the directory name. There is no `canon.lock`.

`canon add` does the copy. `canon add <ns>/<name>` vendors a package
that ships with the toolchain (`canon add` alone lists them) at the
toolchain's version; `canon add <git-url>@<tag>` clones a git tag and
vendors the repository's `src/` (`https://github.com/acme/greet@v1.2.0`
lands under `deps/acme/greet@1.2.0/`), so publishing a package is
pushing a tag. A copy at another version is replaced — the loader
accepts one version of a package — and removing a dependency is
deleting its directory.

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
once `canon add` has vendored it under `deps/`. The prelude's names
are the only global ones.
