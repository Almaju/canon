//! Modules: a module is a folder, and two modules may declare the same
//! name. A file names its own folder's declarations and the prelude's
//! as they are; every other name comes through an import, one line per
//! module at the top of the file (`Id & Name from user`), which `canon
//! check --fix` writes, and stands behind its folder (`user.Id`) where the
//! file has two of that name. `tests/runtime/modules_share_a_name.can` runs the
//! accepted case.

use std::path::PathBuf;
use std::process::Command;

fn canon_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_canon"))
}

/// Writes `files` into a fresh package `src/`, returning its root.
fn package(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("canon_modules_{}_{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (file, body) in files {
        let path = root.join("src").join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }
    root
}

/// Runs `canon check` (plus `extra` flags) on the package at `root`,
/// returning (exit code, stderr).
fn check(root: &PathBuf, extra: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(canon_bin())
        .arg("check")
        .arg(root)
        .args(extra)
        .output()
        .expect("canon check spawns");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// What the package at `root` prints.
fn printed(root: &PathBuf) -> String {
    let out = Command::new(canon_bin())
        .arg("run")
        .arg(root)
        .output()
        .expect("canon run spawns");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr:\n{stderr}");
    String::from_utf8(out.stdout).unwrap()
}

const TWO_IDS: [(&str, &str); 2] = [
    ("billing/id.can", "Id = Int\n"),
    ("user/id.can", "Id = Text\n"),
];

#[test]
fn a_file_that_does_not_read_says_why_where_its_name_is_used() {
    let main = r#"Run -> Nothing ! Output
  ! new Output = old Output then Shout("hi")
"#;
    let shout = "Shout = Text\n\nText -> Shout\n  Shout = \"{Text}!\" when\n";
    let root = package("unread", &[("main.can", main), ("shout.can", shout)]);
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    assert!(stderr.contains("shout.can:5:1"), "stderr:\n{stderr}");
    assert!(!stderr.contains("is not known here"), "stderr:\n{stderr}");
}

#[test]
fn a_name_two_modules_declare_needs_an_import() {
    let main = r"Run -> Nothing ! Output
  ! new Output = old Output then Id(42)
";
    let root = package("ambiguous", &[TWO_IDS[0], TWO_IDS[1], ("main.can", main)]);
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    assert!(
        stderr.contains(
            "`Id` is ambiguous: more than one module declares it — import the one meant \
             (`Id from billing` or `Id from user`)"
        ),
        "stderr:\n{stderr}"
    );
}

#[test]
fn an_import_names_a_folder_from_the_package_root() {
    let files = [
        ("north/user/id.can", "Id = Text\n"),
        ("south/user/id.can", "Id = Int\n"),
    ];
    let main = r#"Id from north.user

Run -> Nothing ! Output
  ! new Output = old Output then Id("ada")
"#;
    let root = package("from_root", &[files[0], files[1], ("main.can", main)]);
    assert_eq!(check(&root, &[]).0, Some(0));

    let main = r#"Id from user

Run -> Nothing ! Output
  ! new Output = old Output then Id("ada")
"#;
    let root = package("not_a_suffix", &[files[0], files[1], ("main.can", main)]);
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    assert!(
        stderr.contains("`Id from user`: no module `user` declares `Id`"),
        "stderr:\n{stderr}"
    );
}

#[test]
fn fix_writes_the_imports_a_file_needs_and_drops_the_rest() {
    let main = r#"Key from canon

Run -> Nothing ! Output
  ! new Output = old Output then Id("ada")
"#;
    let root = package("fix", &[TWO_IDS[1], ("main.can", main)]);
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    assert!(
        stderr.contains("imports: add `Id from user`, remove `Key from canon`"),
        "stderr:\n{stderr}"
    );

    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    let fixed = std::fs::read_to_string(root.join("src/main.can")).unwrap();
    assert!(
        fixed.starts_with("Id from user\n\nRun -> Nothing ! Output\n"),
        "{fixed}"
    );
}

#[test]
fn the_own_package_comes_before_the_prelude() {
    let main = r#"Run -> Nothing ! Output
  ! new Output = old Output then Text(Prefixed(True)) then "{Number("12")}{Digits("34")}"
"#;
    let root = package(
        "prelude_last",
        &[
            ("lex/digits.can", "Digits = Text\n"),
            ("lex/number.can", "Number = Text\n"),
            ("rules/prefixed.can", "Prefixed = Bool\n"),
            ("main.can", main),
        ],
    );
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    assert!(
        stderr.contains(
            "imports: add `Digits from lex`, add `Number from lex`, add `Prefixed from rules`"
        ),
        "stderr:\n{stderr}"
    );
    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    let fixed = std::fs::read_to_string(root.join("src/main.can")).unwrap();
    assert!(
        fixed.starts_with("Digits & Number from lex\nPrefixed from rules\n\n"),
        "{fixed}"
    );
}

#[test]
fn a_name_the_folder_takes_from_the_prelude_is_imported() {
    let main = r#"Run -> Nothing ! Output
  ! new Output = old Output then Sorted(1)
"#;
    let sorted = "Int -> Sorted\n  Sorted = Int + 1\n\nSorted = Int\n";
    let root = package("taken_name", &[("main.can", main), ("sorted.can", sorted)]);
    let name = root.file_name().unwrap().to_string_lossy();
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    assert!(
        stderr.contains(&format!("imports: add `Sorted from {name}`")),
        "stderr:\n{stderr}"
    );
    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    let fixed = std::fs::read_to_string(root.join("src/main.can")).unwrap();
    assert_eq!(fixed, format!("Sorted from {name}\n\n{main}"));
}

/// The same import, whichever file of the folder is the first to name it.
#[test]
fn each_file_imports_the_name_the_folder_takes_from_the_prelude() {
    let main = r#"Run -> Nothing ! Output
  ! new Output = old Output then "{Early(1)}{Late(2)}"
"#;
    let early = "Early = Int\n\nInt -> Early\n  Early = Sorted(Int)\n";
    let late = "Int -> Late\n  Late = Sorted(Int)\n\nLate = Int\n";
    let sorted = "Int -> Sorted\n  Sorted = Int + 1\n\nSorted = Int\n";
    let root = package(
        "taken_by_all",
        &[
            ("early.can", early),
            ("late.can", late),
            ("main.can", main),
            ("sorted.can", sorted),
        ],
    );
    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    let name = root.file_name().unwrap().to_string_lossy();
    for file in ["early.can", "late.can"] {
        let fixed = std::fs::read_to_string(root.join("src").join(file)).unwrap();
        assert!(
            fixed.starts_with(&format!("Sorted from {name}\n\n")),
            "{file}:\n{fixed}"
        );
    }
}

/// A folder takes a name from the package's root, however the command line
/// writes the path of the package.
#[test]
fn a_package_is_the_same_from_where_it_stands() {
    let root = package("stands", &[("size.can", "Size = Int\n")]);
    let name = root.file_name().unwrap().to_string_lossy();
    let number =
        format!("Size from {name}\n\nNumber = Int\n\nSize -> Number\n  Number = Size + 1\n");
    let main = "Number from lex\n\nRun -> Nothing ! Output\n  ! new Output = old Output then \"{Number(Size = 2)}\"\n";
    std::fs::create_dir(root.join("src/lex")).unwrap();
    std::fs::write(root.join("src/lex/number.can"), number).unwrap();
    std::fs::write(root.join("src/main.can"), main).unwrap();
    let mut canon = Command::new(canon_bin());
    let canon = canon.current_dir(root.parent().unwrap()).arg("run");
    let out = canon.arg(&*name).output().expect("canon run spawns");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "3\n",
        "stderr:\n{stderr}"
    );
}

