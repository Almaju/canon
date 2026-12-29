//! What the files of the prelude declare, kept ready in `src/prelude.txt`:
//! the path of each, the key of its text, its declarations packed and, where
//! its laws ask for bodies, those with the bodies found. An edited prelude is
//! ahead of that file, and read again through `canonc` until
//! `just update-fixtures` writes it.

use crate::ast::Module;
use crate::codegen::canonc::kept;
use crate::laws;
use crate::loader::{bundled_file_id, bundled_package, BundledFile, PRELUDE};
use crate::packed::{packed, unpacked};
use crate::reading::{sheets, unbound, Filed, Shelf};
use crate::spans::numbered;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::LazyLock;

/// What a file of the prelude declares, packed.
#[derive(Debug, PartialEq)]
pub struct Told {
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
        let ready = ready.as_chunks::<4>().0;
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
        let told = ready.iter().map(|[path, _, laws, found]| {
            let found = (!found.is_empty()).then(|| found.to_string());
            let laws = laws.to_string();
            (*path, Told { laws, found })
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
        sheets([file.path, &key, &told.laws, &found])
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
    let modules = shelf.read(&shelf.files.iter().collect::<Vec<_>>(), true);
    let modules: Vec<Module> = { modules.into_iter() }
        .map(|(_, read)| match read {
            Ok(read) => read.module,
            Err(error) => panic!("the prelude: {error}"),
        })
        .collect();
    let types = types(modules.iter());
    let questions: Vec<Option<String>> = { modules.iter() }
        .map(|module| laws::question(module, &|name| types.get(name).cloned()))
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
    let packed = |module: &Module| packed(module).expect("a source packs");
    let told = modules.iter().enumerate().map(|(nth, module)| Told {
        laws: packed(module),
        found: answers.get(&nth).map(|answer| {
            let answer = answer.as_ref().expect("the solver answers");
            let answered = laws::answered(module, answer);
            match answered.refusal {
                None => packed(&answered.module),
                Some(error) => panic!("the prelude: {error}"),
            }
        }),
    });
    told.collect()
}

/// The files of `modules` by the types they declare; the bindings speak of
/// the host.
fn types<'a>(modules: impl Iterator<Item = &'a Module>) -> HashMap<String, Rc<Module>> {
    let written = files().iter().zip(modules);
    let written = written.filter(|(file, _)| !file.path.contains('@'));
    laws::by_type(written.map(|(_, module)| Rc::new(module.clone())))
}

/// The file of the prelude that says what the type `name` is.
pub fn telling(name: &str) -> Option<Rc<Module>> {
    thread_local! {
        static TYPES: HashMap<String, Rc<Module>> = {
            let modules = files().iter().map(|file| numbered(unpacked(&told(file).laws), 0));
            types(modules.collect::<Vec<_>>().iter())
        };
    }
    TYPES.with(|types| types.get(name).cloned())
}
