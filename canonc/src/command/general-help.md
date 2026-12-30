canon - the Canon language compiler

Usage: canon <command> [args]

A target is either a package directory (a `src/` tree of `.can`
files; entry files are found by shape, no filename is special),
a workspace directory (one whose immediate subdirectories are
packages), or a single `.can` file. When omitted, defaults
to the current directory.

Commands:
  run [target] [-p name] [--addr <ip:port>] [args...]
                            Compile and run a Canon program. HTTP handlers,
                            web apps, and fullstack packages are served on
                            `--addr` (default 127.0.0.1:8080). A built
                            `.wasm` runs as is, or serves on `--addr`.
  build [target] [-p name]  Compile to a WASM component (.wasm)
  check [target] [-p name] [--fix]
                            Check canonical form, sort order, and types.
                            With `--fix`, rewrites what is mechanically
                            fixable (formatting, ordering) in place first.
  doc [package]             Render the package's API reference — every type,
                            what constructs it, and what it pipes into — as a
                            static site under `<package>/build/doc/`.
  test <file.can | dir>     Run tests (`Shout("hi") = "hi!"`). A
                            directory runs every `*_test.can` file under it
                            in one process, sharing setup across files.
  inspect <file.can>        Print the tree the file is read as
  bindgen <wit-or-wasm> [-o <dir>]
                            Generate Canon bindings from a WIT package or WASM component
  add <package> [target]    Add a dependency to `<target>/src/`: a name that
                            ships with the toolchain (`canon/sandbox`), or a git
                            repository at a tag (`<git-url>@<tag>`). With no
                            package, lists what ships.
  publish <oci-ref> [target] [-p name]
                            Build the target and push its component to an
                            OCI registry (shells out to `wkg`)
  lsp                       Start the Language Server Protocol server
  upgrade [--check]         Update the active toolchain
  use [stable|nightly]      Show the active toolchain, or make this
                            directory (and below) use one — installing it
                            if needed. Run in ~ to set it for everything.
  stable|nightly <command>  Run one command with that toolchain
                            (e.g. `canon nightly run app.can`)
  --version, -V             Print version
  help                      Print this message