/// Every file at the top of a library is its entry, so none waits for
/// another to know its names.
#[test]
fn a_library_knows_its_names_whatever_file_comes_first() {
    let files = [
        ("assignment.can", "Assignment = Key & Text\n"),
        ("key.can", "Key = Text\n"),
        ("zone.can", "Zone = Key & Text\n"),
    ];
    let root = package("own_names", &files);
    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    let name = root.file_name().unwrap().to_string_lossy();
    for file in ["assignment.can", "zone.can"] {
        let fixed = std::fs::read_to_string(root.join("src").join(file)).unwrap();
        assert!(
            fixed.starts_with(&format!("Key from {name}\n\n")),
            "{file}:\n{fixed}"
        );
    }
}

/// `Items(Parsed(Text))` reads the `Listing` that `Parsed` stands for, which
/// its file never names; another folder has a `Listing` too.
#[test]
fn a_name_read_on_the_way_is_the_one_its_type_stands_for() {
    let main = r#"Shelf from guide
Slope from other

Run -> Nothing ! Output
  ! new Output = old Output then "no" when Shelf("abc") != Shelf
  ! new Output = old Output then "{Shelf}{Slope("de")}" when Shelf("abc") = Shelf
"#;
    let shelf = r#"Parsed & Unread from written

Shelf = Int

Text -> Shelf | Unread
  Shelf = Items(Parsed(Text))
"#;
    let slope = r#"Listing = Int
Slope = Text

Text -> Slope
  Listing = Length(Text)
  Slope = "{Listing}"
"#;
    let parsed = r#"Parsed = Listing

Text -> Parsed | Unread
  Parsed = Listing(Imports = 1 & Items = Length(Text)) when Length(Text) < 9
  Unread = "long" when Length(Text) >= 9

Unread = Text
"#;
    let listing = "Imports = Int\nItems = Int\nListing = Imports & Items\n";
    let files = [
        ("guide/shelf.can", shelf),
        ("main.can", main),
        ("other/slope.can", slope),
        ("written/listing.can", listing),
        ("written/parsed.can", parsed),
    ];
    assert_eq!(printed(&package("on_the_way", &files)), "32\n");
}

#[test]
fn a_module_gives_its_names_on_one_line() {
    let main = r#"Number from lex
Digits from lex

Run -> Nothing ! Output
  ! new Output = old Output then "{Number("12")}{Digits("34")}"
"#;
    let files = [
        ("lex/digits.can", "Digits = Text\n"),
        ("lex/number.can", "Number = Text\n"),
        ("main.can", main),
    ];
    let root = package("one_line", &files);
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    assert!(
        stderr.contains("not canonically formatted"),
        "stderr:\n{stderr}"
    );
    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    let fixed = std::fs::read_to_string(root.join("src/main.can")).unwrap();
    assert!(fixed.starts_with("Digits & Number from lex\n\n"), "{fixed}");
}

