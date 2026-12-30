Usage: canon bindgen <wit-or-wasm> [-o <dir>]

  <wit-or-wasm>   A `.wit` file, a directory of `.wit` files, or a
                  WebAssembly Component `.wasm` whose embedded WIT will
                  be extracted.
  -o <dir>        Output root (default: current directory).

Bindings are written as `<dir>/<namespace>/<package>@<version>/<interface>/main.can`,
e.g. `wasi/clocks@0.3.3/monotonic-clock/main.can`.