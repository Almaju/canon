//! `canon doc` over the standard library — the generator's only corpus
//! big enough to have edge cases, and the one whose output ships — and over
//! small packages, where what the guide says of one is read whole.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::LazyLock;

/// Copies what `from` holds.
fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("create dir");
    for entry in fs::read_dir(from).expect("read dir").flatten() {
        let (path, to) = (entry.path(), to.join(entry.file_name()));
        if path.is_dir() {
            copy(&path, &to);
        } else {
            fs::copy(path, to).expect("copy file");
        }
    }
}

/// A folder holding the packages of the repository at `packages`, by name.
fn copies(name: &str, packages: &[(&str, &str)]) -> PathBuf {
    let dir = tmpdir(name);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for (name, at) in packages {
        copy(&root.join(at).join("src"), &dir.join(name).join("src"));
    }
    dir
}

fn canon_doc(target: &Path) -> Output {
    let mut canon = Command::new(env!("CARGO_BIN_EXE_canon"));
    canon.arg("doc").arg(target).output().expect("run canon")
}

/// Writes the guide of `target` and says where it is.
fn rendered(target: &Path) -> PathBuf {
    let out = canon_doc(target);
    let complaint = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "canon doc failed: {complaint}");
    target.join("build/doc")
}

/// The guide of the standard library.
fn library() -> &'static Path {
    static LIBRARY: LazyLock<PathBuf> = LazyLock::new(|| {
        let dir = copies("library", &[("canon", "packages/canon")]);
        rendered(&dir.join("canon"))
    });
    &LIBRARY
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

