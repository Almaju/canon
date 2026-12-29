//! The files a program is made of, as `canonc` reads them: what each one
//! declares (`canonc/src/horizon/survey.can`), which ones the program loads
//! (`canonc/src/loaded/invoice.can`), and where a piece of one is written
//! (`canonc/src/horizon/locating.can`), asked only when there is a fault to
//! show.

use crate::ast::{Import, Item, Module, Origin};
use crate::checker::did_you_mean;
use crate::codegen::canonc::{at_once, kept, said};
use crate::error::{CanonError, Span, SOURCE};
use crate::loader::PRELUDE;
use crate::packed::{packed, packed_items, unpacked};
use crate::prelude;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};

/// A file by its package (`""` for the one being read), its path in it, its
/// id, its text, where it is and the interface it binds.
#[derive(Clone)]
pub struct Filed {
    pub origin: String,
    pub place: String,
    pub file: u32,
    pub text: Arc<str>,
    pub path: PathBuf,
    pub urn: Option<String>,
}

impl Filed {
    /// How `canonc` calls it.
    pub fn berth(&self) -> String {
        format!("{}:{}", self.origin, self.place)
    }
}

/// The files that those of the package `owner` see, the prelude's aside.
pub struct Shelf {
    pub owner: String,
    pub files: Vec<Filed>,
}

/// What `canonc` reads in a file.
#[derive(Clone)]
pub struct Read {
    pub module: Module,
    pub examples: HashMap<Origin, String>,
    /// The files that its laws lead to, for those that wait for a body.
    pub leads: String,
    /// The file as `canon check --fix` shortens it, `""` when it has nothing to.
    pub shorter: String,
}

/// `texts` as `canonc` reads them side by side.
pub fn sheets<'a>(texts: impl IntoIterator<Item = &'a str>) -> String {
    let sheet = |text: &str| format!("{}:{text}", text.len());
    texts.into_iter().map(sheet).collect()
}

/// The texts of `sheets`.
pub fn unbound(mut sheets: &str) -> Vec<&str> {
    let mut out = Vec::new();
    while let Some((len, rest)) = sheets.split_once(':') {
        let Some((sheet, rest)) = len.parse().ok().and_then(|len| rest.split_at_checked(len))
        else {
            break;
        };
        out.push(sheet);
        sheets = rest;
    }
    out
}

impl Shelf {
    /// The files, then the prelude's but those that `files` stand for.
    fn sources(&self) -> String {
        static PRELUDES: LazyLock<Vec<String>> = LazyLock::new(|| {
            let files = prelude::files().iter();
            files
                .map(|f| sheets([PRELUDE, f.path, f.written]))
                .collect()
        });
        let mut out = String::new();
        for file in &self.files {
            out += &sheets([&file.origin[..], &file.place, &file.text]);
        }
        let own: HashSet<&str> = { self.files.iter() }
            .filter(|file| file.origin == PRELUDE)
            .map(|file| &file.place[..])
            .collect();
        let kept = prelude::files().iter().zip(&*PRELUDES);
        kept.filter(|(file, _)| !own.contains(file.path))
            .for_each(|(_, sheets)| out += sheets);
        out
    }

