// Compile and run Canon in the browser.
//
// The compiler itself is `canon-compiler.wasm` — the crate built for
// `wasm32-unknown-unknown` (`src/playground.rs`) — and `canonc.wasm`, its
// part written in Canon, which this file runs for it. Give it
// source, get a WASI P3 component back. That component is then run right
// here: a Canon CLI component is a thin canonical-ABI wrapper around two
// core modules, and a browser instantiates core wasm natively, so the
// whole round trip is `WebAssembly.instantiate` twice and a dozen import
// stubs. No transpiler, no JSPI, no server.
//
// The component's shape is pinned by tests/playground_host_test.rs: one
// module providing memory, one importing it and exporting `run`. If that
// test fails, this file is what it is protecting.
//
// Canonical format is a compiler phase, not a lint, so the page formats
// what you typed before compiling it and hands the canonical text back —
// otherwise every stray space would come back as a checker error.
//
// Exposes `globalThis.canonPlay`:
//
//   compileAndRun(source, sink) -> Promise<{status, exitCode, canonical}>
//
// Loaded as a plain classic script, so it touches only globals.

(function () {
  "use strict";

  var COMPILER_URLS = ["canon-compiler.wasm", "canonc.wasm"];
  var TAG_DIAGNOSTICS = 0;

  // ── the compiler ──────────────────────────────────────────────────
  var modulesReady = null;
  function compilerModules() {
    if (!modulesReady) {
      modulesReady = Promise.all(COMPILER_URLS.map(function (url) {
        return WebAssembly.compileStreaming
          ? WebAssembly.compileStreaming(fetch(url))
          : fetch(url)
              .then(function (r) { return r.arrayBuffer(); })
              .then(function (b) { return WebAssembly.compile(b); });
      }));
    }
    return modulesReady;
  }

  // The compiler asks `canonc.wasm` through its one import. What it is
  // asked goes at the top of a memory grown to 1 GiB: it allocates from the
  // bottom and frees nothing.
  var CANONC_PAGES = 16384;
  function compiler(modules) {
    var asking = null;
    var stubs = {};
    WebAssembly.Module.imports(modules[1]).forEach(function (im) {
      stubs[im.module] = stubs[im.module] || {};
      stubs[im.module][im.name] = function () { throw new Error("canonc is pure"); };
    });
    return WebAssembly.instantiate(modules[1], stubs).then(function (canonc) {
      var memory = canonc.exports.memory;
      memory.grow(CANONC_PAGES - memory.buffer.byteLength / 65536);
      var feedback = function (phase, phaseLen, source, sourceLen) {
        var ex = asking.exports;
        var at = memory.buffer.byteLength - phaseLen - sourceLen;
        var write = function (to, ptr, len) {
          new Uint8Array(memory.buffer, to, len).set(new Uint8Array(ex.memory.buffer, ptr, len));
        };
        write(at, phase, phaseLen);
        write(at + phaseLen, source, sourceLen);
        try {
          var said = canonc.exports.feedback(at, phaseLen, at + phaseLen, sourceLen);
        } catch (e) { return 0n; }
        var out = ex.canon_alloc(said[1]);
        new Uint8Array(ex.memory.buffer, out, said[1])
          .set(new Uint8Array(memory.buffer, said[0], said[1]));
        return (BigInt(out) << 32n) | BigInt(said[1]);
      };
      return WebAssembly.instantiate(modules[0], { canonc: { feedback: feedback } });
    }).then(function (inst) { return (asking = inst); });
  }

  // A fresh instance per call round: the compiler leaks its input buffer
  // by design (the host owns it) and aborts on panic, so throwing the
  // instance away is both the simplest reset and the only reliable one.
  // Compiling the module is the expensive half and that is cached above.
  function call(inst, fn, source) {
    var ex = inst.exports;
    var bytes = new TextEncoder().encode(source);
    var ptr = ex.canon_alloc(bytes.length);
    new Uint8Array(ex.memory.buffer, ptr, bytes.length).set(bytes);
    // A panic aborts rather than returning, but the hook has already
    // left its message in the result buffer and memory survives the
    // trap — so the result is read the same way either way.
    try { ex[fn](ptr, bytes.length); } catch (e) {}
    var out = new Uint8Array(ex.memory.buffer, ex.canon_result_ptr(), ex.canon_result_len());
    if (out.length === 0)
      return { ok: false, diagnostics: "the compiler crashed on this program" };
    if (out[0] === TAG_DIAGNOSTICS)
      return { ok: false, diagnostics: new TextDecoder().decode(out.subarray(1)) };
    return { ok: true, payload: out.slice(1) };
  }

  function formatAndCompile(source) {
    return compilerModules()
      .then(compiler)
      .then(function (inst) {
        var formatted = call(inst, "canon_format", source);
        if (!formatted.ok) return formatted;
        var canonical = new TextDecoder().decode(formatted.payload);
        var compiled = call(inst, "canon_compile", canonical);
        compiled.canonical = canonical;
        return compiled;
      });
  }

  // ── unwrapping the component ──────────────────────────────────────
  // Walk the component's sections and collect every nested core module
  // (component section id 1 carries a complete core wasm binary).
  function coreModules(bytes) {
    var mods = [];
    var i = 8; // magic + version
    while (i < bytes.length) {
      var id = bytes[i++];
      var size = 0;
      var shift = 0;
      for (;;) {
        var b = bytes[i++];
        size |= (b & 0x7f) << shift;
        if ((b & 0x80) === 0) break;
        shift += 7;
      }
      if (id === 1) mods.push(bytes.subarray(i, i + size));
      i += size;
    }
    return mods;
  }

  // ── the host ──────────────────────────────────────────────────────
  // Everything a Canon CLI component imports at the core level, under
  // the names `wit-component` gives them: an interface's functions
  // under `<iface>@<version>`, the stream builtins a function's
  // streams need beside it (`[stream-new-0]write-via-stream`), and the
  // task intrinsics under `$root`. The waitable set is the async
  // canonical ABI; nothing here ever suspends, because a program that
  // genuinely blocks is reaching for a WASI interface the browser has
  // none of — and that lands on the stub below with its name in the
  // message.
  var VERSION = "@0.3.3";

  function hostImports(program, sink, state) {
    var dec = new TextDecoder();
    var memory = function () { return program.instance.exports.memory; };

    var imports = {};
    // stdout and stderr are one writer each, told apart by the sink's
    // error flag (`print` vs `eprint`).
    var writer = function (isError) {
      return {
        "write-via-stream": function () { return 1; },
        "[stream-new-0]write-via-stream": function () { return (2n << 32n) | 1n; },
        "[async-lower][stream-write-0]write-via-stream": function (writer, ptr, len) {
          sink(dec.decode(new Uint8Array(memory().buffer, Number(ptr), Number(len))), isError);
          return 0;
        },
        "[stream-drop-writable-0]write-via-stream": function () { return 0; },
        "[future-drop-readable-1]write-via-stream": function () { return 0; },
        // A stream written through `Printed` completes at once, with
        // nothing to report (`DROPPED`, no value): the write succeeded.
        "[async-lower][future-read-1]write-via-stream": function () { return 1; },
      };
    };
    imports["wasi:cli/stderr" + VERSION] = writer(true);
    imports["wasi:cli/stdout" + VERSION] = writer(false);
    // The browser has no stdin: a read ends the stream at once
    // (`DROPPED`, no bytes), so `Stdin()` is the empty string.
    imports["wasi:cli/stdin" + VERSION] = {
      "read-via-stream": function (retptr) {
        var view = new DataView(memory().buffer);
        view.setInt32(retptr, 1, true);
        view.setInt32(retptr + 4, 1, true);
      },
      "[async-lower][stream-read-0]read-via-stream": function () { return 1; },
      "[stream-drop-readable-0]read-via-stream": function () { return 0; },
      "[future-drop-readable-1]read-via-stream": function () { return 0; },
    };
    // A playground program has no command line, no environment and no
    // working directory; each lowers to an empty list.
    imports["wasi:cli/environment" + VERSION] = {
      "get-arguments": function () { return 0; },
      "get-environment": function () { return 0; },
      "get-initial-cwd": function () { return 0; },
    };
    imports["wasi:cli/exit" + VERSION] = {
      "exit-with-code": function (code) { state.exitCode = Number(code); },
    };
    imports["$root"] = {
      "[waitable-set-new]": function () { return 1; },
      "[waitable-join]": function () { return 0; },
      "[waitable-set-wait]": function () { return 0; },
      "[waitable-set-drop]": function () { return 0; },
      "[subtask-drop]": function () { return 0; },
      "[subtask-cancel]": function () { return 0; },
    };
    imports["[export]wasi:cli/run" + VERSION] = {
      "[task-return]run": function () { return 0; },
    };
    return imports;
  }

  function run(component, sink) {
    // The program is the one core module that owns memory; the others
    // are the import shims wit-component puts beside it, which a host
    // answering every import directly has no use for.
    var mods = coreModules(component);
    return Promise.all(mods.map(function (m) { return WebAssembly.compile(m); }))
      .then(function (compiled) {
        var program = compiled.filter(function (m) {
          return WebAssembly.Module.exports(m).some(function (ex) { return ex.kind === "memory"; });
        });
        if (program.length !== 1)
          throw new Error("unexpected component shape: " + compiled.length + " core modules");
        return program[0];
      })
      .then(function (module) {
      var state = { exitCode: null };
      var program = { instance: null };
      var known = hostImports(program, sink, state);
      var imports = {};
      WebAssembly.Module.imports(module).forEach(function (im) {
        imports[im.module] = imports[im.module] || {};
        var have = known[im.module] && known[im.module][im.name];
        imports[im.module][im.name] = have || function () {
          throw new Error(im.module + "." + im.name + " is not available in the browser");
        };
      });
      program.instance = new WebAssembly.Instance(module, imports);
      program.instance.exports["[async-lift]wasi:cli/run" + VERSION + "#run"]();
      return state;
    });
  }

  function compileAndRun(source, sink) {
    // Anything before the program even starts — the compiler failing to
    // download, a browser refusing the module — is reported in the same
    // panel rather than left as a rejected promise and a stuck button.
    return formatAndCompile(source).catch(function (err) {
      return { ok: false, diagnostics: "could not load the compiler: " + (err.message || err) };
    }).then(function (result) {
      if (!result.ok) {
        sink(result.diagnostics + "\n", true);
        return { status: "error", exitCode: null, canonical: result.canonical };
      }
      return run(result.payload, sink).then(
        function (state) {
          return { status: "ok", exitCode: state.exitCode, canonical: result.canonical };
        },
        function (err) {
          sink(String(err.message || err) + "\n", true);
          return { status: "trap", exitCode: null, canonical: result.canonical };
        }
      );
    });
  }

  globalThis.canonPlay = { compileAndRun: compileAndRun };
})();