#[test]
fn every_stdlib_type_gets_a_page() {
    let pages = fs::read_dir(library().join("type")).expect("read dir");
    let pages = pages.map(|page| page.unwrap().path());
    let names: Vec<String> = pages
        .map(|page| page.file_stem().unwrap().to_string_lossy().into_owned())
        .collect();
    let names: BTreeSet<&str> = names.iter().map(String::as_str).collect();

    assert!(
        names.len() > 150,
        "declaration extraction looks broken: {} names",
        names.len()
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
fn a_type_page_says_what_it_is_how_to_get_one_and_what_it_leads_to() {
    let out = library();

    let html = page(out, "type/Map.html");
    let map = text(&html);
    assert!(
        map.contains("Map(K & V) = (Empty | Node(K & V))\n  where Ascending(Keys(Map))"),
        "Map's definition is missing:\n{map}"
    );
    let (given, taken) = map
        .split_once("What it leads to")
        .expect("what takes a Map");
    assert!(given.contains("Give nothing, get a Map(K & V)."), "{given}");
    for sentence in [
        "Give a Key(K), a Map(K & V) and a Value(V), get an Inserted(K & V).",
        "Give a Key(K) and a Map(K & V), get a Value(V), or nothing if there is none.",
        "Give a Map(K & V), get a Keys(K).",
    ] {
        assert!(taken.contains(sentence), "`{sentence}` missing:\n{taken}");
    }
    assert!(
        html.contains("get a <code><a href=\"../type/Keys.html\">Keys</a>(K)</code>"),
        "the names of a sentence are not links"
    );

    // What the world gives is asked of a capability.
    let listed = text(&page(out, "type/Listed.html"));
    assert!(listed.contains("touches the Disk"), "{listed}");
    assert!(listed.contains("or an IoError if it fails."), "{listed}");
    let refusal = text(&page(out, "type/MalformedInt.html"));
    let (_, when) = refusal.split_once("When you get it").expect("what refuses");
    assert!(when.contains("Text -> Int | MalformedInt"), "{when}");
}

/// A passage stands whole, with its laws, on the page of what it gives and
/// nowhere else.
#[test]
fn a_passage_is_shown_as_it_is_written() {
    let out = library();
    let keys = "Map(K & V) -> Keys(K)\n  Keys = Key(Entries(Map))";
    let page_of = |name: &str| text(&page(out, &format!("type/{name}.html")));
    assert_eq!(page_of("Keys").matches(keys).count(), 1);
    assert!(!page_of("Map").contains("Keys = Key(Entries(Map))"));
    // What the compiler finds from them is no part of the package.
    assert!(!out.join("type/AuthorityShape1Rest2.html").exists());
}

#[test]
fn a_case_points_at_its_type() {
    let out = library();
    let empty = text(&page(out, "type/Empty.html"));
    assert!(empty.contains("Empty holds nothing more"), "{empty}");
    assert!(
        empty.contains("One of the cases of Map, beside Node."),
        "{empty}"
    );
}

/// A package too large for cards lists all it answers, each line leading to
/// the page of what it gives.
#[test]
fn the_index_of_a_large_package_lists_every_answer() {
    let out = library();
    let html = page(out, "index.html");
    let index = text(&html);
    assert!(
        index.contains("The prelude: every program has it."),
        "{index}"
    );
    let (_, lists) = index.split_once("With a List").expect("a section");
    assert!(
        lists.contains("Give a list of T, get a Sorted(T)."),
        "{lists}"
    );
    for name in ["Contains", "Filtered", "Now", "Sorted", "Url"] {
        let link = format!("<b><code><a href=\"type/{name}.html\">");
        assert!(html.contains(&link), "`{name}` is missing from the index");
    }
}

/// A small package, with what a reader needs to use it: a README whose
/// program gives a value, tests, a refusal, a passage only another asks.
fn shop(name: &str) -> PathBuf {
    let dir = tmpdir(name).join("shop");
    fs::create_dir_all(dir.join("src")).unwrap();
    let write = |file: &str, source: &str| fs::write(dir.join(file), source).unwrap();
    write(
        "src/shop.can",
        "Bill = Int

Bill & Weight -> Fee | TooHeavy
  Fee = Rate(Weight) when Weight <= 30
  TooHeavy = \"over 30 kg\" when Weight > 30

Clock & Seller -> Sale ! Clock
  ! Sale = \"{Seller} at {Unix(Clock)}\"

Fee = Int
Rate = Int
Sale = Text

Sealed -> Opened
  Opened(Sealed(Text)) = Text

Opened = Text
Parcel = Text

Rate -> Parcel
  Parcel = \"at {Rate}\"

Sealed = Text
Seller = Text

Text -> Sealed
  Sealed = \"<{Text}>\"

TooHeavy = Text
Weight = Int

Weight -> Rate
  Rate = 0 when Weight < 5
  Rate = 9 when Weight >= 5
",
    );
    write(
        "src/shop_test.can",
        "Clock -> Sold\n  ! Sold = TestResult(Sale(Clock & Seller = \"ada\") != \"\")\n\n\
         Sold = TestResult\n\n\
         Fee(Bill = 10 & Weight = 2) = 0\nFee(Bill = 10 & Weight = 31) = TooHeavy\n\
         Rate(Weight = 9) = 9\nSealed(\"a Fee\") = \"<a Fee>\"\n",
    );
    write(
        "README.md",
        "# shop\n\n```canon\nRun -> Nothing ! Clock & Output\n  Bill = Length(\"four\")\n  ! new Output = old Output then \
         Sale(Clock & Seller = \"grace\")\n```\n",
    );
    rendered(&dir)
}

#[test]
fn the_index_of_a_package_says_how_to_use_it() {
    let out = &shop("shop_index");
    let html = page(out, "index.html");
    let index = text(&html);
    for told in [
        "canon add shop",
        // A header as a sentence, its refusal, and what it is told with.
        "Give a Bill and a Weight, get a Fee, or a TooHeavy if it fails.",
        "TooHeavya Text: \"over 30 kg\"",
        // The laws of a passage that undoes another.
        "Undoes Sealed: whatever the Text, it comes back.",
        // What it touches, and where.
        "Touches the Clock in Sale(Clock & Seller), and nowhere else.",
        // A value comes from the README's program.
        "Sale & Seller from shop\n\nSale(Clock & Seller = \"grace\")",
        // Or it is what an example says a name equals.
        "Parcel & Rate from shop\n\nParcel(Rate = 9)",
        // What only another passage asks is folded.
        "1 more, that the ones above ask in turnWeight -> Rate",
    ] {
        assert!(index.contains(told), "`{told}` is missing:\n{index}");
    }
    assert!(!html.contains("id=\"Rate-Weight\""), "{html}");
    let rows: Vec<&str> = html.split("<tr").collect();
    let refused = rows.iter().find(|row| row.contains("31"));
    assert!(
        refused.is_some_and(|row| row.starts_with(" class=\"no\"")),
        "a refusal is not told apart"
    );
}

#[test]
fn a_type_page_shows_how_to_write_one_and_where_it_is_seen() {
    let out = &shop("shop_types");
    let seller = text(&page(out, "type/Seller.html"));
    assert!(seller.contains("How to write one"), "{seller}");
    assert!(seller.contains("Seller = \"grace\""), "{seller}");
    // A line of the README's program gives a value too.
    let bill = text(&page(out, "type/Bill.html"));
    assert!(bill.contains("Bill = Length(\"four\")"), "{bill}");
    // A test that needs the world is an example too.
    assert!(seller.contains("Clock -> Sold\n  ! Sold = "), "{seller}");
    // The laws by cases make a table.
    let rate = text(&page(out, "type/Rate.html"));
    assert!(rate.contains("when Weight isyou get< 50≥ 59"), "{rate}");
    // A name in a text is no name.
    let fee = page(out, "type/Fee.html");
    assert!(!fee.contains("a Fee&quot;"), "{fee}");
}

#[test]
fn a_file_that_does_not_read_is_named() {
    let dir = tmpdir("unread");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("src/shop.can"), "Fee = Int\nPrice = \n").unwrap();
    let out = canon_doc(&dir);
    let message = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1));
    assert!(message.starts_with("error: "), "{message}");
    assert!(message.contains("shop.can:3:1: expected "), "{message}");
}

