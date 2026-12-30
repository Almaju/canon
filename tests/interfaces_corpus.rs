//! What `canonc` reads in WIT files (`canonc/src/interfaces/`) is what
//! `wit-parser` does.

use common::canonc_entered;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use wit_parser::{Handle, Resolve, Type, TypeDefKind, TypeId, TypeOwner};

mod common;

const MAIN: &str = r#"Arm & Arms & Held & Library & Lore & Shape from interfaces

Arms -> Strung
  Strung = "" when First(Arms) = Nothing
  Strung = "{Label(Arm)}:{Told(Held(Arm))} {Strung(Arms = Skipped(Arms & 1))}"
    when First(Arms) = Arm

Dumped = Text

Held -> Told
  Told = "_" when Held = Nothing
  Told = "{Family(Shape)}({Strung(Arms(Shape))})" when Held = Shape

Lore -> Dumped
  Dumped = Folded(
    Keys(Map = Lore)
    & Dumped = ""
    & (Dumped & Text -> Dumped = "{Dumped}{Text} = {Told(Held = Value(Key = Text & Map = Lore))}\n")
  )

Paths = List(Text)

Paths -> Texts | IoError ! Disk
  ! Texts = List(Text(Read(File = Text))) then Texts(Paths = Skipped(Paths & 1))
    when First(Paths) = Text
  Texts = List(Text)() when First(Paths) = Nothing

Run -> Nothing | Text ! Disk & Environment & Output
  ! new Output
    = old Output
        then Dumped(
               Lore = Library(Lore = Map(Text & Shape)() & Texts = Texts(Paths = Args(Environment)))
             )

Strung = Text
Texts = List(Text)
Told = Text
"#;

/// What the files of the repository say nowhere, one package in two files.
const TWO_FILES: [&str; 2] = [
    r#"/* What /* is */ skipped. */
package demo:corners@1.2.0-rc.1+b;

use other as nickname;

world skipped {
    import one: interface { gone: func(); }
    export two: func() -> string;
}

@since(version = 1.0.0)
interface first {
    use nickname.{%type as kind, thing,};
    @unstable(feature = later)
    use nickname.{absent};
    type bytes = list<u8, 16>;
    type same = tuple<own<thing>, borrow<thing>, thing>;
    variant either { left(kind), %right, }
    @since(version = 1.0.0)
    @deprecated(version = 1.1.0)
    all: async func(bytes: bytes, or: either) -> result<_, kind>;
    ends: func() -> tuple<stream<u8>, future<result<_, kind>>, stream, future>;
    fails: func() -> result<list<option<kind>>, tuple<f32, char>>;
}

@unstable(feature = later)
interface dropped {
    no: func();
}
"#,
    r#"interface other {
    enum %type { a, b }
    type absent = u8;
    resource thing {
        constructor(size: u32) -> result<thing>;
        @unstable(feature = later)
        hidden: func();
        read: async func(at: u64) -> list<u8>;
        shared: static func() -> thing;
    }
    resource empty;
    maybe: func() -> result<u8>;
}
"#,
];

/// What `wit-parser` finds in `resolve`, as `MAIN` tells it.
fn found(resolve: &Resolve) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for (id, _) in resolve.interfaces.iter() {
        // A world's own interface has no name to be asked by.
        let interface = &resolve.interfaces[id];
        let Some(home) = &interface.name.as_ref().and_then(|_| resolve.id_of(id)) else {
            continue;
        };
        for (name, id) in &interface.types {
            let shape = shape(resolve, &resolve.types[*id].kind);
            found.insert(format!("{home}.{name} = {shape}"));
        }
        for (name, func) in &interface.functions {
            let label = if func.kind.is_async() { "async" } else { "" };
            let mut arms = arm(resolve, label, func.result.as_ref());
            for param in &func.params {
                arms += &arm(resolve, &param.name, Some(&param.ty));
            }
            found.insert(format!("{home}#{name} = func({arms})"));
        }
    }
    found
}

fn arm(resolve: &Resolve, label: &str, ty: Option<&Type>) -> String {
    let told = ty.map_or("_".to_string(), |ty| told(resolve, ty));
    format!("{label}:{told} ")
}

fn told(resolve: &Resolve, ty: &Type) -> String {
    match ty {
        Type::Id(id) => match (&resolve.types[*id].name, &resolve.types[*id].kind) {
            (Some(_), _) => name(resolve, *id),
            (None, kind) => shape(resolve, kind),
        },
        Type::ErrorContext => "error-context()".to_string(),
        _ => format!("{}()", format!("{ty:?}").to_lowercase()),
    }
}

fn name(resolve: &Resolve, id: TypeId) -> String {
    let def = &resolve.types[id];
    let TypeOwner::Interface(owner) = def.owner else {
        panic!("a type of no interface: {def:?}");
    };
    let home = resolve.id_of(owner).unwrap();
    format!("{home}.{}()", def.name.as_ref().unwrap())
}