/// `Entry` is spelt alike in both folders, of an `Amount` that differs:
/// two types, and each folder's passages give its own.
#[test]
fn one_spelling_over_two_types_is_two_types() {
    let entry = |amount: &str, one: &str, shown: &str| {
        format!(
            "Amount = {amount}\nDay = Int\nEntry = Amount & Day\n\nInt -> Entry\n  \
             Entry = Entry(Amount = {one} & Day = Int)\n\nInt -> {shown}\n  \
             {shown} = \"{{Amount(Entry(Int))}} on {{Day(Entry(Int))}}\"\n\n\
             {shown} = Text\n"
        )
    };
    let main = r#"Owed from paid
Said from told

Run -> Nothing ! Output
  ! new Output = old Output then "{Owed(2)}, {Said(3)}"
"#;
    let (paid, told) = (entry("Int", "1", "Owed"), entry("Text", "\"one\"", "Said"));
    let files = [
        ("paid/entry.can", &paid[..]),
        ("told/entry.can", &told[..]),
        ("main.can", main),
    ];
    let root = package("one_spelling", &files);
    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    let run = Command::new(canon_bin()).arg("run").arg(&root).output();
    let run = run.expect("canon run spawns");
    let said = String::from_utf8_lossy(&run.stdout);
    assert_eq!(said.trim_end(), "1 on 2, one on 3", "{run:?}");
}

/// A name asked of a value is the one its file imports, even when the value
/// is itself of a type another folder names alike.
#[test]
fn a_type_asked_of_its_homonym_is_the_one_imported() {
    let files = [
        (
            "a/code.can",
            "Code = Text\n\nCoded = Code\n\nText -> Coded\n  Coded = \"<{Text}>\"\n",
        ),
        (
            "b/sent.can",
            "Code = Text\n\nCode -> Sent\n  Sent = \"sent {Code}\"\n\nSent = Text\n",
        ),
        (
            "main.can",
            "Coded from a\nCode & Sent from b\n\nRun -> Nothing ! Output\n  \
             ! new Output = old Output then Sent(Code(Coded(\"hi\")))\n",
        ),
    ];
    let root = package("homonym", &files);
    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    assert_eq!(printed(&root), "sent <hi>\n");
}

/// A value on its way to a choice goes through the case of its own folder,
/// though the file names another folder's alike.
#[test]
fn a_value_becomes_the_case_of_its_own_folder() {
    let files = [
        ("a/id.can", "Id = Int\n"),
        (
            "b/key.can",
            "Id = Int\nKey = Id | Unknown\n\nKey -> Said\n  Said = \"id {Id}\" when Key = Id\n  \
             Said = \"none\" when Key = Unknown\n\nSaid = Text\nUnknown = Bool\nUserId = Id\n",
        ),
        (
            "main.can",
            "Id from a\nKey & Said & UserId from b\n\nRun -> Nothing ! Output\n  \
             ! new Output = old Output then Said(Key(UserId(4))) then \"{Id(3) + 1}\"\n",
        ),
    ];
    let root = package("case", &files);
    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    assert_eq!(printed(&root), "id 4\n4\n");
}

/// A `Box` holds the `Inputs` of its own folder: another folder's, made of
/// what the `Parameters` hold, is no part of it.
#[test]
fn a_part_is_not_the_type_another_folder_names_alike() {
    let files = [
        (
            "a/box.can",
            "Box = Inputs & Parameters\n\nInputs = List(Int)\n\nParameters = List(Text)\n",
        ),
        (
            "b/crate.can",
            "Crate = Inputs & Parameters\n\nInputs = List(Text)\n\nParameters = List(Int)\n",
        ),
        (
            "main.can",
            "Box from a\nInputs & Parameters from b\n\nMade = Box\n\nNothing -> Made\n  \
             Made = Box(Inputs = List(\"a\") & Parameters = List(3))\n\nRun -> Nothing ! Output\n  \
             ! new Output = old Output then Text(Length(Parameters(Made())))\n",
        ),
    ];
    let root = package("alike", &files);
    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    let said = "a `Box` is made of `a.Inputs` and `a.Parameters`, not of `Inputs`";
    assert!(stderr.contains(said), "{stderr}");
}

/// A test beside what it tests is one of its package's, and reaches the
/// folders its package does.
#[test]
fn a_test_in_a_folder_reads_the_other_folders() {
    let test = "Id from user\n\nTold(Id(41)) = 42\n";
    let told = "Id from user\n\nId -> Told\n  Told = Id + 1\n\nTold = Int\n";
    let root = package(
        "test_in_a_folder",
        &[
            ("billing/told.can", told),
            ("billing/told_test.can", test),
            ("main.can", "Run -> Nothing\n"),
            ("user/id.can", "Id = Int\n"),
        ],
    );
    let out = Command::new(canon_bin())
        .arg("test")
        .arg(root.join("src"))
        .output()
        .expect("canon test spawns");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr:\n{stderr}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("[ ok ] Told(Id(41)) = 42"), "{stdout}");
}

/// `Items`, a part of a type of another folder, is not the prelude's.
#[test]
fn a_part_named_as_a_type_of_the_prelude_is_the_part() {
    let main = "Listing from shop\n\nListing -> Told\n  Told = Length(Items(Listing))\n\nRun -> Nothing ! Output\n  ! new Output = old Output then \"{Told(Listing(Items = (\"a\" then \"b\") & Owner = \"me\"))}\"\n\nTold = Int\n";
    let listing = "Items = List(Text)\nListing = Items & Owner\nOwner = Text\n";
    let root = package(
        "part_of_the_prelude",
        &[("main.can", main), ("shop/listing.can", listing)],
    );
    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    let out = Command::new(canon_bin())
        .arg("run")
        .arg(&root)
        .output()
        .expect("canon run spawns");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.stdout, b"2\n", "stderr:\n{stderr}");
}