    /// What each of `wanted` declares. A package fetched stays as it is: what
    /// is read of it is kept (`is_kept`).
    pub fn read(&self, wanted: &[&Filed], is_kept: bool) -> Vec<(u32, Result<Read, CanonError>)> {
        let sources: Arc<str> = self.sources().into();
        let shelf = sheets([&self.owner[..], &sources]);
        // The tests of a package are programs over the same files.
        let mut pages = match READ.lock().unwrap().take() {
            Some((of, pages)) if of == shelf => pages,
            _ => HashMap::new(),
        };
        let all = wanted;
        let is_unread = |file: &&&Filed| !pages.contains_key(&file.berth());
        let mut wanted: Vec<&Filed> = wanted.iter().filter(is_unread).copied().collect();
        wanted.sort_by_key(|file| std::cmp::Reverse(file.text.len()));
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        // To each thread as much to read.
        let count = wanted.len().div_ceil(32).min(threads);
        let parts = (0..count).map(|nth| wanted.iter().skip(nth).step_by(count).copied());
        let parts: Vec<Vec<&Filed>> = parts.map(Iterator::collect).collect();
        let ask = |some: &Vec<&Filed>| -> String {
            let berths: Vec<String> = some.iter().map(|file| file.berth()).collect();
            let question = sheets([&self.owner[..], &berths.join("\n")]) + &sources;
            let answer = match is_kept {
                true => kept("survey", question),
                false => said("survey", question),
            };
            answer.unwrap_or_default()
        };
        let answers = at_once(&parts, ask);
        for (part, answer) in parts.iter().zip(&answers) {
            let said = part.iter().zip(unbound(answer));
            pages.extend(said.map(|(file, page)| (file.berth(), page.to_string())));
        }
        let page = |file: &Filed| pages.get(&file.berth()).map_or("", |page| page);
        let each = all
            .iter()
            .map(|file| (file.file, self.page(file, page(file), &sources)));
        let mut read: Vec<(u32, Result<Read, CanonError>)> = each.collect();
        *READ.lock().unwrap() = Some((shelf, pages));
        // A word not known because the file that declares it does not read is
        // that file's fault.
        let faults: Vec<(&Filed, CanonError)> = { all.iter().zip(&read) }
            .filter_map(|(file, (_, read))| Some((*file, read.as_ref().err()?.clone())))
            .collect();
        for (_, told) in &mut read {
            let Err(CanonError::CheckError { message, .. }) = told else {
                continue;
            };
            let name = message.strip_suffix("` is not known here");
            let Some(name) = name.and_then(|name| name.strip_prefix('`')) else {
                continue;
            };
            let declares =
                |(file, _): &&(&Filed, CanonError)| declared(&file.text).any(|is| is == name);
            if let Some((_, fault)) = faults.iter().find(declares) {
                *told = Err(fault.clone());
            }
        }
        read
    }

    fn page(&self, file: &Filed, page: &str, sources: &Arc<str>) -> Result<Read, CanonError> {
        // What `canonc` says of a file is in the words of the source.
        let at = |span: Span| span.with_file(file.file | SOURCE);
        let [program, examples, ref more @ ..] = unbound(page)[..] else {
            return Err(CanonError::CheckError {
                message: "the reader stopped on this file".to_string(),
                span: at(Span::default()),
            });
        };
        if let Some(faults) = program.strip_prefix('!') {
            let fault = faults.lines().next().unwrap_or_default();
            let (place, message) = fault.split_once(' ').unwrap_or_default();
            // The names to compare it with are those that the prelude declares.
            let hint = message.strip_suffix("` is not known here");
            let hint = hint.filter(|_| file.origin != PRELUDE);
            let hint = hint.and_then(|name| name.strip_prefix('`'));
            let hint = hint.map(|name| did_you_mean(name, declared(&file.text)));
            return Err(CanonError::CheckError {
                message: message.to_string() + &hint.unwrap_or_default(),
                span: at(stretch(&file.text, place, 0)),
            });
        }
        let mut module = unpacked(program).of(file.file);
        let imports = crate::loader::imports_of(&file.text).into_iter();
        let imports = imports.map(|(name, path)| Import {
            name: crate::names::name(name),
            path: path.to_string(),
        });
        module.imports = imports.collect();
        let examples = unbound(examples);
        let texts = examples.as_chunks::<2>().0.iter();
        let texts: HashMap<&str, &str> = texts.map(|[is, text]| (*is, *text)).collect();
        let mut told = HashMap::new();
        if !texts.is_empty() {
            for item in &module.items {
                let statement = statement(item).unwrap_or_default();
                if let Some(text) = texts.get(&statement[..]) {
                    told.insert(item.at(), text.to_string());
                }
            }
        }
        let page = Kept {
            owner: self.owner.clone(),
            berth: file.berth(),
            sources: sources.clone(),
            text: file.text.clone(),
            items: Arc::new(module.items.clone()),
        };
        KEPT.lock().unwrap().insert(file.file, page);
        Ok(Read {
            module,
            examples: told,
            leads: more.first().copied().unwrap_or_default().to_string(),
            shorter: more.get(1).copied().unwrap_or_default().to_string(),
        })
    }
}

