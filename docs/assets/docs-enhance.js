// Progressive enhancement for the Canon docs app.
//
// The docs are a Canon web app: its view renders every page, the tour's
// editor and the playground, colours code with the `highlight` package
// and gives each block its copy button. What it leaves to the page is
// running a program, which needs the browser's own WebAssembly engine:
// canon-play.js compiles and runs the source in the tab.
//
//   - A "```canon,run" block gets a run button and, once pressed, an
//     output panel under it. The block's own text is the program, so
//     what the reader runs is exactly what the reader sees.
//   - An editor pane (`.pg`) runs on its run button or Ctrl/Cmd+Enter,
//     writes into its output panel, and hands the canonical text back to
//     the editor as typing would, so the view's model follows.
//
// Loaded as a plain classic script (injected after canon-web.js), so it
// touches only globals - no bundler, no modules on the page itself.

(function () {
  "use strict";

  function execute(source, outEl, statusEl) {
    outEl.textContent = "";
    statusEl.textContent = "compiling…";
    var started = performance.now();
    return canonPlay
      .compileAndRun(source, function (text, isErr) {
        var span = document.createElement("span");
        if (isErr) span.className = "canon-runner-err";
        span.textContent = text;
        outEl.appendChild(span);
      })
      .then(function (result) {
        var ms = Math.round(performance.now() - started);
        if (result.status === "ok") {
          if (!outEl.textContent) outEl.textContent = "(no output)";
          statusEl.textContent = result.exitCode ? "exit " + result.exitCode + " · " + ms + "ms" : ms + "ms";
        } else {
          statusEl.textContent = result.status;
        }
        return result;
      });
  }

  // ── run buttons on blocks ─────────────────────────────────────────
  function addRunButton(pre) {
    var btn = document.createElement("button");
    btn.className = "canon-run-button";
    btn.title = "Run this program in your browser";
    btn.innerHTML = '<span class="canon-run-glyph">&#9654;</span> run';
    pre.appendChild(btn);

    var panel = null;
    btn.addEventListener("click", function () {
      if (!panel) {
        panel = document.createElement("div");
        panel.className = "canon-runner";
        panel.innerHTML =
          '<div class="canon-runner-bar"><span class="dot"></span>' +
          '<span>output</span><span class="canon-runner-status"></span></div>' +
          '<pre class="canon-runner-out"><code></code></pre>';
        pre.classList.add("canon-has-runner");
        pre.parentNode.insertBefore(panel, pre.nextSibling);
      }
      execute(pre.querySelector("code").textContent,
        panel.querySelector(".canon-runner-out code"),
        panel.querySelector(".canon-runner-status"));
    });
  }

  function enhance(root) {
    var pres = (root || document).querySelectorAll('pre[data-info="canon,run"]');
    Array.prototype.forEach.call(pres, function (pre) {
      if (pre.querySelector(".canon-run-button")) return;
      addRunButton(pre);
    });
  }

  // ── editor panes ──────────────────────────────────────────────────
  function runPane(pane) {
    var editor = pane.querySelector(".pg-editor");
    var btn = pane.querySelector(".pg-run");
    if (!btn || btn.disabled) return;
    btn.disabled = true;
    execute(editor.value, pane.querySelector(".pg-out code"), pane.querySelector(".pg-status"))
      .then(function (result) {
        btn.disabled = false;
        // Canonical format is the language's, not a preference: show the
        // reader what their program actually is.
        if (result.canonical && result.canonical !== editor.value) {
          editor.value = result.canonical;
          editor.dispatchEvent(new Event("input", { bubbles: true }));
        }
      });
  }

  document.addEventListener("click", function (e) {
    var pane = e.target.closest(".pg");
    if (!pane) return;
    if (e.target.closest(".pg-run")) runPane(pane);
    if (e.target.closest(".pg-reset")) {
      pane.querySelector(".pg-out code").textContent = "";
      pane.querySelector(".pg-status").textContent = "";
    }
  });
  // Ctrl/Cmd+Enter runs, the way every other editor on the web does.
  document.addEventListener("keydown", function (e) {
    if (!(e.metaKey || e.ctrlKey) || e.key !== "Enter") return;
    var pane = e.target.closest && e.target.closest(".pg");
    if (pane) { e.preventDefault(); runPane(pane); }
  });
  // The colour lives in a <pre> under the transparent textarea; it
  // follows the textarea's scroll.
  document.addEventListener("scroll", function (e) {
    var t = e.target;
    if (!t.classList || !t.classList.contains("pg-editor")) return;
    var hl = t.parentNode.querySelector(".pg-hl");
    hl.scrollTop = t.scrollTop;
    hl.scrollLeft = t.scrollLeft;
  }, true);

  globalThis.canonAfterRender = enhance;
  if (document.readyState !== "loading") enhance(document);
  else document.addEventListener("DOMContentLoaded", function () { enhance(document); });
})();
