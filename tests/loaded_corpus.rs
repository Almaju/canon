//! The files that `canonc` loads for a program (`canonc/src/loaded/`), and
//! the import lines it asks of each, are those of `canon`.

use canon::ast::{Item, Module, EQUATION};
use canon::error::file_path;
use canon::loader::{bundled_package, load_module, LoadResult, FOUND, PRELUDE};
use canon::{deps, install, packed};
use common::canonc_entered;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

mod common;

const MAIN: &str = r#"Berth & Cargo & Depot & Need & Origin & Owner & Place & Program & Shelved & Spelling & Spellings & Volume & Volumes from loaded
Cored from core
Fault & Joint & Mark & Source & Texts & Unread from written

Column = Text
Columns = List(Text)

Columns & Int -> Column
  Column = "" when At(Columns & Int) = Nothing
  Column = Text when At(Columns & Int) = Text

Columns -> Laden | IoError ! Disk
  ! Laden = Laden(
    Origin = Text(Column(Columns & Int = 1))
    & Place = Text(Column(Columns & Int = 2))
    & Program(Raw = Text(Read(File = Column(Columns & Int = 4))))
    & Source = Text(Read(File = Column(Columns & Int = 3)))
  )
    when Length(Columns) = 4
  Laden = List() when Length(Columns) != 4

Depot & Volumes -> Told
  Told = "!{Message(Fault)}" when Cargo(Depot & Volumes) = Fault
  Told = "{Joint(Mark = "\n" & Texts = List(Loaded(Cargo) & (Volume -> Text = Berth(Volume))))}\u0001{
    Joint(
      Mark = "\n"
      & Texts = List(Needs(Cargo) & (Need -> Text = "{Berth(Need)} {Cored(Title(Need))} from {Path(Need)}"))
    )
  }\u0001{
    Joint(
      Mark = "\n"
      & Texts = List(
          Spellings(Cargo & Depot)
          & (Spelling -> Text = "{Berth(Spelling)} {Title(Spelling)} {Text(Spelling)}")
        )
    )
  }\u0001"
    when Cargo(Depot & Volumes) = Cargo

Laden = Volumes
Lines = List(Text)

Lines -> Laden | IoError ! Disk
  ! Laden = Laden(Columns = Split(Separator = "\t" & Text)) then Laden(Lines = Skipped(Lines & 1))
    when First(Lines) = Text
  Laden = List() when First(Lines) = Nothing

Origin & Place & Program & Source -> Laden
  Laden = List() when Volume(Origin & Place & Program & Source) = Unread
  Laden = List(Volume) when Volume(Origin & Place & Program & Source) = Volume

Paths = List(Text)

Paths & Volumes -> Reports | IoError ! Disk
  ! Depot = Depot(
    Owner = Text(Column(Columns & Int = 1))
    & Volumes = (Laden(Lines = Skipped(Lines & 1)) then Volumes)
  )
  ! Lines = Split(Separator = "\n" & Text(Read(File = Text))) when First(Paths) = Text
  Columns = Split(Separator = "\t" & Text = Joint(Mark = "" & Texts = Taken(Lines & 1)))
  Lines = List() when First(Paths) = Nothing
  Reports = Joint(
    Mark = "\u0000"
    & Texts = List(
        Skipped(Columns & 1)
        & (Text -> Text = Told(Depot & Volumes = Shelved(Berth = ":{Text}" & Stock(Depot))))
      )
  )

Paths -> Reports | IoError ! Disk
  ! Reports = Reports(
    Paths = Skipped(Paths & 1)
    & Volumes = Laden(Lines = Split(Separator = "\n" & Text(Read(File = Text))))
  )
    when First(Paths) = Text
  Reports = "" when First(Paths) = Nothing

Reports = Text

Run -> 0 | 1 ! Disk & Environment & Output
  ! new Output = old Output then Reports(Paths = Args(Environment))

Told = Text
"#;