/// What a part is, where two folders name one so: what it is in the folder
/// of the type that holds it.
#[test]
fn a_part_is_what_its_own_folder_says() {
    let main = "Order from shop\n\nOrder -> Told\n  Told = \"none\" when Given(Order) = Missing\n  Told = \"{Paid}\" when Given(Order) = Paid\n\nRun -> Nothing ! Output\n  ! new Output = old Output then Told(Order(Text = \"a\"))\n\nTold = Text\n";
    let order = "Given = Missing | Paid\nOrder = Given & Owner\nOwner = Text\nPaid = Int\n\nText -> Order\n  Order = Order(Given = Given(Paid = 3) & Owner = Text)\n";
    let root = package(
        "part_of_its_folder",
        &[
            ("bank/given.can", "Given = Text\n"),
            ("main.can", main),
            ("shop/order.can", order),
        ],
    );
    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    let out = Command::new(canon_bin())
        .arg("run")
        .arg(&root)
        .output()
        .expect("canon run spawns");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.stdout, b"3\n", "stderr:\n{stderr}");
}

/// The same where the file imports from both folders.
#[test]
fn a_part_is_what_the_folder_of_its_holder_says() {
    let main = "Order from shop\nTeller from till\n\nOrder & Teller -> Told\n  Told = \"{Paid} to {Teller}\" when Given(Order) = Paid\n  Told = \"{Teller} waits\" when Given(Order) = Missing\n\nRun -> Nothing ! Output\n  ! new Output = old Output then Told(Order(Text = \"a\") & Teller(\"Ann\"))\n\nTold = Text\n";
    let order = "Given = Missing | Paid\nOrder = Given & Owner\nOwner = Text\nPaid = Int\n\nText -> Order\n  Order = Order(Given = Given(Paid = 3) & Owner = Text)\n";
    let root = package(
        "part_of_its_holder",
        &[
            ("till/given.can", "Given = Text\n"),
            ("till/teller.can", "Teller = Text\n"),
            ("main.can", main),
            ("shop/order.can", order),
        ],
    );
    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    let out = Command::new(canon_bin())
        .arg("run")
        .arg(&root)
        .output()
        .expect("canon run spawns");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.stdout, b"3 to Ann\n", "stderr:\n{stderr}");
}

/// A choice that is a case of another is the one of its folder, where
/// another file asks for the whole.
#[test]
fn a_case_is_what_the_folder_of_its_choice_says() {
    let main = "Hill & Item & Lake from b\n\nItem -> Tag\n  Tag = \"lake\" when Item = Lake\n  Tag = Label(Whole(Made(Int(Hill)))) when Item = Hill\n\nRun -> Nothing ! Output\n  ! new Output = old Output then Tag(Item(Hill(5)))\n\nTag = Text\n";
    let made = "Dent & Depth & Edge & Item from a\n\nInt & Item -> Made\n  Made = Dent(Depth = Int & Width = 1) when Item = Dent\n  Made = Item when Item = Edge\n\nInt -> Made\n  Made = Edge(Int) when Int <= 3\n  Made = Made(Int & Item = Dent(Depth = 1 & Width = 2)) when Int > 3\n\nMade = Item\n";
    let whole = "Dent & Edge & Item from a\n\nBlob = Int\nLabel = Text\nWhole = Blob | Item\n\nWhole -> Label\n  Label = \"blob {Blob}\" when Whole = Blob\n  Label = \"dent {Depth(Dent)}\" when Item = Dent & Whole = Item\n  Label = \"edge {Edge}\" when Item = Edge & Whole = Item\n";
    let root = package(
        "case_of_its_choice",
        &[
            (
                "a/item.can",
                "Dent = Depth & Width\nDepth = Int\nEdge = Int\nItem = Dent | Edge\nWidth = Int\n",
            ),
            ("b/item.can", "Hill = Int\nItem = Hill | Lake\nLake = Int\n"),
            ("main.can", main),
            ("made.can", made),
            ("whole.can", whole),
        ],
    );
    let out = Command::new(canon_bin())
        .arg("run")
        .arg(&root)
        .output()
        .expect("canon run spawns");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.stdout, b"dent 5\n", "stderr:\n{stderr}");
}

/// A name of the prelude stays the prelude's beside a folder that has a type
/// of the same name, which no type imported from there holds.
#[test]
fn a_name_of_the_prelude_is_not_hidden_by_another_folder() {
    let main = "Row from deep\n\nList(Int) -> Told\n  Told = \"alone\" when Distinct(List)\n  Told = \"twice\" when Distinct(List) = False\n\nRun -> Nothing ! Output\n  ! new Output = old Output then \"{Told(1 then 2)} {Length(Row(1 then 3))}\"\n\nTold = Text\n";
    let row = "Distinct = List(Int)\n\nList(Int) -> Distinct\n  Distinct = Filtered(List & Int > 1)\n\nList(Int) -> Row\n  Row = Distinct(List)\n\nRow = List(Int)\n";
    let root = package(
        "name_of_the_prelude",
        &[("deep/row.can", row), ("main.can", main)],
    );
    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    let out = Command::new(canon_bin())
        .arg("run")
        .arg(&root)
        .output()
        .expect("canon run spawns");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.stdout, b"alone 1\n", "stderr:\n{stderr}");
}