fn shape(resolve: &Resolve, kind: &TypeDefKind) -> String {
    let some = |label: &str, ty: &Type| arm(resolve, label, Some(ty));
    let any = |ty: &Option<Type>| ty.as_ref().map(|ty| some("", ty)).unwrap_or_default();
    let (family, arms) = match kind {
        TypeDefKind::Type(ty) => return told(resolve, ty),
        TypeDefKind::Handle(Handle::Own(id)) => return name(resolve, *id),
        TypeDefKind::Handle(Handle::Borrow(id)) => ("borrow", format!(":{} ", name(resolve, *id))),
        TypeDefKind::Record(r) => {
            let fields = r.fields.iter().map(|f| some(&f.name, &f.ty));
            ("record", fields.collect())
        }
        TypeDefKind::Resource => ("resource", String::new()),
        TypeDefKind::Flags(f) => {
            let flags = f.flags.iter().map(|f| arm(resolve, &f.name, None));
            ("flags", flags.collect())
        }
        TypeDefKind::Tuple(t) => ("tuple", t.types.iter().map(|ty| some("", ty)).collect()),
        TypeDefKind::Variant(v) => {
            let cases = v.cases.iter().map(|c| arm(resolve, &c.name, c.ty.as_ref()));
            ("variant", cases.collect())
        }
        TypeDefKind::Enum(e) => {
            let cases = e.cases.iter().map(|c| arm(resolve, &c.name, None));
            ("enum", cases.collect())
        }
        TypeDefKind::Option(ty) => ("option", some("", ty)),
        TypeDefKind::Result(r) => match (&r.ok, &r.err) {
            (ok, None) => ("result", any(ok)),
            (ok, Some(err)) => ("result", arm(resolve, "", ok.as_ref()) + &some("", err)),
        },
        TypeDefKind::List(ty) => ("list", some("", ty)),
        TypeDefKind::Map(key, value) => ("map", some("", key) + &some("", value)),
        TypeDefKind::FixedLengthList(ty, n) => ("list", some("", ty) + &format!(":{n}() ")),
        TypeDefKind::Future(ty) => ("future", any(ty)),
        TypeDefKind::Stream(ty) => ("stream", any(ty)),
        TypeDefKind::Unknown => unreachable!(),
    };
    format!("{family}({arms})")
}

#[test]
fn canonc_reads_the_same_interfaces() {
    let canonc = canonc_entered("interfaces_corpus", MAIN);
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |paths: &[PathBuf]| {
        let mut canon = Command::new(env!("CARGO_BIN_EXE_canon"));
        let ran = canon.arg("run").arg(&canonc).args(paths).output().unwrap();
        (
            ran.status.success(),
            String::from_utf8(ran.stdout).unwrap() + &String::from_utf8(ran.stderr).unwrap(),
        )
    };
    let compare = |paths: &[PathBuf], resolve: &Resolve| {
        let expected = found(resolve);
        let (is_read, said) = read(paths);
        assert!(is_read, "{paths:?}: {said}");
        let said: BTreeSet<String> = { said.lines().filter(|line| !line.is_empty()) }
            .map(str::to_string)
            .collect();
        let missing: Vec<_> = expected.difference(&said).collect();
        let extra: Vec<_> = said.difference(&expected).collect();
        assert!(
            missing.is_empty() && extra.is_empty(),
            "{paths:?}\nmissing {missing:#?}\nextra {extra:#?}"
        );
        expected.len()
    };

    let wasi = ["clocks", "filesystem", "sockets", "random", "cli", "http"];
    let wasi = wasi.map(|name| root.join(format!("packages/canon/wit/wasi/{name}.wit")));
    let mut resolve = Resolve::default();
    for path in &wasi {
        resolve.push_file(path).unwrap();
    }
    assert!(compare(&wasi, &resolve) > 100);

    let mut files = vec![root.join("packages/canon/sandbox/wit/sandbox.wit")];
    for dir in ["wit", "packages/sqlite/wit"] {
        let dir = std::fs::read_dir(root.join("tests/fixtures").join(dir)).unwrap();
        files.extend(dir.map(|entry| entry.unwrap().path()));
    }
    for file in files {
        let mut resolve = Resolve::default();
        resolve.push_file(&file).unwrap();
        compare(&[file], &resolve);
    }

    let dir = canonc.parent().unwrap().join("corners");
    std::fs::create_dir_all(&dir).unwrap();
    let sealed = |name: &str, component: &[u8]| {
        let path = dir.join(name);
        std::fs::write(&path, canon::wit::sealed(component)).unwrap();
        compare(&[path], wit_component::decode(component).unwrap().resolve());
    };
    let packages: Vec<_> = resolve.packages.iter().map(|(id, _)| id).collect();
    for id in packages {
        let package = wit_component::encode(&resolve, id, false).unwrap();
        sealed("package.hex", &package);
    }
    let shipped = "tests/fixtures/packages/sqlite/components/sqlite.wasm";
    sealed("shipped.hex", &std::fs::read(root.join(shipped)).unwrap());
    sealed("own.hex", &std::fs::read(&canonc).unwrap());
    let paths = [dir.join("first.wit"), dir.join("second.wit")];
    for (path, text) in paths.iter().zip(TWO_FILES) {
        std::fs::write(path, text).unwrap();
    }
    let mut resolve = Resolve::default();
    resolve.push_dir(&dir).unwrap();
    compare(&paths, &resolve);

    for (text, wrong) in [
        ("interface a { type b = list; }", "`list` of 0"),
        ("interface a { b: func(c u8); }", "expected `:`, found `u8`"),
        (
            "interface a { record func {} }",
            "expected a name, found `func`",
        ),
        ("world a {", "expected `}`, found the end"),
        ("interface a {} }", "expected the end, found `}`"),
    ] {
        let path = dir.join("wrong.wit");
        std::fs::write(&path, format!("package a:b;\n{text}")).unwrap();
        let (is_read, said) = read(&[path]);
        assert!(!is_read && said.contains(wrong), "{text}: {said}");
    }
}