/// Every file under `dir` that may declare a name, in order.
fn shelved(dir: &Path, is_own: bool, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            let is_left = name.starts_with('.') || name.contains('@');
            if !is_own || !(is_left || ["bindgen", "target"].contains(&&name[..])) {
                shelved(&path, is_own, out);
            }
        } else if name.ends_with(".can") || name.ends_with(".md") {
            out.push(path);
        }
    }
}

/// The files that some programs may name, and what `canon` loads for each.
struct Universe {
    owner: String,
    /// The package, the path in it and the path on disk of each file.
    files: Vec<(String, String, PathBuf)>,
    /// What each file loaded declares, packed, by its path on disk.
    declared: BTreeMap<String, String>,
    programs: Vec<Program>,
}

/// What follows the path of a file in that of what its types' shapes give.
const DERIVED: &str = " (derived ";

/// What reading or writing a type in JSON takes of the library, packed.
const IN_JSON: &str = "t6:InJson;f1:7:Encoded;1:7:Reverse;;";

struct Program {
    place: String,
    /// The files loaded, by package and path.
    loaded: BTreeSet<String>,
    needs: BTreeSet<String>,
    /// The name that each file's contested ones have inside.
    spellings: BTreeSet<String>,
}

/// What each file loaded declares, what its types' shapes give with it,
/// packed, by its path.
fn declared(result: &LoadResult) -> BTreeMap<String, String> {
    let mut files: BTreeMap<String, BTreeMap<u32, Item>> = BTreeMap::new();
    let mut in_json = BTreeSet::new();
    for (piece, item) in &result.pieces {
        let path = file_path(item.span().file).unwrap();
        let (path, what) = path.split_once(DERIVED).unwrap_or((&path, ""));
        if what.starts_with(|c: char| c.is_ascii_digit()) {
            in_json.insert(path.to_string());
        }
        let file = files.entry(path.to_string()).or_default();
        let mut item = (**item).clone();
        // An example says no more than a passage to its values.
        if let Item::Function(f) = &mut item {
            if f.name.name == EQUATION {
                f.name.name = "Bool".to_string();
                f.anonymous = true;
            }
        }
        file.insert(*piece, item);
    }
    let packed = |items: BTreeMap<u32, Item>| {
        let module = Module {
            imports: vec![],
            items: items.into_values().collect(),
            span: packed::NOWHERE,
            wit: None,
        };
        packed::packed(&module).expect("a program that packs")
    };
    files
        .into_iter()
        .map(|(path, items)| {
            let mut text = packed(items);
            if in_json.contains(&path) {
                text.insert_str(text.len() - 1, IN_JSON);
            }
            (path, text)
        })
        .collect()
}

/// The files that a program in `dir` may name.
fn universe(dir: &Path) -> Universe {
    let project = install::find_project_root(dir);
    let owner = project.as_deref().unwrap_or(dir).file_name().unwrap();
    let src = project.as_ref().map(|root| root.join("src"));
    let root = src.filter(|src| dir.starts_with(src));
    let root = root.unwrap_or_else(|| dir.to_path_buf());
    let mut files = Vec::new();
    let mut add =
        |from: &Path, is_own: bool, root: &Path, name: &dyn Fn(&str) -> (String, String)| {
            let mut found = Vec::new();
            shelved(from, is_own, &mut found);
            for path in found {
                let (origin, place) = name(&path.strip_prefix(root).unwrap().to_string_lossy());
                files.push((origin, place, path.canonicalize().unwrap()));
            }
        };
    let own = |place: &str| (String::new(), place.to_string());
    add(&root, true, &root, &own);
    if let Some(project) = &project {
        add(&project.join("bindgen"), false, project, &own);
    }
    if let Some(view) = deps::dir(dir).unwrap() {
        add(&view, false, &view, &|path| {
            let mut parts = path.splitn(3, '/').skip(1);
            let name = parts.next().unwrap().split('@').next().unwrap();
            (name.to_string(), parts.next().unwrap().to_string())
        });
    }
    Universe {
        owner: owner.to_string_lossy().into_owned(),
        files,
        declared: BTreeMap::new(),
        programs: vec![],
    }
}

