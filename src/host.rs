//! What `canonc` asks of the machine while it makes a program of its files
//! (`canonc/src/program/`): the files there are, those of the prelude, the WIT
//! and the components of the project; and where what it compiles is kept.

use crate::loader::{bundled_twin, prelude_names, BundledFile, PRELUDE};
use crate::reading::{sheets, unbound, CANON_PACKAGES};
use crate::{install, prelude, score, wit};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::{fs, thread};

/// What a program compiles to: the letters of the worlds it starts in (`r` for
/// a `Run`, `h` for a server, `p` for a page), a component or a web app's core
/// module, and the world of a component, written in WIT.
pub struct Built {
    pub worlds: String,
    pub bytes: Vec<u8>,
    pub wit: String,
}

#[derive(Default)]
pub struct Host {
    /// A file as an editor holds it, saved or not.
    pub open: Option<(PathBuf, String)>,
    /// What was compiled, by its entry.
    pub built: BTreeMap<String, Built>,
    /// What was to be warned of, where nobody listens.
    pub said: Vec<String>,
}

/// What is wrong at a place of a file: `""` and 0 for none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fault {
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub length: usize,
    pub message: String,
}

impl Fault {
    pub(crate) fn of(row: &str) -> Fault {
        let [path, line, column, length, message] = unbound(row)[..] else {
            unreachable!("a fault has five parts");
        };
        Fault {
            path: path.to_string(),
            line: line.parse().unwrap_or(0),
            column: column.parse().unwrap_or(0),
            length: length.parse().unwrap_or(0),
            message: message.to_string(),
        }
    }
}

impl Host {
    pub fn holding(path: &Path, source: &str) -> Host {
        Host {
            open: Some((path.to_path_buf(), source.to_string())),
            ..Host::default()
        }
    }

    /// What `canonc` answers on the program at `path`, as `goal` asks it
    /// (`canonc/src/program/program-line.can`).
    pub fn told(&mut self, goal: &str, path: &Path) -> String {
        let line = sheets([goal, &path.to_string_lossy()]);
        score::conducted("program", vec![line], &mut |call, words| {
            self.asked(call, words)
        })
    }

    /// What is wrong in the program at `path`: `part` for an open file, which
    /// may be a part of one, `meaning` for all but the layout.
    pub fn faults(&mut self, goal: &str, path: &Path) -> Vec<Fault> {
        let rows = self.told(goal, path);
        if rows == score::STOPPED {
            let message = "the compiler stopped on this program".to_string();
            return vec![Fault {
                message,
                ..Fault::default()
            }];
        }
        unbound(&rows).into_iter().map(Fault::of).collect()
    }

    /// What `call` answers, handed `words`: `""` for what no host does.
    pub fn asked(&mut self, call: &str, words: &[&str]) -> String {
        let answer = match (call, words) {
            ("root", [path]) => {
                let root = install::find_project_root(Path::new(path));
                Ok(root.map_or(path.to_string(), |root| shown(&root)))
            }
            ("around", [path, scope]) => return or_fault(self.around(path, *scope == "all")),
            ("shelved", files) => return self.shelved(files),
            ("aboard", own) => Ok(aboard(own)),
            ("recall", [owner, files]) => Ok(recalled(&format!("{owner}{files}"))),
            ("retain", ["loaded", pages]) => Ok(retained(pages)),
            ("wits", [root]) => return or_fault(wits(root)),
            ("components", [root]) => return or_fault(components(root)),
            ("make", [entry, worlds, wit, parts @ ..]) => {
                let made = bytes(parts).map(|bytes| Built {
                    worlds: worlds.to_string(),
                    bytes,
                    wit: wit.to_string(),
                });
                made.map(|made| drop(self.built.insert(entry.to_string(), made)))
                    .map(|()| String::new())
            }
            ("warn", [text]) => {
                self.said.push(text.to_string());
                Ok("+".to_string())
            }
            _ => Ok(String::new()),
        };
        answer.unwrap_or_else(|fault| fault)
    }

    fn read(&self, path: &Path) -> Result<String, String> {
        match &self.open {
            Some((open, text)) if open == path => Ok(text.clone()),
            _ => fs::read_to_string(path)
                .map_err(|e| format!("could not read `{}`: {e}", path.display())),
        }
    }

