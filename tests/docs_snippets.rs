//! Compile guard for every Canon code block in the documentation.
//!
//! Unchecked prose drifts — six of the fifteen commits before this test
//! were "docs: fix non-compiling example". This test closes that class:
//! every ` ```canon ` block in `docs/src/**/*.md`, `README.md` and the
//! prelude's `packages/canon/README.md`, and
//! every code window of the landing page, must pass `canon check`, and a
//! block with an entry must also `canon build`, and run when the entry is
//! `Run` — the checker accepting a program
//! the code generator then cannot build or run is the bug, not the
//! snippet.
//!
//! A block that is a fragment (declarations without an entry point) is
//! fine: the one error `canon check` is allowed to report is the missing
//! entry. Anything else — parse error, unknown type, non-canonical
//! format, a failed build — fails the test with the page and block line
//! number. A block with a `Run` entry must also `canon run`
//! without a trap or a compiler panic; its output is not compared, and
//! its own refusal (no network, no file, the error a page shows) passes.
//!
//! A block quoted verbatim from a `.can` file under `examples/` or
//! `packages/` is exempt from the standalone check: it belongs to a
//! package that already compiles as a whole (`just examples`, the
//! bundled stdlib), and cross-file references make it unfair to check
//! alone.
//!
//! Blocks that are deliberately not Canon (annotated schematics, retired
//! syntax shown for contrast) opt out by using a ` ```text ` fence, which
//! also stops the site from syntax-highlighting them as Canon.
//!
//! A snippet with imports checks in a scratch project that has every
//! shipped package of Canon sources vendored (`canon add`, the same way
//! a reader would), so a page may use any of them — the docs describe
//! the ecosystem, not the prelude alone. A snippet without imports
//! checks beside no package, so a package's name never contests the
//! prelude's there. A package whose surface is a WIT's bindings
//! (`canon/sqlite`) is left out: its names (`Error`, `Value`) are the
//! WIT's, and a page using the same word would have to import it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Snippet {
    page: String,
    line: usize,
    body: String,
}

fn collect_can_sources(dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_can_sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "can") {
            if let Ok(src) = fs::read_to_string(&path) {
                out.push(src);
            }
        }
    }
}

fn collect_md_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_md_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "md") {
            out.push(path);
        }
    }
}

fn extract_canon_blocks(page: &str, text: &str) -> Vec<Snippet> {
    let mut snippets = Vec::new();
    let mut in_block = false;
    let mut is_canon = false;
    let mut start = 0usize;
    let mut body = String::new();
    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        if !in_block {
            if let Some(info) = trimmed.strip_prefix("```") {
                in_block = true;
                let info = info.trim();
                is_canon = info == "canon" || info.starts_with("canon,");
                start = idx + 1;
                body.clear();
            }
        } else if trimmed.starts_with("```") {
            in_block = false;
            if is_canon {
                snippets.push(Snippet {
                    page: page.to_string(),
                    line: start,
                    body: body.clone(),
                });
            }
        } else {
            body.push_str(line);
            body.push('\n');
        }
    }
    snippets
}

/// The landing page's code windows: each `<pre><code>` block, its
/// highlighting spans stripped and its entities decoded.
fn extract_landing_blocks(page: &str, html: &str) -> Vec<Snippet> {
    let mut snippets = Vec::new();
    let mut rest = html;
    while let Some(open) = rest.find("<pre><code>") {
        let after = &rest[open + "<pre><code>".len()..];
        let close = after.find("</code></pre>").expect("unclosed <pre><code>");
        let mut body = String::new();
        let mut in_tag = false;
        for c in after[..close].chars() {
            match c {
                '<' => in_tag = true,
                '>' if in_tag => in_tag = false,
                c if !in_tag => body.push(c),
                _ => {}
            }
        }
        let body = body
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&amp;", "&");
        snippets.push(Snippet {
            page: page.to_string(),
            line: html[..html.len() - rest.len() + open].lines().count(),
            body: body + "\n",
        });
        rest = &after[close..];
    }
    snippets
}