impl Universe {
    /// Adds the program at `entry`, which `canon` loads as `result`.
    fn enter(&mut self, entry: &Path, result: &LoadResult) {
        let declared = declared(result);
        let mut program = Program {
            place: String::new(),
            loaded: BTreeSet::new(),
            needs: BTreeSet::new(),
            spellings: BTreeSet::new(),
        };
        for source in &result.local_sources {
            let is_it = |(_, _, path): &&(String, String, PathBuf)| *path == source.path;
            let (origin, place, _) = self.files.iter().find(is_it).unwrap();
            if source.path == entry {
                program.place = place.clone();
            }
            program.loaded.insert(format!("{origin}:{place}"));
            let lines = source.imports.iter();
            let lines = lines.map(|line| format!("{origin}:{place} {line}"));
            program.needs.extend(lines);
        }
        for (file, names) in &result.spellings {
            let path = file_path(*file).unwrap();
            let is_it = |(_, _, at): &&(String, String, PathBuf)| at.display().to_string() == path;
            let berth = match path.strip_prefix("canon/") {
                Some(place) if !place.contains(DERIVED) => format!("{PRELUDE}:{place}"),
                _ => match self.files.iter().find(is_it) {
                    Some((origin, place, _)) => format!("{origin}:{place}"),
                    None => continue,
                },
            };
            // What the solver finds goes by a name of its own.
            let lines = names.iter().filter(|(_, of)| !of.starts_with(FOUND));
            let lines = lines.map(|(name, of)| format!("{berth} {name} {of}"));
            program.spellings.extend(lines);
        }
        let of_library = declared
            .keys()
            .filter_map(|path| path.strip_prefix("canon/"));
        let written = of_library.filter(|path| !path.contains(" (derived "));
        program
            .loaded
            .extend(written.map(|path| format!("canon:{path}")));
        self.declared.extend(declared);
        self.programs.push(program);
    }

    /// Its manifest: its package's name and its programs, then every file.
    fn manifest(&self, at: &Path) -> PathBuf {
        std::fs::create_dir_all(at).unwrap();
        let places = self.programs.iter().map(|p| format!("\t{}", p.place));
        let mut manifest = self.owner.clone() + &places.collect::<String>();
        for (i, (origin, place, path)) in self.files.iter().enumerate() {
            let path = path.display().to_string();
            let packed = at.join(format!("{i}.packed"));
            let program = self.declared.get(&path).map_or(";", |text| &text[..]);
            std::fs::write(&packed, program).unwrap();
            manifest += &format!("\n{origin}\t{place}\t{path}\t{}", packed.display());
        }
        let path = at.join("manifest");
        std::fs::write(&path, manifest).unwrap();
        path
    }
}

/// What `canonc` answers otherwise than `canon` for the programs of `universe`.
fn differences(universe: &Universe, canonc: &Path, library: &Path, at: &Path) -> Vec<String> {
    let mut canon = Command::new(env!("CARGO_BIN_EXE_canon"));
    let canon = canon.arg("run").arg(canonc).arg(library);
    let ran = canon.arg(universe.manifest(at)).output().unwrap();
    if !ran.status.success() {
        let error = String::from_utf8_lossy(&ran.stderr);
        return vec![format!("{at:?}: {error}")];
    }
    let said = String::from_utf8(ran.stdout).expect("utf-8");
    let said: Vec<&str> = said.split('\0').collect();
    assert_eq!(said.len(), universe.programs.len(), "{at:?}");
    let mut out = Vec::new();
    for (program, said) in universe.programs.iter().zip(said) {
        let mut parts = said.split('\u{1}');
        let mut told = || -> BTreeSet<String> {
            let lines = parts.next().unwrap_or_default().lines();
            lines.map(str::to_string).collect()
        };
        let (loaded, mut needs, spellings) = (told(), told(), told());
        // The library's own lines are not checked again.
        needs.retain(|line| !line.starts_with(PRELUDE));
        let mut lines = Vec::new();
        for (what, canon, canonc) in [
            ("loads", &program.loaded, &loaded),
            ("asks", &program.needs, &needs),
            ("spells", &program.spellings, &spellings),
        ] {
            let mut less = canon.difference(canonc).peekable();
            let mut more = canonc.difference(canon).peekable();
            if less.peek().is_some() || more.peek().is_some() {
                let (less, more): (Vec<_>, Vec<_>) = (less.collect(), more.collect());
                lines.push(format!("{what} not {less:?}, but {more:?}"));
            }
        }
        if !lines.is_empty() {
            out.push(format!(
                "{} of {}: {}",
                program.place,
                universe.owner,
                lines.join("; ")
            ));
        }
    }
    out
}

