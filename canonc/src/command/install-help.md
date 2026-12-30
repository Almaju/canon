Usage: canon install [target]

  target       The project directory (containing `wit/`).
               Defaults to the current directory.

For every WIT source under `<target>/wit/` (a `.wit` file or a
directory of them), materializes the corresponding Canon bindings
into `<target>/bindgen/` under `<ns>/<pkg>@<ver>/<iface>/main.can`.
Wasm-component sources (`*.wasm`) are recorded as deferred.