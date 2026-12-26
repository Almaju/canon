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

    // A spread of shapes: a name for a type, a recursive choice, a
    // product, an operation, a refusal, a type of the host.
    for expected in [
        "Contents",
        "File",
        "IoError",
        "Json",
        "Map",
        "MalformedInt",
        "Node",
        "Now",
        "Order",
        "Run",
        "Set",
        "Sorted",
        "TestResult",
        "Unix",
        "Url",
    ] {
        assert!(names.contains(expected), "no page for `{}`", expected);
    }

    // A case that holds nothing (`Map = Empty | Node`) has no declaration
    // line of its own.
    for variant in ["Absent", "Empty"] {
        assert!(
            names.contains(variant),
            "the case `{}` has no page",
            variant
        );
    }

    for name in &names {
        assert!(
            name.starts_with(|c: char| c.is_ascii_uppercase()),
            "`{}` is not a type name and should not be documented",
            name
        );
    }
}

fn page(out: &Path, path: &str) -> String {
    fs::read_to_string(out.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// `html` as a reader sees it: the links and the escapes read through.
fn text(html: &str) -> String {
    let mut out = String::new();
    for (i, piece) in html.split('<').enumerate() {
        let shown = piece.split_once('>').map_or(piece, |(_, shown)| shown);
        out.push_str(if i == 0 { piece } else { shown });
    }
    [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&amp;", "&"),
    ]
    .iter()
    .fold(out, |out, (escaped, c)| out.replace(escaped, c))
}

#[test]
fn a_type_page_says_what_it_is_what_gives_it_and_what_takes_it() {
    let out = tmpdir("pages");
    doc::render(&api(), &out).expect("render");

    let html = page(&out, "type/Map.html");
    let map = text(&html);
    assert!(
        map.contains("Map(K & V) = (Empty | Node(K & V))\n  where Ascending(Keys(Map))"),
        "Map's definition is missing:\n{map}"
    );
    let (given, taken) = map.split_once("Taken by").expect("what takes a Map");
    assert!(given.contains("Given by\nNothing -> Map(K & V)"), "{given}");
    for header in [
        "Key(K) & Map(K & V) & Value(V) -> Inserted(K & V) where Order(K)",
        "Key(K) & Map(K & V) -> Value(V) | Nothing where Order(K)",
        "Map(K & V) -> Keys(K)",
    ] {
        assert!(taken.contains(header), "`{header}` missing:\n{taken}");
    }
    assert!(
        html.contains("-&gt; <a href=\"../type/Keys.html\">Keys</a>(K)"),
        "a header's names are not links"
    );

    // What the world gives is asked of a capability.
    let read = text(&page(&out, "type/Read.html"));
    assert!(read.contains("| IoError"), "{read}");
    let refusal = text(&page(&out, "type/MalformedInt.html"));
    assert!(
        refusal.contains("Text -> Int | MalformedInt"),
        "a refusal does not say what refuses with it:\n{refusal}"
    );
}

/// The laws of a passage stand under it, on the page of what it gives and
/// of its module, and nowhere else.
#[test]
fn a_passage_is_shown_with_its_laws() {
    let out = tmpdir("laws");
    doc::render(&api(), &out).expect("render");
    let keys = "Map(K & V) -> Keys(K)\n  Keys = Key(Entries(Map))";
    for path in ["type/Keys.html", "module/map.html"] {
        assert_eq!(text(&page(&out, path)).matches(keys).count(), 1, "{path}");
    }
    let map = text(&page(&out, "type/Map.html"));
    assert!(!map.contains("Keys = Key(Entries(Map))"), "{map}");
    // What the compiler finds from them is no part of the API.
    assert!(!out.join("type/AuthorityShape1Rest2.html").exists());
}

#[test]
fn a_case_points_at_its_type() {
    let out = tmpdir("cases");
    doc::render(&api(), &out).expect("render");
    let empty = page(&out, "type/Empty.html");
    assert!(
        empty.contains("a case of <a href=\"../type/Map.html\">Map</a>"),
        "{empty}"
    );
    let index = page(&out, "index.html");
    assert!(!index.contains("<li><a href=\"type/Empty.html\">"));
}

#[test]
fn the_index_lists_every_type_and_module() {
    let out = tmpdir("index");
    let api = api();
    doc::render(&api, &out).expect("render");

    let index = page(&out, "index.html");
    let modules = api.modules.iter().map(|m| format!("module/{m}.html"));
    let types = api.type_names().map(|name| format!("type/{name}.html"));
    for link in modules.chain(types) {
        assert!(index.contains(&link), "`{link}` is missing from the index");
    }
    let list = "Sorted\nSorted(T) = List(T)\nList(T) -> Sorted(T) where Order(T)";
    assert!(text(&index).contains(list), "{}", text(&index));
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

/// A package's tests are its examples: each stands on the page of every
/// type it names, and its file is not a module of the reference.
#[test]
fn tests_render_as_examples_on_the_types_they_name() {
    let out = tmpdir("examples");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/packages/router/src");
    let router = package_api("router", &root);
    doc::render(&router, &out).expect("render");

    assert!(
        !router.modules.iter().any(|m| m.ends_with("_test")),
        "a test file became a module: {:?}",
        router.modules
    );
    let source = fs::read_to_string(root.join("router_test.can")).unwrap();
    let example = source
        .lines()
        .find(|line| line.starts_with("Length(Segments("))
        .expect("an example of Segments");
    let segments = text(&page(&out, "type/Segments.html"));
    let (_, examples) = segments.split_once("Examples").expect("examples");
    assert!(examples.contains(example), "{examples}");
    let query = text(&page(&out, "type/Query.html"));
    assert!(
        !query.contains(example),
        "an example is where it says nothing"
    );

    // A name in a text is no name, and a test that needs the world is an
    // example too.
    let dir = tmpdir("examples_src");
    fs::write(dir.join("shout.can"), "Quiet = Text\n\nShout = Text\n").unwrap();
    let tests =
        "Clock -> Heard\n  ! Heard = TestResult(Unix(Clock) > 0 & Shout(\"a\") = \"a\")\n\n\
                 Heard = TestResult\n\nText(Shout(\"{Text(1)} Quiet\")) = \"1 Quiet\"\n";
    fs::write(dir.join("shout_test.can"), tests).unwrap();
    let api = package_api("shout", &dir);
    assert_eq!(api.example_count(), 2);
    let out = tmpdir("examples_out");
    doc::render(&api, &out).expect("render");
    let shout = text(&page(&out, "type/Shout.html"));
    assert!(shout.contains("Clock -> Heard\n  ! Heard = "), "{shout}");
    assert!(
        shout.contains("Text(Shout(\"{Text(1)} Quiet\"))"),
        "{shout}"
    );
    assert!(!page(&out, "type/Quiet.html").contains("Examples"));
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
        segments.contains("<a href=\"../type/RoutePath.html\">RoutePath</a> -&gt; <a href=\"../type/Segments.html\">Segments</a>"),
        "what gives a Segments is missing:\n{segments}"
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