#[test]
fn an_operation_the_prelude_binds_is_not_hidden_by_another_folder() {
    let main = r#"Each from other

List(Text) -> Turned
  Turned = "{Length(Reversed(List(List & (Text -> Text = "{Text}!"))))}"

Run -> Nothing ! Output
  ! new Output = old Output then "{Each("a")} {Turned("b" then "c")}"

Turned = Text
"#;
    let each = "Each = Text\n\nText -> Each\n  Each = \"<{Text}>\"\n";
    let files = [("main.can", main), ("other/each.can", each)];
    let root = package("bound_by_the_prelude", &files);
    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    assert_eq!(printed(&root), "<a> 2\n");
}

/// Of two types of one name that a file reaches without writing either, the
/// nearest is meant.
#[test]
fn a_name_nobody_imports_is_the_nearest() {
    let near = "Item = Text\nKind = Item | Row\nRow = Int\n";
    let far = "Box = Lid & Side\nLid = Text\nSide = Item & Mark\nItem = Int\nMark = Int\n";
    let main = "Lid from far\nKind from near\n\nKind & Lid -> Told\n  Told = \"another\" when Kind != Row\n  Told = Lid when Kind = Row\n\nRun -> Nothing ! Output\n  ! new Output = old Output then \"{Told(Kind(Row = 1) & Lid = \"row\")}\"\n\nTold = Text\n";
    let root = package(
        "nearest_name",
        &[
            ("far/lid.can", far),
            ("main.can", main),
            ("near/kind.can", near),
        ],
    );
    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    let out = Command::new(canon_bin())
        .arg("run")
        .arg(&root)
        .output()
        .expect("canon run spawns");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.stdout, b"row\n", "stderr:\n{stderr}");
}

/// A name that a law gives a value to is no type of another folder.
#[test]
fn a_type_of_a_folder_nobody_imports_leaves_its_name_free() {
    let main = "Int -> Told\n  Later = Int + 1\n  Told = \"{Later}\"\n\nRun -> Nothing ! Output\n  ! new Output = old Output then Told(41)\n\nTold = Text\n";
    let root = package(
        "free_name",
        &[("main.can", main), ("shop/later.can", "Later = Text\n")],
    );
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
}

/// What a value is a name for goes by what the file that names it says, not
/// by a namesake at the root of the package.
#[test]
fn a_value_is_read_through_its_name_where_that_name_is_given() {
    let scope = "Bulk = Int\n\nInt -> Scope\n  Scope = Scope(Bulk = Int & Tally = 7)\n\nScope = Bulk & Tally\nTally = Int\n";
    let seen =
        "Scope & Text -> Seen\n  Seen = \"{Reading(Scope)}{Depth(Scope)}{Text}\"\n\nSeen = Text\n";
    let opened = "Depth & Reading & Scope from b\n\nInt -> Opened\n  Opened = Scope(Depth = Int & Reading = \"r\")\n\nOpened = Scope\n";
    let unasked = "Seen from b\n\nInt -> Unasked\n  Unasked = Seen(Scope = Opened(Int) & Text = \"x\")\n\nUnasked = Text\n";
    let main = "Unasked from c\n\nRun -> Nothing ! Output\n  ! new Output = old Output then \"{Unasked(Int = 4)} {Bulk(Scope(5))}\"\n";
    let root = package(
        "read_through_its_name",
        &[
            (
                "b/scope.can",
                "Depth = Int\nReading = Text\nScope = Depth & Reading\n",
            ),
            ("b/seen.can", seen),
            ("c/opened.can", opened),
            ("c/unasked.can", unasked),
            ("main.can", main),
            ("scope.can", scope),
        ],
    );
    assert_eq!(printed(&root), "r4x 5\n");
}

/// A part of a value from another module is that module's, in a list put
/// together item by item too, whatever a namesake here is.
#[test]
fn a_part_is_its_modules_in_a_list_put_together() {
    let passage = "Inputs = List(Text)\n\nInt -> Passage\n  Passage = Passage(Inputs = List(\"{Int}\") & Path = \"b\")\n\nPassage = Inputs & Path\nPath = Text\n";
    let main = r#"Passage from written

Inputs = List(Int)
Passages = List(Passage)

Passages -> Words
  Words = Folded(
    Passages
    & Words = List(Text)()
    & (Passage & Words -> Words = Words then Words(Texts = (Inputs(Passage) then ".")))
  )

Run -> Nothing ! Output
  ! new Output
    = old Output then "{Length(Words(Passages = List(Passage(1))))}{Length(Inputs = List(1))}"

Texts = List(Text)

Texts -> Words
  Words = Texts

Words = List(Text)
"#;
    let files = [("main.can", main), ("written/passage.can", passage)];
    assert_eq!(printed(&package("put_together", &files)), "21\n");
}