/// What starts a line at the margin, a name declared among others.
pub fn declared(text: &str) -> impl Iterator<Item = &str> {
    let names = text.lines().filter_map(|line| line.split_once(" = "));
    names.map(|(name, _)| name)
}

/// `item` as `canonc` writes it.
pub fn statement(item: &Item) -> Option<String> {
    let packed = packed_items(std::slice::from_ref(item))?;
    Some(packed[..packed.len() - 1].to_string())
}

/// A file read, for the places of its faults to be asked.
struct Kept {
    owner: String,
    berth: String,
    sources: Arc<str>,
    text: Arc<str>,
    items: Arc<Vec<Item>>,
}

/// What was said of each file of the last package read, by its berth.
static READ: Mutex<Option<(String, HashMap<String, String>)>> = Mutex::new(None);

static KEPT: LazyLock<Mutex<HashMap<u32, Kept>>> = LazyLock::new(Mutex::default);

/// The place that `at` gives in what `text` has at `from`, by its first
/// character and the one after its last.
pub fn stretch(text: &str, at: &str, from: usize) -> Span {
    let at = at.split_once(':').unwrap_or_default();
    let (Ok(start), Ok(end)) = (at.0.parse::<usize>(), at.1.parse::<usize>()) else {
        return Span::default();
    };
    let (start, end) = (from + start.saturating_sub(1), from + end.saturating_sub(1));
    let before = text.get(..start).unwrap_or_default();
    let line = before.matches('\n').count() as u32 + 1;
    let column = before
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .chars()
        .count() as u32
        + 1;
    Span::new(start, end, line, column)
}

/// What is wrong in a loaded program.
#[derive(Debug, Clone)]
pub struct Fault {
    /// The declaration written it is in, or comes from.
    pub at: Origin,
    /// Whether it is in a law.
    pub is_law: bool,
    pub message: String,
    /// The declaration as `canonc` was handed it, and the path of the fault
    /// in it (`2.1`).
    pub item: String,
    pub path: String,
}

impl Fault {
    /// What is wrong with the whole program.
    pub fn of_all(message: &str) -> Self {
        Fault {
            at: Origin::default(),
            is_law: false,
            message: message.to_string(),
            item: String::new(),
            path: String::new(),
        }
    }
}

/// `faults` where the sources have them, asked of `canonc` once for each
/// package.
pub fn located(faults: Vec<Fault>) -> Vec<CanonError> {
    let kept = KEPT.lock().unwrap();
    let mut asked: BTreeMap<&str, BTreeMap<u32, Vec<usize>>> = BTreeMap::new();
    for (n, fault) in faults.iter().enumerate() {
        if let Some(file) = kept.get(&fault.at.file) {
            let files = asked.entry(&file.owner).or_default();
            files.entry(fault.at.file).or_default().push(n);
        }
    }
    let mut spans: Vec<Span> = faults
        .iter()
        .map(|fault| Span::default().with_file(fault.at.file))
        .collect();
    for (owner, files) in asked {
        let each = files.iter().map(|(file, those)| {
            let file = &kept[file];
            let those = those.iter().map(|n| {
                let Fault { at, item, path, .. } = &faults[*n];
                let rubric = file.items.get(at.rank.wrapping_sub(1)).and_then(statement);
                sheets([&rubric.unwrap_or_default()[..], item, path])
            });
            let those: Vec<String> = those.collect();
            sheets(
                [&file.berth[..]]
                    .into_iter()
                    .chain(those.iter().map(String::as_str)),
            )
        });
        let each: Vec<String> = each.collect();
        let berths: Vec<&str> = files.keys().map(|file| &kept[file].berth[..]).collect();
        let sources = files.keys().next().map(|file| &kept[file].sources[..]);
        let manifesto = sheets([owner, &berths.join("\n")]) + sources.unwrap_or_default();
        let question = sheets([&sheets(each.iter().map(String::as_str))[..], &manifesto]);
        let answer = said("locating", question).unwrap_or_default();
        for ((file, those), places) in files.iter().zip(unbound(&answer)) {
            for (n, place) in those.iter().zip(places.lines()) {
                spans[*n] = stretch(&kept[file].text, place, 0).with_file(*file);
            }
        }
    }
    let errors = faults.into_iter().zip(spans);
    let errors = errors.map(|(Fault { message, .. }, span)| CanonError::CheckError {
        message: crate::shown::aloud(&crate::shown::shown(&message)),
        span,
    });
    errors.collect()
}