/// Cross-links are total by construction — names are global and
/// unambiguous — so a dangling one means the renderer, not the source,
/// is wrong.
#[test]
fn no_generated_link_dangles() {
    let out = library();
    let mut pages = Vec::new();
    collect(out, "html", &mut pages);
    collect(&shop("shop_links"), "html", &mut pages);
    assert!(pages.len() > 100, "only {} pages rendered", pages.len());

    for page in &pages {
        let html = fs::read_to_string(page).expect("read page");
        let dir = page.parent().expect("page has a parent");
        for href in hrefs(&html) {
            let (path, id) = href.split_once('#').unwrap_or((&href, ""));
            let target = match path {
                "" => page.clone(),
                path => dir.join(path),
            };
            let anchor = format!("id=\"{id}\"");
            assert!(
                target.exists()
                    && (id.is_empty() || fs::read_to_string(&target).unwrap().contains(&anchor)),
                "{} links to `{}`, which was not generated",
                page.strip_prefix(out).unwrap_or(page).display(),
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

/// Every `href="…"` in `html`, skipping absolute URLs.
fn hrefs(html: &str) -> Vec<String> {
    html.split("href=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .filter(|h| !h.starts_with("http") && !h.starts_with("data:"))
        .map(str::to_string)
        .collect()
}

/// `canon doc` over a directory of packages renders them as one site:
/// each under its own path with a link back up, an index listing them,
/// and one search over every package's types.
#[test]
fn a_directory_of_packages_renders_as_one_site() {
    let out = rendered(&copies(
        "site",
        &[
            ("canon", "packages/canon"),
            ("acme/router", "tests/fixtures/packages/router"),
        ],
    ));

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
        segments.contains(
            "Give a <code><a href=\"../type/RoutePath.html\">RoutePath</a></code>, get a"
        ),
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