/// What a test declares is its own: an import from its folder does not find it.
#[test]
fn a_name_of_a_test_is_not_its_folders() {
    let files = [
        (
            "main.can",
            "Id from user\n\nRun -> Nothing ! Output\n  ! new Output = old Output then Id(\"ada\")\n",
        ),
        ("user/id.can", "Id = Text\n"),
        ("user/id_test.can", "Id = Int\n\nId(3) = 3\n"),
    ];
    let (code, stderr) = check(&package("of_a_test", &files), &[]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
}

#[test]
fn a_part_is_the_one_its_type_holds() {
    // The prelude has an `Item` too, that of a `Set`. The bodies found for
    // the laws of a file say the same one.
    let count = r"Arrow & Word from tree
Header from header

Count = Int

Header -> Count
  Count = Arrow when Item(Header) = Arrow
  Count = Length(Word) when Item(Header) = Word
";
    let sizes = r"Arrow & Word from tree
Header from header

Header -> Sizes
  Sizes = List() when Item(Header) = Arrow
  Sizes = Turned(List(Length(Word)) then Place(Header)) when Item(Header) = Word

List(T) -> Turned(T)
  Turned(List 1 then List 2) = Turned(List 2) then Turned(List 1)
  Turned(List()) = List()
  Turned(List(T)) = List(T)

Sizes = List(Int)
Turned(T) = List(T)
";
    let main = r#"Count & Header & Place & Sizes from header
Item & Word from tree

Header -> Told
  Told = "{Count(Header)} {Length(Sizes(Header))}"

Run -> Nothing ! Output
  ! new Output = old Output then Told(Header(Item = Word("abc") & Place = 1))

Told = Text
"#;
    let item = "Arrow = Int\nItem = Arrow | Word\nWord = Text\n";
    let header = "Item from tree\n\nHeader = Item & Place\nPlace = Int\n";
    let files = [
        ("header/count.can", count),
        ("header/header.can", header),
        ("header/sizes.can", sizes),
        ("main.can", main),
        ("tree/item.can", item),
    ];
    let root = package("part", &files);
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    let ran = Command::new(canon_bin()).arg("run").arg(&root).output();
    let ran = ran.expect("canon run spawns");
    let stderr = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "3 2\n", "{stderr}");
}

#[test]
fn a_type_two_files_declare_has_the_passages_of_both() {
    let fib = "Fib = Int

Int -> Fib
  Fib = Fib(Int - 1) + Fib(Int - 2) when Int > 1
  Fib = Int when Int <= 1
";
    let main = r#"Fib = Int

Run -> Nothing ! Output
  ! new Output = old Output then "{Fib(10)}"
"#;
    let root = package("two_files", &[("fib.can", fib), ("main.can", main)]);
    assert_eq!(printed(&root), "55\n");
}

#[test]
fn a_type_named_only_by_an_empty_map_is_imported() {
    let root = package(
        "empty_map",
        &[
            ("depot/shape.can", "Shape = Int\n"),
            (
                "depot/lore.can",
                "Lore = Map(Text & Shape)\n\nLore -> Told\n  Told = \"{Length(Keys(Map = Lore))}\"\n\nTold = Text\n",
            ),
            (
                "main.can",
                "Lore & Shape & Told from depot\n\nRun -> Nothing ! Output\n  ! new Output = old Output then Told(Lore = Map(Text & Shape)())\n",
            ),
        ],
    );
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    assert_eq!(printed(&root), "0\n");
}

/// What a test declares is its own: a file elsewhere that names a type alike
/// has its own type still.
#[test]
fn a_type_of_a_test_stays_in_the_test() {
    let main = "Asked = List(Text)\n\nInt -> Asked\n  Asked = List(\"a{Int}\")\n\nRun -> Nothing ! Output\n  ! new Output = old Output then \"{Length(List(\"b\") then Asked(1))}\"\n";
    let root = package(
        "of_a_test",
        &[
            ("a/told_test.can", "Asked = Tale\n\nTale = Int & Text\n"),
            ("main.can", main),
        ],
    );
    assert_eq!(printed(&root), "2\n");
}

/// A binding is known by its path: one out of place is told, not skipped.
#[test]
fn a_binding_out_of_place_is_refused() {
    let files = [
        ("main.can", "Run -> 0\n"),
        ("../bindgen/clock/main.can", "Now = Int\n"),
    ];
    let root = package("out_of_place", &files);
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    assert!(
        stderr.contains("vendored file `clock/main.can` must live in a folder"),
        "stderr:\n{stderr}"
    );
}

/// Programs side by side in a folder see the files they name, and those that
/// these name, and nothing else of the folder.
#[test]
fn a_loose_program_sees_the_files_it_names() {
    let files = [
        ("../loose/main.can", "Age from people.ages\n\nRun -> Nothing ! Output\n  ! new Output = old Output then \"{Age(Int = 3)}\"\n"),
        ("../loose/people/ages/age.can", "Age = Years\n"),
        ("../loose/people/ages/years.can", "Years = Int\n"),
        ("../loose/unread.can", "Broken = = Int\n"),
    ];
    let root = package("loose", &files);
    assert_eq!(printed(&root.join("loose/main.can")), "3\n");
}

const TWO_FOLDERS: [(&str, &str); 2] = [
    (
        "order/label.can",
        "Id = Int\n\nId -> Label\n  Label = \"order {Id}\"\n\nLabel = Text\n",
    ),
    (
        "user/greeting.can",
        "Greeting = Text\n\nId -> Greeting\n  Greeting = \"hello {Id}\"\n\nId = Text\n",
    ),
];