/// What a program loads.
pub struct Cargo {
    /// Its files, each behind those that it needs.
    pub loaded: Vec<String>,
    /// By file, the name and the path of each import it needs.
    pub needs: BTreeMap<String, Vec<(String, String)>>,
    /// The module of each file, and how the names that several files declare
    /// are spelled in it, for `canonc` to read back.
    pub homes: String,
    pub spellings: String,
    /// What the shapes of its types give, each beside the file of its type.
    pub made: Vec<(String, Module)>,
}

/// What a load refuses: a message, and the words it is about.
pub struct Refused(pub String, pub String);

impl Shelf {
    /// What the program entered at `entries` loads, with what declares the
    /// types `families`: `programs` is what each file declares, packed.
    pub fn cargo(
        &self,
        entries: &[String],
        families: &[&str],
        programs: &HashMap<String, String>,
    ) -> Result<Cargo, Refused> {
        static PRELUDES: LazyLock<Vec<(String, String)>> = LazyLock::new(|| {
            let files = prelude::files().iter();
            let files = files.map(|f| {
                let mut module = unpacked(prelude::told(f).tree());
                module.imports.clear();
                let tree = packed(&module).unwrap_or_default();
                (
                    format!("{PRELUDE}:{}", f.path),
                    sheets([PRELUDE, f.path, f.written, &tree]),
                )
            });
            files.collect()
        });
        let unread = { self.files.iter().map(Filed::berth) }
            .filter(|berth| !programs.contains_key(berth))
            .collect::<Vec<_>>()
            .join("\n");
        let entered = entries.join("\n");
        let mut brief = sheets([&self.owner[..], &entered, &families.join(" "), &unread]);
        let mut own = HashSet::new();
        for file in &self.files {
            let berth = file.berth();
            let program = programs.get(&berth).map_or(";", |text| &text[..]);
            brief += &sheets([&file.origin[..], &file.place, &file.text, program]);
            own.insert(berth);
        }
        for (berth, sheets) in &*PRELUDES {
            if !own.contains(berth) {
                brief += sheets;
            }
        }
        let said = said("loading", brief);
        let Some(said) = said else {
            let message = "the loader stopped on this program".to_string();
            return Err(Refused(message, String::new()));
        };
        if let Some((message, words)) = said.strip_prefix('!').and_then(|s| s.split_once('\u{1}')) {
            return Err(Refused(message.to_string(), words.to_string()));
        }
        let mut parts = said.splitn(4, '\u{1}');
        let mut part = || parts.next().unwrap_or_default();
        let homes = part();
        let mut needs: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        for line in part().lines() {
            let Some((berth, import)) = line.split_once(' ') else {
                continue;
            };
            let Some((name, path)) = import.split_once(" from ") else {
                continue;
            };
            let needs = needs.entry(berth.to_string()).or_default();
            needs.push((name.to_string(), path.to_string()));
        }
        let spellings = part().to_string();
        let made = unbound(part());
        let made = made.as_chunks::<2>().0.iter();
        let made = made
            .map(|[berth, items]| (berth.to_string(), unpacked(items)))
            .collect();
        let loaded = homes.lines().filter_map(|line| line.split(' ').next());
        Ok(Cargo {
            loaded: loaded.map(str::to_string).collect(),
            needs,
            homes: homes.to_string(),
            spellings,
            made,
        })
    }
}