    /// The files that the program at `path` may name: its entries, that file
    /// or those at the top of that folder, their tests left out unless `all`
    /// are asked, and what there is around them.
    fn around(&self, path: &str, all: bool) -> Result<Vec<String>, String> {
        let at = Path::new(path);
        let is_open = self.open.as_ref().is_some_and(|(open, _)| open == at);
        let at = match at.canonicalize() {
            _ if is_open => at.to_path_buf(),
            Ok(at) => at,
            Err(e) => return Err(format!("could not resolve `{path}`: {e}")),
        };
        let is_folder = at.is_dir();
        let dir = match is_folder {
            true => &at,
            false => at.parent().unwrap_or(Path::new("")),
        };
        let mut entries = vec![at.clone()];
        if is_folder {
            entries = below(dir);
            entries.retain(|file| {
                let is_read = file.is_file() && file.extension().is_some_and(|e| e == "can");
                is_read && (all || !file.to_string_lossy().ends_with("_test.can"))
            });
        }
        let project = install::find_project_root(dir);
        let src = project.as_ref().map(|root| root.join("src"));
        let src = src.filter(|src| dir.starts_with(src));
        let home = src.as_deref().unwrap_or(dir);
        let bindgen = project.as_ref().map(|root| root.join("bindgen"));
        let view = crate::deps::dir(dir)?.and_then(|view| view.canonicalize().ok());
        let owner = project.as_deref().unwrap_or(dir).file_name();
        let owner = owner.unwrap_or_default().to_string_lossy();
        let under = dir.strip_prefix(home).into_iter().flatten();
        let under: String = under.map(|folder| shown(Path::new(folder)) + "/").collect();
        let named = |path: &Option<PathBuf>| path.as_deref().map_or(String::new(), shown);
        let loose = if src.is_none() { "loose" } else { "" };
        let [bound, seen] = [&bindgen, &view].map(named);
        let facts = [loose, &owner, &shown(home), &under, &bound, &seen].map(str::to_string);
        let names = entries.iter().filter_map(|file| file.file_name());
        let names = names.map(|name| name.to_string_lossy().into_owned());
        let facts: Vec<String> = facts.into_iter().chain(names).collect();
        let texts = entries.iter().map(|file| self.read(file));
        let texts = texts.collect::<Result<Vec<String>, String>>()?;
        let tree = |root: &Option<PathBuf>| {
            let mut out = String::new();
            root.iter().for_each(|root| listed(root, "", &mut out));
            out
        };
        let package = if is_folder { &*owner } else { "" };
        Ok(vec![
            bound_up(&facts),
            bound_up(&texts),
            tree(&src),
            tree(&bindgen),
            tree(&view),
            named(&project),
            thread::available_parallelism()
                .map_or(1, |n| n.get())
                .to_string(),
            if is_folder { "library" } else { "" }.to_string(),
            package.to_string(),
        ])
    }

    /// What `files` name, each a folder and a path in it: where each is, the
    /// file of the prelude it is and what stops it from being read; then their
    /// texts.
    fn shelved(&self, files: &[&str]) -> String {
        let (mut heads, mut texts) = (String::new(), String::new());
        for file in files {
            let [folder, place] = unbound(file)[..] else {
                continue;
            };
            let path: PathBuf = [folder].into_iter().chain(place.split('/')).collect();
            let path = path.canonicalize().unwrap_or(path);
            let read = self.read(&path);
            let fault = read.as_ref().err().cloned().unwrap_or_default();
            let twin = bundled_twin(&path);
            let (package, place) =
                twin.map_or(("", ""), |(package, file)| (package.name, file.path));
            heads += &sheets([&sheets([&shown(&path)[..], package, place, &fault])[..]]);
            texts += &sheets([&read.unwrap_or_default()[..]]);
        }
        sheets([&heads[..], &texts])
    }
}

/// `parts` in sheets behind an empty one, or what is wrong alone.
fn or_fault(parts: Result<Vec<String>, String>) -> String {
    match parts {
        Ok(parts) => sheets([""]) + &bound_up(&parts),
        Err(fault) => sheets([&fault[..]]),
    }
}

fn bound_up(texts: &[String]) -> String {
    sheets(texts.iter().map(String::as_str))
}