/// The faults of a `main.can` beside `TWO_FOLDERS` whose entry prints `said`.
fn refused(name: &str, imports: &str, said: &str) -> String {
    let main =
        format!("{imports}\n\nRun -> Nothing ! Output\n  ! new Output = old Output then {said}\n");
    let root = package(name, &[TWO_FOLDERS[0], TWO_FOLDERS[1], ("main.can", &main)]);
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    stderr
}

#[test]
fn two_types_of_one_name_stand_behind_their_folders() {
    let main = r#"Greeting & Id from user
Id & Label from order

Paired = Text

Run -> Nothing ! Output
  ! new Output = old Output then "{Paired(order.Id = 7 & user.Id = "ada")}"

order.Id & user.Id -> Paired
  Paired = "{Greeting(user.Id)}, {Label(order.Id)}"
"#;
    let root = package(
        "behind",
        &[TWO_FOLDERS[0], TWO_FOLDERS[1], ("main.can", main)],
    );
    let (_, stderr) = check(&root, &["--fix"]);
    let (code, _) = check(&root, &[]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    assert_eq!(printed(&root), "hello ada, order 7\n");
}

#[test]
fn the_own_folder_keeps_the_bare_name() {
    let main = r#"Id & Label from order

Id = Bool

Id -> Said
  Said = "no" when Id = False
  Said = "yes" when Id

Run -> Nothing ! Output
  ! new Output = old Output then "{Said(Id = True)}, {Label(order.Id = 7)}"

Said = Text
"#;
    let root = package("own", &[TWO_FOLDERS[0], ("main.can", main)]);
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    assert_eq!(printed(&root), "yes, order 7\n");
}

#[test]
fn a_folder_before_a_name_that_has_no_homonym_is_refused() {
    let stderr = refused(
        "alone",
        "Greeting & Id from user",
        r#"Greeting(user.Id = "ada")"#,
    );
    assert!(
        stderr.contains("only one `Id` is named here: write `Id`, without `user.`"),
        "stderr:\n{stderr}"
    );
}

#[test]
fn a_bare_name_imported_from_two_folders_is_refused() {
    let stderr = refused(
        "bare",
        "Greeting & Id from user\nId & Label from order",
        r#""{Greeting(Id = "ada")}, {Label(order.Id = 7)}""#,
    );
    assert!(
        stderr.contains("`Id` comes from two folders here: write `user.Id` for this one"),
        "stderr:\n{stderr}"
    );
}

#[test]
fn a_name_of_two_folders_is_refused_in_the_file_that_says_it() {
    let main = "Said from told\n\nId = Text\n\nRun -> Nothing ! Output\n  ! new Output = old Output then \"{Said(Id = \"ada\")}\"\n";
    let said = "Greeting & Id from user\nId & Label from order\n\nSaid = Text\n\nText -> Said\n  Said = \"{Greeting(Id = Text)}, {Label(order.Id = 7)}\"\n";
    let root = package(
        "located",
        &[
            TWO_FOLDERS[0],
            TWO_FOLDERS[1],
            ("main.can", main),
            ("told/said.can", said),
        ],
    );
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    assert!(stderr.contains("told/said.can:"), "stderr:\n{stderr}");
}

#[test]
fn a_type_is_its_folders_whatever_it_is_made_of() {
    let main = r#"Greeting from user
Order from order

Run -> Nothing ! Output
  ! new Output = old Output then Greeting(Id(Order("b")))
"#;
    let root = package(
        "homonyms",
        &[
            ("order/order.can", "Id = Text\nLabel = Text\nOrder = Id & Label\n\nText -> Order\n  Order = Order(Id = \"order-{Text}\" & Label = Text)\n"),
            TWO_FOLDERS[1],
            ("main.can", main),
        ],
    );
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    assert!(
        stderr.contains("`order.Id` is not a `user.Id`"),
        "stderr:\n{stderr}"
    );
}

#[test]
fn two_folders_each_have_their_passage_to_one_name() {
    let label =
        |word: &str| format!("Label = Text\n\nText -> Label\n  Label = \"{word}-{{Text}}\"\n");
    let shown = |word: &str| {
        format!("Shown{word} = Text\n\nText -> Shown{word}\n  Shown{word} = \"{{Label(Text)}}\"\n")
    };
    let main = r#"ShownOrder from order
ShownUser from user

Run -> Nothing ! Output
  ! new Output = old Output then "{ShownOrder("a")} {ShownUser("b")}"
"#;
    let root = package(
        "passages",
        &[
            ("main.can", main),
            ("order/label.can", &label("order")),
            ("order/shown-order.can", &shown("Order")),
            ("user/label.can", &label("user")),
            ("user/shown-user.can", &shown("User")),
        ],
    );
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    assert_eq!(printed(&root), "order-a user-b\n");
}

#[test]
fn a_name_is_not_read_with_the_header_of_its_homonym() {
    let root = package(
        "headers",
        &[
            (
                "main.can",
                r#"Coded from code
Twig from kinds
Opted & State from state

Run -> Nothing ! Output
  ! new Output = old Output then "{Opted(Twig = "a" & State = "b")} {Coded("c")}"
"#,
            ),
            (
                "code/coded.can",
                r#"Coded = Text

Text -> Coded
  Coded = "{Text}{Mapping(Scope = 3)}"
"#,
            ),
            (
                "code/mapping.can",
                r#"Mapping = Text

Scope -> Mapping
  Mapping = "{Scope}"
"#,
            ),
            ("code/scope.can", "Scope = Int\n"),
            (
                "kinds/inferred.can",
                r#"Inferred = Text

Twig & Scope -> Inferred
  Inferred = "{Twig}{Scope}"
"#,
            ),
            ("kinds/mapping.can", "Mapping = Text\n"),
            ("kinds/scope.can", "Scope = Text\n"),
            ("kinds/twig.can", "Twig = Text\n"),
            (
                "state/opted.can",
                r#"Inferred & Mapping & Twig from kinds

Twig & State -> Opted
  Opted = Mapping(Text(Inferred(Twig & Scope = Untelling(State))))

Opted = Mapping
"#,
            ),
            ("state/state.can", "State = Text\n"),
            (
                "state/untelling.can",
                r#"Scope from kinds

State -> Untelling
  Untelling = Scope(Text(State))

Untelling = Scope
"#,
            ),
        ],
    );
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(1), "stderr:\n{stderr}");
    assert!(
        stderr.contains("`Scope from code` or `Scope from kinds`"),
        "stderr:\n{stderr}"
    );
}

