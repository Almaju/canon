//! What the files of the prelude declare, kept ready in `src/prelude.txt`:
//! the path of each, the key of its text, the names and the declarations it
//! has, packed and, where
//! its laws ask for bodies, those with the bodies found. An edited prelude is
//! ahead of that file, and read again through `canonc` until
//! `just update-fixtures` writes it.

use crate::codegen::canonc::{kept, said};
use crate::laws;
use crate::loader::{bundled_file_id, bundled_package, BundledFile, PRELUDE};
use crate::reading::{sheets, unbound, Filed, Read, Shelf};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::LazyLock;

/// What a file of the prelude declares, packed.
#[derive(Debug, PartialEq)]
pub struct Told {
    /// What the compiler calls the types it gives or defines.
    pub names: String,
    /// As it is written.
    pub laws: String,
    /// With the bodies its laws ask for, where they do.
    pub found: Option<String>,
}

impl Told {
    pub fn tree(&self) -> &str {
        self.found.as_ref().unwrap_or(&self.laws)
    }
}

pub fn files() -> &'static [BundledFile] {
    bundled_package(PRELUDE).map_or(&[], |package| package.files)
}

/// What `file` declares.
pub fn told(file: &BundledFile) -> &'static Told {
    static TOLD: LazyLock<HashMap<&str, Told>> = LazyLock::new(|| {
        let ready = unbound(include_str!("prelude.txt"));
        let ready = ready.as_chunks::<5>().0;
        let is_fresh = |file: &BundledFile| {
            let key = laws::key(file.written);
            ready
                .iter()
                .any(|[path, of, ..]| *path == file.path && *of == key)
        };
        if !files().iter().all(is_fresh) {
            let paths = files().iter().map(|file| file.path);
            return paths.zip(read()).collect();
        }
        let told = ready.iter().map(|[path, _, names, laws, found]| {
            let found = (!found.is_empty()).then(|| found.to_string());
            let laws = laws.to_string();
            (
                *path,
                Told {
                    names: names.to_string(),
                    laws,
                    found,
                },
            )
        });
        told.collect()
    });
    &TOLD[file.path]
}

/// What `src/prelude.txt` has to hold.
pub fn text() -> String {
    let each = files().iter().zip(read()).map(|(file, told)| {
        let key = laws::key(file.written);
        let found = told.found.unwrap_or_default();
        sheets([file.path, &key, &told.names, &told.laws, &found])
    });
    each.collect()
}

/// What each file declares, asked of `canonc`.
fn read() -> Vec<Told> {
    let filed = files().iter().map(|file| Filed {
        origin: PRELUDE.to_string(),
        place: file.path.to_string(),
        file: bundled_file_id(file),
        text: file.written.into(),
        path: file.abs_path.into(),
        urn: None,
    });
    let shelf = Shelf {
        owner: PRELUDE.to_string(),
        files: filed.collect(),
    };
    let read = shelf.read(&shelf.files.iter().collect::<Vec<_>>(), true);
    let read: Vec<Read> = { read.into_iter() }
        .map(|(_, read)| read.unwrap_or_else(|error| panic!("the prelude: {error}")))
        .collect();
    let near = |berth: &str| {
        let nth = shelf.files.iter().position(|file| file.berth() == berth)?;
        Some(read[nth].items.to_string())
    };
    let questions: Vec<Option<String>> = { read.iter() }
        .map(|read| laws::question(&read.leads, &near))
        .collect();
    let next = AtomicUsize::new(0);
    let solve = || {
        let mut out = Vec::new();
        loop {
            let nth = next.fetch_add(1, Relaxed);
            match questions.get(nth) {
                Some(Some(question)) => out.push((nth, kept("solved", question.clone()))),
                Some(None) => {}
                None => return out,
            }
        }
    };
    let answers: HashMap<usize, Option<String>> = std::thread::scope(|scope| {
        let runs: Vec<_> = (0..3).map(|_| scope.spawn(solve)).collect();
        runs.into_iter()
            .flat_map(|run| run.join().unwrap())
            .collect()
    });
    let found = answers.iter().map(|(nth, answer)| {
        let answer = answer.as_ref().expect("the solver answers");
        match unbound(answer)[..] {
            ["", _, found, _] => (*nth, found.to_string()),
            [refusal, ..] => panic!("the prelude: {refusal}"),
            [] => unreachable!(),
        }
    });
    let mut found: HashMap<usize, String> = found.collect();
    let laws = read.iter().map(|read| read.items.to_string()).enumerate();
    let mut told: Vec<Told> = { laws }
        .map(|(nth, laws)| Told {
            names: String::new(),
            laws,
            found: found.remove(&nth),
        })
        .collect();
    let titles = said("titles", sheets(told.iter().map(Told::tree)));
    for (told, names) in told.iter_mut().zip(unbound(&titles.expect("the titles"))) {
        let names: BTreeSet<&str> = names.split(' ').collect();
        told.names = names.into_iter().collect::<Vec<_>>().join(" ");
    }
    told
}

/// What the file that `canonc` calls `berth` declares as it is written,
/// packed.
pub fn declared(berth: &str) -> Option<String> {
    let (_, path) = berth.split_once(':')?;
    let file = files().iter().find(|file| file.path == path)?;
    Some(told(file).laws.clone())
}