fn shown(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// What the folder `dir` holds, sorted.
fn below(dir: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut paths: Vec<_> = entries.map(|entry| entry.path()).collect();
    paths.sort();
    paths
}

/// The path from `root` of every file under it that may declare a name, below
/// the folder `under`: a folder's files, then its folders from the last.
fn listed(root: &Path, under: &str, out: &mut String) {
    let place = |path: &Path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        format!("{under}{name}")
    };
    let entries = below(&root.join(under));
    let (folders, files): (Vec<_>, Vec<_>) = entries.into_iter().partition(|path| path.is_dir());
    let is_read = |path: &&PathBuf| path.extension().is_some_and(|e| e == "can" || e == "md");
    for file in files.iter().filter(is_read) {
        *out += &sheets([&place(file)[..]]);
    }
    for folder in folders.iter().rev() {
        listed(root, &(place(folder) + "/"), out);
    }
}

/// The files of the prelude but those that `own` stand for: their texts, what
/// a load says of each and what they declare; every name the prelude has, and
/// the packages there are.
fn aboard(own: &[&str]) -> String {
    let is_kept = |file: &&BundledFile| !own.contains(&file.path);
    let [mut texts, mut rows, mut trees] = [const { String::new() }; 3];
    for file in prelude::files().iter().filter(is_kept) {
        texts += &sheets([PRELUDE, file.path, file.written]);
        let berth = format!("{PRELUDE}:{}", file.path);
        rows += &sheets([&sheets([&berth[..], "", "", "", "c", ""])[..]]);
        let told = prelude::told(file);
        trees += &sheets([&told.laws[..], told.tree()]);
    }
    let names = prelude_names().collect::<Vec<_>>().join("\n");
    sheets([&texts, &rows, &trees, &names, CANON_PACKAGES])
}

/// What was said of each file of the last package read, by its rank, and the
/// files it was read among: the tests of a package are programs over the same.
static READ: Mutex<(String, BTreeMap<String, String>)> =
    Mutex::new((String::new(), BTreeMap::new()));

/// The ranks of the files of `package` that were read, and what was said of
/// each.
fn recalled(package: &str) -> String {
    let mut read = READ.lock().unwrap();
    if read.0 != package {
        *read = (package.to_string(), BTreeMap::new());
    }
    let ranks: Vec<&str> = read.1.keys().map(String::as_str).collect();
    let pages = sheets(read.1.values().map(String::as_str));
    sheets([&ranks.join(" ")[..], &pages])
}

fn retained(pages: &str) -> String {
    let pages = unbound(pages);
    let pages = pages.as_chunks::<2>().0.iter();
    let pages = pages.map(|[rank, page]| (rank.to_string(), page.to_string()));
    READ.lock().unwrap().1.extend(pages);
    String::new()
}

/// The WIT that the bindings of the project at `root` import: each source
/// directly under its `wit/` and its dependencies', beside the vendored WASI.
fn wits(root: &str) -> Result<Vec<String>, String> {
    let mut texts: Vec<String> = wit::WASI.map(str::to_string).to_vec();
    if !root.is_empty() {
        for (_, source) in install::imports(Path::new(root))? {
            texts.extend(wit::read(&source)?);
        }
    }
    Ok(vec![bound_up(&texts)])
}

/// The components that the project at `root` and its dependencies ship: what
/// says their types, then where each is and its size.
fn components(root: &str) -> Result<Vec<String>, String> {
    let (mut sealed, mut rows) = (String::new(), String::new());
    if !root.is_empty() {
        for path in install::components(Path::new(root)) {
            let bytes = fs::read(&path);
            let bytes = bytes.map_err(|e| format!("could not read `{}`: {e}", path.display()))?;
            sealed += &sheets([&wit::sealed(&bytes)[..]]);
            let size = bytes.len().to_string();
            rows += &sheets([&sheets([&shown(&path)[..], &size])[..]]);
        }
    }
    Ok(vec![sealed, rows])
}

/// The bytes that `parts` write, a kind then a text each: some `hex`, or the
/// path of a `file`; or what is wrong.
fn bytes(parts: &[&str]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for [kind, text] in parts.as_chunks::<2>().0 {
        if *kind == "file" {
            out.extend(fs::read(text).map_err(|e| format!("could not read `{text}`: {e}"))?);
            continue;
        }
        let pairs = (0..text.len()).step_by(2);
        let pairs = pairs.map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok());
        let Some(bytes) = pairs.collect::<Option<Vec<u8>>>() else {
            return Err(match text.rsplit_once('!') {
                Some((_, why)) => why.to_string(),
                None => "trapped".to_string(),
            });
        };
        out.extend(bytes);
    }
    match out.is_empty() {
        true => Err("nothing".to_string()),
        false => Ok(out),
    }
}