#[test]
fn a_case_neither_declared_nor_imported_holds_nothing() {
    let paint = "Paint = Dark | Light\n\nText -> Paint\n  Paint = Dark when Text = \"d\"\n  Paint = Light when Text != \"d\"\n";
    let told = "Dark = Text\n\nText -> Told\n  Told = \"{Dark(Text)}!\"\n\nTold = Text\n";
    let shade = "Paint -> Shade\n  Shade = \"dark\" when Paint = Dark\n  Shade = \"light\" when Paint = Light\n\nShade = Text\n";
    let main = r#"Paint & Shade from paint
Told from word

Run -> Nothing ! Output
  ! new Output = old Output then "{Shade(Paint("d"))} {Told("a")}"
"#;
    let root = package(
        "cases",
        &[
            ("main.can", main),
            ("paint/paint.can", paint),
            ("paint/shade.can", shade),
            ("word/told.can", told),
        ],
    );
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    assert_eq!(printed(&root), "dark a!\n");
}

/// A folder may take the name of a capability of the prelude for a record,
/// and a file may use both.
#[test]
fn a_record_named_like_a_capability_keeps_its_parts() {
    let files = [
        (
            "ran/ran.can",
            "Code = Int\nOutput = Code & Stdout\nRan = Output\nStdout = Text\n\nText -> Ran\n  \
             Ran = Output(Code = 3 & Stdout = Text)\n",
        ),
        (
            "main.can",
            "Output from canon.wasi.cli.stdout\nRan from ran\n\nRun -> Nothing ! Output\n  \
             ! new Output = old Output then \"{Code(Ran(\"a\"))} {Stdout(Ran(\"b\"))}\"\n",
        ),
    ];
    let root = package("capability", &files);
    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    assert_eq!(printed(&root), "3 b\n");
}

/// A name that a folder declares in a file of another name, and the prelude
/// too, is not taken for that of a third folder whose file has its name.
#[test]
fn a_file_of_another_folder_does_not_take_a_name_of_the_prelude() {
    let root = package(
        "prelude_name",
        &[
            (
                "main.can",
                r#"Arrow & Item & Name from tree
Size from wrapped

Item -> Told
  Told = "none" when Item = Arrow
  Told = Text(Name) when Item = Name

Run -> Nothing ! Output
  ! new Output = old Output then "{Told(Item("a"))}{Size("abc")}"

Told = Text
"#,
            ),
            (
                "tree/expr.can",
                r#"Body = List(Expr)
Expr = Text
"#,
            ),
            (
                "tree/item.can",
                r#"Arrow = Body & Name
Item = Arrow | Name
Name = Text

Text -> Item
  Item = Name(Text)
"#,
            ),
            (
                "wrapped/body.can",
                r#"Body = Text
Size = Int

Text -> Size
  Size = Length(Text)
"#,
            ),
        ],
    );
    let (code, stderr) = check(&root, &[]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    assert_eq!(printed(&root), "a3\n");
}

/// A file that asks `Realm != Command` speaks of the other cases without
/// writing them: they are those of `Realm`, whatever another folder names so.
#[test]
fn a_case_that_a_file_does_not_write_is_that_of_its_choice() {
    let files = [
        (
            "main.can",
            "Handler from route\n\nRun -> Nothing ! Output\n  ! new Output = old Output then \"{Label(Realm(0))} {Size(Handler(Name = \"a\" & Size = 2))}\"\n",
        ),
        ("route/handler.can", "Handler = Name & Size\nName = Text\nSize = Int\n"),
        (
            "said/label.can",
            "Realm -> Label\n  Label = \"command\" when Realm = Command\n  \
             Label = \"other\" when Realm != Command\n\nLabel = Text\n",
        ),
        (
            "world/realm.can",
            "Int -> Realm\n  Realm = Command when Int > 0\n  Realm = Handler when Int < 0\n  \
             Realm = Ordinary when Int = 0\n\nRealm = Command | Handler | Ordinary\n",
        ),
    ];
    let root = package("unwritten_case", &files);
    let (code, stderr) = check(&root, &["--fix"]);
    assert_eq!(code, Some(0), "stderr:\n{stderr}");
    assert_eq!(printed(&root), "other 2\n");
}
