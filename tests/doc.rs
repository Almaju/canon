//! `canon doc` over the standard library — the generator's only corpus
//! big enough to have edge cases, and the one whose output ships.
//!
//! This replaces the hand-maintained Reserved Names appendix and the
//! line-scraping guard that policed it (`tests/stdlib_doc.rs`): the
//! generated index *is* the reserved-name list, derived from the same
//! parser the compiler uses, so the two cannot drift.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use canon::doc;

fn std_src() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("packages/canon/src")
}

fn tmpdir(name: &str) -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push("target");
    p.push("doc-test-tmp");
    p.push(name);
    if p.exists() {
        fs::remove_dir_all(&p).expect("could not clean tmpdir");
    }
    fs::create_dir_all(&p).expect("could not create tmpdir");
    p
}

fn api() -> doc::Api {
    package_api("canon", &std_src())
}

fn package_api(name: &str, src: &Path) -> doc::Api {
    doc::build(name, src)
        .unwrap_or_else(|(path, err)| panic!("canon doc failed on {}: {:?}", path.display(), err))
}

#[test]
fn every_stdlib_type_gets_a_page() {
    let api = api();
    let names: BTreeSet<&str> = api.type_names().map(|s| s.as_str()).collect();

    assert!(
        names.len() > 150,
        "declaration extraction looks broken: {} names",
        names.len()
    );
    assert!(
        api.modules.len() > 30,
        "stdlib walk looks broken: {} modules",
        api.modules.len()
    );

    // A spread of shapes: an alias, a recursive union, a product, a
    // result newtype, a validated constructor's error, a binding-backed
    // type.
    for expected in [
        "Contents",
        "File",
        "IoError",
        "Json",
        "Map",
        "MalformedInt",
        "Node",
        "Now",
        "Ord",
        "Run",
        "Set",
        "Sort",
        "TestResult",
        "Unix",
        "Url",
    ] {
        assert!(names.contains(expected), "no page for `{}`", expected);
    }

    // Tag-only union variants (`Map = Empty + Node` with no `Empty = …`
    // anywhere) are types you dispatch on, but they have no declaration
    // line — the blind spot that let them go missing from the appendix
    // the old guard checked.
    for variant in ["Absent", "Empty"] {
        assert!(
            names.contains(variant),
            "tag-only union variant `{}` has no page",
            variant
        );
    }

    // camelCase binding aliases are the FFI boundary, not types.
    for name in &names {
        assert!(
            name.starts_with(|c: char| c.is_ascii_uppercase()),
            "`{}` is not a type name and should not be documented",
            name
        );
    }
}

#[test]
fn a_type_page_carries_its_definition_constructors_and_pipe_menu() {
    let out = tmpdir("pages");
    let api = api();
    doc::render(&api, &out).expect("render");

    let map = fs::read_to_string(out.join("type/Map.html")).expect("Map page");
    assert!(
        map.contains("Map&lt;K, V&gt; = <a href=\"../type/Empty.html\">Empty</a> + "),
        "Map's definition is missing"
    );
    assert!(map.contains("Variants"), "Map's variants are missing");
    // The payload: what a `Map` pipes into, in call form. No
    // hand-written page can keep this list honest.
    assert!(map.contains("Pipes into"), "Map has no pipe menu");
    for piped in ["insert", "Keys", "length", "remove", "Values"] {
        assert!(
            map.contains(&format!(">{}</a>(", piped)) || map.contains(&format!(">{}</a>", piped)),
            "`Map -> {}` missing from Map's pipe menu",
            piped
        );
    }

    // A fallible constructor renders in both directions: declaration
    // form where it is declared, call form (with `?`) where it is
    // reached by a pipe.
    let read = fs::read_to_string(out.join("type/Read.html")).expect("Read page");
    assert!(
        read.contains("=&gt; Result&lt;"),
        "Read's fallible constructor is missing its declaration form"
    );
    let file = fs::read_to_string(out.join("type/File.html")).expect("File page");
    assert!(
        file.contains("-&gt; <a href=\"../type/Read.html\">Read</a>?"),
        "`File -> Read?` missing from File's pipe menu"
    );
}

#[test]
fn the_index_lists_every_type_and_module() {
    let out = tmpdir("index");
    let api = api();
    doc::render(&api, &out).expect("render");

    let index = fs::read_to_string(out.join("index.html")).expect("index");
    for name in api.type_names() {
        assert!(
            index.contains(&format!("type/{}.html", name)),
            "`{}` is missing from the index",
            name
        );
    }
    for module in &api.modules {
        assert!(
            index.contains(&format!("module/{}.html", module.path)),
            "module `{}` is missing from the index",
            module.path
        );
    }
}

