//! The files a program is made of, as `canonc` reads them: what each one
//! declares (`canonc/src/horizon/survey.can`), which ones the program loads
//! (`canonc/src/loaded/invoice.can`), and where a piece of one is written
//! (`canonc/src/horizon/locating.can`), asked only when there is a fault to
//! show.

use crate::ast::{Ident, Import, Item, Module};
use crate::checker::did_you_mean;
use crate::codegen::canonc::{at_once, kept, said};
use crate::error::{CanonError, Span, SOURCE};
use crate::loader::PRELUDE;
use crate::packed::{packed, packed_expr, packed_type, unpacked};
use crate::prelude;
use crate::spans::{around, numbered, pieces};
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
    /// The text of each example, by its piece.
    pub examples: HashMap<u32, String>,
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
        let [program, examples, ref shorter @ ..] = unbound(page)[..] else {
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
        let mut module = numbered(unpacked(program), file.file);
        let imports = crate::loader::imports_of(&file.text).into_iter();
        let imports = imports.map(|(name, path)| Import {
            name: Ident {
                name: crate::names::name(name),
                span: at(Span::default()),
            },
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
                    told.insert(item.span().piece, text.to_string());
                }
            }
        }
        let page = Kept {
            owner: self.owner.clone(),
            berth: file.berth(),
            sources: sources.clone(),
            text: file.text.clone(),
            items: Arc::new(module.items.clone()),
            from: HashMap::new(),
        };
        KEPT.lock().unwrap().insert(file.file, page);
        Ok(Read {
            module,
            examples: told,
            shorter: shorter.concat(),
        })
    }
}

/// What starts a line at the margin, a name declared among others.
pub fn declared(text: &str) -> impl Iterator<Item = &str> {
    let names = text.lines().filter_map(|line| line.split_once(" = "));
    names.map(|(name, _)| name)
}

/// `item` as `canonc` writes it.
fn statement(item: &Item) -> Option<String> {
    let module = Module {
        imports: Vec::new(),
        items: vec![item.clone()],
        span: Span::default(),
        wit: None,
    };
    let packed = packed(&module)?;
    Some(packed[..packed.len() - 1].to_string())
}

/// `module`, what `file` declares with the bodies its laws ask for, each of
/// its pieces told apart and still known by the one it comes from.
pub fn found(module: Module, file: u32) -> Module {
    let all =
        |module: &Module| -> Vec<u32> { module.items.iter().cloned().flat_map(pieces).collect() };
    let from = all(&module);
    let module = numbered(module, file);
    if let Some(kept) = KEPT.lock().unwrap().get_mut(&file) {
        kept.from.extend(all(&module).into_iter().zip(from));
    }
    module
}

/// A file read, for the places of its pieces to be asked.
struct Kept {
    owner: String,
    berth: String,
    sources: Arc<str>,
    text: Arc<str>,
    items: Arc<Vec<Item>>,
    /// The piece written that each piece found comes from.
    from: HashMap<u32, u32>,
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

impl Kept {
    fn origin(&self, piece: u32) -> u32 {
        self.from.get(&piece).copied().unwrap_or(piece)
    }
}

/// The piece written that `span` tells, or that what it tells comes from.
pub fn origin(span: &Span) -> u32 {
    let kept = KEPT.lock().unwrap();
    kept.get(&span.file)
        .map_or(span.piece, |file| file.origin(span.piece))
}

/// Where the piece that `span` tells is written.
pub fn located(span: Span) -> Span {
    let kept = KEPT.lock().unwrap();
    let Some(file) = kept.get(&span.file).filter(|_| span.line == 0) else {
        return span;
    };
    let piece = file.origin(span.piece);
    let mut items = file.items.iter();
    let Some((item, nominees)) = items.find_map(|item| Some((item, within(item, piece)?))) else {
        return span;
    };
    let nominees = sheets(nominees.iter().map(String::as_str));
    let rubric = statement(item).unwrap_or_default();
    let manifesto = sheets([&file.owner[..], &file.berth]) + &file.sources;
    let question = sheets([&file.berth[..], &rubric, &nominees, &manifesto]);
    let place = said("locating", question).unwrap_or_default();
    let found = stretch(&file.text, &place, 0);
    Span {
        file: span.file,
        piece: span.piece,
        ..found
    }
}

/// The pieces of `item` around the one numbered `piece`, from it outwards.
fn within(item: &Item, piece: u32) -> Option<Vec<String>> {
    if !pieces(item.clone()).contains(&piece) {
        return None;
    }
    let (exprs, types) = around(item, piece);
    let exprs = exprs.iter().filter_map(packed_expr);
    Some(exprs.chain(types.iter().filter_map(packed_type)).collect())
}

/// What a program loads.
pub struct Cargo {
    /// Its files, each behind those that it needs.
    pub loaded: Vec<String>,
    /// By file, the name and the path of each import it needs.
    pub needs: BTreeMap<String, Vec<(String, String)>>,
    /// By file, the spelling of each name that several files declare.
    pub spellings: HashMap<String, HashMap<String, String>>,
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
        let mut lines = || parts.next().unwrap_or_default().lines();
        // Each with its module, for whose files a name means the same.
        let homes: Vec<(&str, &str)> = lines().filter_map(|line| line.split_once(' ')).collect();
        let mut needs: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        for line in lines() {
            let Some((berth, import)) = line.split_once(' ') else {
                continue;
            };
            let Some((name, path)) = import.split_once(" from ") else {
                continue;
            };
            let needs = needs.entry(berth.to_string()).or_default();
            needs.push((name.to_string(), path.to_string()));
        }
        let mut meant: HashMap<&str, HashMap<String, String>> = HashMap::new();
        for line in lines() {
            if let [of, name, spelling] = line.split(' ').collect::<Vec<_>>()[..] {
                let names = meant.entry(of).or_default();
                names.insert(name.to_string(), spelling.to_string());
            }
        }
        // But for those that a file imports.
        let spellings = homes.iter().map(|(berth, home)| {
            let of = |of: &str| meant.get(of).cloned().unwrap_or_default();
            let mut names = of(&format!("*{home}"));
            names.extend(of(berth));
            (berth.to_string(), names)
        });
        let spellings = spellings.collect();
        let made = unbound(parts.next().unwrap_or_default());
        let made = made.as_chunks::<2>().0.iter();
        let made = made
            .map(|[berth, items]| (berth.to_string(), unpacked(items)))
            .collect();
        let loaded = homes.iter().map(|(berth, _)| berth.to_string()).collect();
        Ok(Cargo {
            loaded,
            needs,
            spellings,
            made,
        })
    }
}