#[test]
fn canonc_loads_the_same() {
    let canonc = canonc_entered("loaded_corpus", MAIN);
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = root.canonicalize().unwrap();
    let dir = canonc.parent().unwrap();
    let mut library = Universe {
        owner: PRELUDE.to_string(),
        files: vec![],
        declared: BTreeMap::new(),
        programs: vec![],
    };
    for (i, file) in bundled_package(PRELUDE).unwrap().files.iter().enumerate() {
        let path = dir.join(format!("{i}.can"));
        std::fs::write(&path, file.written).unwrap();
        let mut module = packed::unpacked(file.tree);
        module.imports.clear();
        let tree = packed::packed(&module).expect("a program that packs");
        let declared = (path.display().to_string(), tree);
        library.declared.extend([declared]);
        let place = file.path.to_string();
        library.files.push((PRELUDE.to_string(), place, path));
    }
    let library = library.manifest(&dir.join("library"));
    let mut entries = Vec::new();
    for tree in ["canon", "checker/ok", "runtime"] {
        let files = std::fs::read_dir(root.join("tests").join(tree)).unwrap();
        let files = files.flatten().map(|entry| entry.path());
        entries.extend(files.filter(|path| path.extension().is_some_and(|e| e == "can")));
    }
    for tree in ["examples", "tests/deps"] {
        for project in std::fs::read_dir(root.join(tree)).unwrap().flatten() {
            let files = ["src/main.can", "main.can"].map(|file| project.path().join(file));
            let is_whole = !project.file_name().to_string_lossy().starts_with("fail_");
            entries.extend(files.into_iter().filter(|path| is_whole && path.exists()));
        }
    }
    entries.extend(["docs/src/main.can", "canonc/src/main.can"].map(|path| root.join(path)));
    entries.sort();
    // The programs of a folder are read together, but for one whose types'
    // shapes give something, which is of that program alone.
    let mut shared: BTreeMap<&Path, Universe> = BTreeMap::new();
    let mut universes = Vec::new();
    for entry in &entries {
        let Ok(result) = load_module(entry) else {
            continue;
        };
        let dir = entry.parent().unwrap();
        let mut files = result
            .pieces
            .values()
            .map(|item| file_path(item.span().file));
        if files.any(|path| path.unwrap().contains(DERIVED)) {
            let mut alone = universe(dir);
            alone.enter(entry, &result);
            universes.push(alone);
        } else {
            let some = shared.entry(dir).or_insert_with(|| universe(dir));
            some.enter(entry, &result);
            // One run holds what it reads in memory.
            if some.programs.len() == 60 {
                universes.extend(shared.remove(dir));
            }
        }
    }
    universes.extend(shared.into_values());
    let count: usize = universes.iter().map(|u| u.programs.len()).sum();
    assert!(count > 100, "only {count} programs");
    println!("{} universes, {count} programs", universes.len());
    let universes: Vec<(usize, Universe)> = universes.into_iter().enumerate().collect();
    let differing = |some: &[(usize, Universe)]| -> Vec<String> {
        let each = some.iter();
        let each =
            each.flat_map(|(i, u)| differences(u, &canonc, &library, &dir.join(i.to_string())));
        each.collect()
    };
    let differing: Vec<String> = std::thread::scope(|scope| {
        let some = universes.chunks(universes.len().div_ceil(3));
        let runs: Vec<_> = some.map(|some| scope.spawn(|| differing(some))).collect();
        runs.into_iter()
            .flat_map(|run| run.join().unwrap())
            .collect()
    });
    assert!(differing.is_empty(), "{}", differing.join("\n"));
}