/// Cross-links are total by construction — names are global and
/// unambiguous — so a dangling one means the renderer, not the source,
/// is wrong.
#[test]
fn no_generated_link_dangles() {
    let out = tmpdir("links");
    let api = api();
    doc::render(&api, &out).expect("render");

    let mut pages = Vec::new();
    collect(&out, "html", &mut pages);
    assert!(pages.len() > 100, "only {} pages rendered", pages.len());

    for page in &pages {
        let html = fs::read_to_string(page).expect("read page");
        let dir = page.parent().expect("page has a parent");
        for href in hrefs(&html) {
            let target = dir.join(&href);
            assert!(
                target.exists(),
                "{} links to `{}`, which was not generated",
                page.strip_prefix(&out).unwrap_or(page).display(),
                href
            );
        }
    }
}

fn collect(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read dir").flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, ext, out);
        } else if path.extension().is_some_and(|e| e == ext) {
            out.push(path);
        }
    }
}

/// Every `href="…"` in `html`, skipping absolute URLs and fragments.
fn hrefs(html: &str) -> Vec<String> {
    html.split("href=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .filter(|h| !h.starts_with("http") && !h.starts_with("data:") && !h.starts_with('#'))
        .map(|h| h.split('#').next().unwrap_or(h).to_string())
        .collect()
}

/// A package's tests are its examples: each appears on the page of every
/// type it names, captioned by the test's name read as a sentence, and
/// the test file is not a module of the reference.
#[test]
fn tests_render_as_examples_on_the_types_they_name() {
    let out = tmpdir("examples");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/packages/router/src");
    let router = package_api("router", &root);
    doc::render(&router, &out).expect("render");

    assert!(
        !router.modules.iter().any(|m| m.path.ends_with("_test")),
        "a test file became a module: {:?}",
        router.modules.iter().map(|m| &m.path).collect::<Vec<_>>()
    );
    assert!(
        router.example_count() >= 5,
        "examples: {}",
        router.example_count()
    );

    let segments = fs::read_to_string(out.join("type/Segments.html")).expect("Segments page");
    assert!(
        segments.contains("<h2>Examples</h2>"),
        "no examples section"
    );
    assert!(
        segments.contains("<h3 class=\"ex\" id=\"SegmentsKeepOrder\">Segments keep order</h3>"),
        "the test's name is not its caption"
    );
    assert!(
        segments.contains(
            "<a href=\"../type/Segments.html\">Segments</a>(&quot;/notes/12&quot;) -&gt; at(2)"
        ),
        "the test body is not shown, linkified"
    );
    let query = fs::read_to_string(out.join("type/Query.html")).expect("Query page");
    assert!(
        !query.contains("Segments keep order"),
        "an example landed on a type it does not name"
    );

    // A test belongs to the type its name starts with, not to every type
    // it passes through: `MapValuePresent` reads a `Some<Value>`.
    let out = tmpdir("examples_prelude");
    let prelude = api();
    doc::render(&prelude, &out).expect("render");
    let map = fs::read_to_string(out.join("type/Map.html")).expect("Map page");
    assert!(
        map.contains("Map value present"),
        "Map's own test is missing"
    );
    let value = fs::read_to_string(out.join("type/Value.html")).expect("Value page");
    assert!(
        !value.contains("Map value present"),
        "a Map test landed on the Value page"
    );
    let json = fs::read_to_string(out.join("type/Json.html")).expect("Json page");
    assert!(
        json.contains("Json accepts array"),
        "Json's own test is missing"
    );
}

/// A module page is the export list a reader scans to learn what a
/// file offers: every declaration in declaration form, each name a
/// link to the constructed type.
#[test]
fn a_module_page_lists_its_declarations() {
    let out = tmpdir("module");
    let api = api();
    doc::render(&api, &out).expect("render");

    let map = fs::read_to_string(out.join("module/map.html")).expect("map module page");
    assert!(map.contains("Declarations"), "no declaration list");
    assert!(
        map.contains("<a href=\"../type/Insert.html\">insert</a>&lt;K: ord, V&gt; = <a href=\"../type/Key.html\">Key</a>&lt;K&gt; * <a href=\"../type/Map.html\">Map</a>&lt;K, V&gt; * <a href=\"../type/Value.html\">Value</a>&lt;V&gt; =&gt; <a href=\"../type/Map.html\">Map</a>&lt;K, V&gt;"),
        "`insert<K: ord, V> = …` is missing from map's declarations"
    );
}

/// `canon doc` over a directory of packages renders them as one site:
/// each under its own path with a link back up, an index listing them,
/// and one search over every package's types.
#[test]
fn a_directory_of_packages_renders_as_one_site() {
    let out = tmpdir("site");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let apis = vec![
        package_api("canon", &root.join("packages/canon/src")),
        package_api(
            "acme/router",
            &root.join("tests/fixtures/packages/router/src"),
        ),
    ];
    doc::render_site(&apis, &out).expect("render site");

    let index = fs::read_to_string(out.join("index.html")).expect("site index");
    assert!(
        index.contains("href=\"canon/index.html\""),
        "prelude missing from the index"
    );
    assert!(
        index.contains("href=\"acme/router/index.html\""),
        "acme/router missing from the index"
    );

    let segments =
        fs::read_to_string(out.join("acme/router/type/Segments.html")).expect("Segments page");
    assert!(
        segments.contains("href=\"../../../index.html\">&#8592; all packages"),
        "a package page links back to the site index"
    );
    assert!(
        segments.contains("<a href=\"../type/RoutePath.html\">RoutePath</a> =&gt; <a href=\"../type/Segments.html\">Segments</a>"),
        "Segments's constructor is missing:\n{segments}"
    );

    let search = fs::read_to_string(out.join("search.js")).expect("site search");
    assert!(
        search.contains("[\"acme/router\", \"Segments\"]"),
        "search index lacks acme/router"
    );
    assert!(
        search.contains("[\"canon\", \"Map\"]"),
        "search index lacks the prelude"
    );
}

/// Canon has no comments, so the reference explains a package with
/// checked code: a test reads as an equation, a constructor shows its
/// body, a tag points at its union, and the index pairs each type with
/// the sentences its tests assert.
#[test]
fn the_reference_explains_with_code() {
    let out = tmpdir("explains");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/packages/router/src");
    let router = package_api("router", &root);
    doc::render(&router, &out).expect("render");
    let prelude_out = tmpdir("explains_prelude");
    doc::render(&api(), &prelude_out).expect("render");

    let lowercased =
        fs::read_to_string(prelude_out.join("type/Lowercased.html")).expect("Lowercased page");
    assert!(
        lowercased.contains("(&quot;GoodBye&quot;) = &quot;goodbye&quot;</code>"),
        "a test does not read as an equation:\n{lowercased}"
    );
    assert!(
        !lowercased.contains("TestResult"),
        "a test's plumbing shows in its example"
    );

    let map = fs::read_to_string(prelude_out.join("type/Map.html")).expect("Map page");
    assert!(
        map.contains("=&gt; <a href=\"../type/Map.html\">Map</a>&lt;K, V&gt; {\n    <a href=\"../type/Empty.html\">Empty</a>()\n}"),
        "a constructor's body is missing:\n{map}"
    );

    let module = fs::read_to_string(prelude_out.join("module/map.html")).expect("map module");
    assert!(
        module.contains("=&gt; <a href=\"../type/Map.html\">Map</a>&lt;K, V&gt; {\n    <a href=\"../type/Empty.html\">Empty</a>()\n}"),
        "a module page does not show its declarations' bodies"
    );
    assert!(
        !module.contains("<li><a href=\"../type/Empty.html\">Empty</a></li>"),
        "a tag is listed on its own instead of on its union's line"
    );

    let empty = fs::read_to_string(prelude_out.join("type/Empty.html")).expect("Empty page");
    assert!(
        empty.contains("a variant of <a href=\"../type/Map.html\">Map</a>"),
        "a tag does not point at its union"
    );

    let index = fs::read_to_string(out.join("index.html")).expect("index");
    assert!(
        index.contains("href=\"type/Segments.html#SegmentsKeepOrder\">Segments keep order</a>"),
        "the index does not list what a type's tests assert:\n{index}"
    );
    let segments = fs::read_to_string(out.join("type/Segments.html")).expect("Segments page");
    assert!(
        segments.contains("id=\"SegmentsKeepOrder\""),
        "an example has no anchor"
    );
}

#[test]
fn the_prelude_shows_the_laws_beside_their_implementation() {
    let out = tmpdir("equations");
    doc::render(&api(), &out).unwrap();
    for (name, law) in [
        (
            "Required",
            "None() -&gt; Required(String) = String -&gt; Err",
        ),
        ("Sort", "List -&gt; sort -&gt; Ties(T) = List -&gt; Ties(T)"),
    ] {
        for page in [
            format!("type/{name}"),
            format!("module/{}", name.to_lowercase()),
        ] {
            let html = fs::read_to_string(out.join(format!("{page}.html"))).unwrap();
            assert_eq!(html.matches(law).count(), 1, "{page}");
        }
    }
    for (page, law, unrelated) in [
        (
            "Keys",
            "Map -&gt; Keys = Map -&gt; Entries",
            "Map -&gt; Values = ",
        ),
        (
            "Map",
            "Map() -&gt; Entries = List()",
            "Set() -&gt; Items = List()",
        ),
        ("Lowercased", "lowercased = Byte", "uppercased = Byte"),
        (
            "Contains",
            "contains(String.2) = True()",
            "startsWith(String.1) = True()",
        ),
        (
            "Filter",
            "List() -&gt; filter(Test) = List()",
            "List() -&gt; List(Each) = List()",
        ),
    ] {
        let html = fs::read_to_string(out.join(format!("type/{page}.html"))).unwrap();
        assert!(html.contains(law), "{page}");
        assert!(!html.contains(unrelated), "{page}");
    }
    let helper = fs::read_to_string(out.join("type/Placed.html")).unwrap();
    assert!(!helper.contains("<h2>Laws</h2>"));
}