/// A snippet passes when `canon check` accepts it and `canon build`
/// builds it, or when the only complaint is the missing entry point (the
/// snippet is a fragment).
fn check_failure(canon: &Path, dir: &Path, snippet: &Snippet, n: usize) -> Option<String> {
    let file = dir.join(format!("snippet_{n}.can"));
    fs::write(&file, &snippet.body).expect("write snippet");
    let out = Command::new(canon)
        .arg("check")
        .arg(&file)
        .output()
        .expect("run canon check");
    if out.status.success() {
        let build = Command::new(canon)
            .arg("build")
            .arg(&file)
            .current_dir(dir)
            .output()
            .expect("run canon build");
        if !build.status.success() {
            let stderr = String::from_utf8_lossy(&build.stderr);
            let first = stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            return Some(format!(
                "{}:{} — checks, but `canon build` fails:\n    {first}",
                snippet.page, snippet.line
            ));
        }
        if !snippet.body.lines().any(|l| l.starts_with("Run -> ")) {
            return None;
        }
        let run = Command::new(canon)
            .arg("run")
            .arg(&file)
            .current_dir(dir)
            .stdin(Stdio::null())
            .output()
            .expect("run canon run");
        // The program's own refusal (a missing file, no network, the
        // error a page demonstrates) is a run that worked; a trap is
        // the host's `error:` line, a compiler panic exit code 101.
        let stderr = String::from_utf8_lossy(&run.stderr);
        let first = stderr
            .lines()
            .find(|l| l.starts_with("error:"))
            .or((run.status.code() == Some(101)).then_some(""))?;
        return Some(format!(
            "{}:{} — builds, but `canon run` fails:\n    {first}",
            snippet.page, snippet.line
        ));
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let real: Vec<&str> = stderr
        .lines()
        .filter(|l| l.starts_with("error["))
        .filter(|l| !l.contains("]: nothing to run"))
        .collect();
    if real.is_empty() {
        return None;
    }
    Some(format!(
        "{}:{} —\n    {}",
        snippet.page,
        snippet.line,
        real.join("\n    ")
    ))
}

#[test]
fn every_docs_canon_block_checks() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let canon = PathBuf::from(env!("CARGO_BIN_EXE_canon"));
    let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let scratch = tmp.join("docs_snippets");
    let bare = tmp.join("docs_snippets_prelude");
    fs::create_dir_all(&scratch).expect("create scratch dir");
    fs::create_dir_all(&bare).expect("create scratch dir");
    for pkg in canon::add::addable().filter(|p| !p.files.is_empty()) {
        canon::add::add(&scratch, pkg.name).expect("vendor a shipped package");
    }

    let mut pages = Vec::new();
    collect_md_files(&root.join("docs/src"), &mut pages);
    pages.push(root.join("README.md"));
    pages.push(root.join("packages/canon/README.md"));
    pages.sort();
    assert!(
        pages.len() > 30,
        "docs walk looks broken: {} pages",
        pages.len()
    );

    let mut snippets = Vec::new();
    for page in &pages {
        let text = fs::read_to_string(page).expect("read page");
        let rel = page.strip_prefix(root).unwrap().display().to_string();
        snippets.extend(extract_canon_blocks(&rel, &text));
    }
    let landing = "docs/landing/index.html";
    let html = fs::read_to_string(root.join(landing)).expect("read landing page");
    let windows = extract_landing_blocks(landing, &html);
    assert!(windows.len() >= 2, "landing extraction looks broken");
    snippets.extend(windows);
    assert!(
        snippets.len() > 50,
        "snippet extraction looks broken: {} blocks",
        snippets.len()
    );

    let mut corpus = Vec::new();
    collect_can_sources(&root.join("examples"), &mut corpus);
    collect_can_sources(&root.join("packages"), &mut corpus);

    let failures: Vec<String> = snippets
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            let quoted = s.body.trim();
            !corpus.iter().any(|src| src.contains(quoted))
        })
        .filter_map(|(n, s)| {
            // A snippet that imports nothing is a program over the
            // prelude alone, as a reader's would be before any `canon
            // add`: a package's names can't contest the prelude's there.
            let imports = s
                .body
                .lines()
                .any(|l| l.contains(" from ") && !l.starts_with(' '));
            check_failure(&canon, if imports { &scratch } else { &bare }, s, n)
        })
        .collect();
    assert!(
        failures.is_empty(),
        "{} documentation code block(s) do not check or build:\n\n{}\n\n\
         Fix the Canon, or retag a deliberate non-program as ```text.",
        failures.len(),
        failures.join("\n\n")
    );
}

/// The site is two programs: the app, and the one coloring the landing page.
#[test]
fn the_programs_of_the_site_check() {
    for program in ["docs", "docs/colored"] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_canon"))
            .args(["check", program])
            .output()
            .expect("canon check");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{program}: {said}");
    }
}
