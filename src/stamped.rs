//! The copies a program needs of what is written with letters, asked of
//! `canonc` (`canonc/src/stamped/`): it reads the files of the program packed
//! and gives them back as one, with a type under each letter and the names
//! several modules declare told apart, the copies on their own, and what was
//! wrong.

use crate::reading::{sheets, unbound, Fault, Origin};
use std::collections::HashSet;
use std::sync::Arc;

/// Spelled in every message on a condition that a type does not meet: what
/// the checker says of the copy is a consequence.
pub const UNSATISFIED: &str = "satisfy";

/// What a file of a program declares, for `canonc` to read.
pub struct Block {
    /// The file, as `canonc` calls it.
    pub berth: String,
    /// The interface that it binds, or `""`.
    pub urn: String,
    pub file: u32,
    /// Whether the program is entered here.
    pub is_own: bool,
    pub items: Arc<str>,
    /// Which declaration written each comes from, where laws found some, as
    /// `canonc` writes it (`canonc/src/solved/answer-lines.can`).
    pub lines: Arc<str>,
}

impl Block {
    /// Where each of its `count` items comes from.
    fn origins(&self, count: usize) -> impl Iterator<Item = Origin> + '_ {
        let lines = self.lines.lines().chain(std::iter::repeat(""));
        (1..=count).zip(lines).map(|(nth, line)| {
            let (rank, name) = line.split_once(' ').unwrap_or_default();
            Origin {
                file: self.file,
                rank: rank.parse().unwrap_or(nth),
                nth,
                is_law: name == LAW,
            }
        })
    }
}

/// What the line of a law is named.
pub const LAW: &str = "=";

/// What `canonc` makes of a loaded program.
#[derive(Default)]
pub struct Stamped {
    /// The program as it hands it from one phase to the next.
    pub roster: String,
    pub faults: Vec<Fault>,
    /// The text of what each example gives, where that has one, packed.
    pub shown: String,
    /// Where it starts: `r` for a `Run`, `h` for a server, `p` for a page.
    pub worlds: String,
    /// Where each item of its files comes from.
    origins: Vec<Origin>,
}

/// The program that `blocks` make, as `canonc` hands it from one phase to the
/// next: a copy of each passage and type written with letters for each use of
/// it ahead of its items, without what they repeat. `homes` and `spellings`
/// are those of its `Cargo`.
pub fn expand(blocks: &[Block], [homes, spellings]: [&str; 2]) -> Stamped {
    let each = blocks.iter().map(|block| {
        let library = crate::loader::is_library(block.file);
        let flags = [
            ["-", "c"][library as usize],
            ["-", "w"][block.is_own as usize],
        ]
        .concat();
        sheets([
            &block.berth[..],
            &flags,
            &block.urn,
            &block.lines,
            &block.items,
        ])
    });
    let each: Vec<String> = each.collect();
    let program = sheets(each.iter().map(String::as_str));
    let answer = crate::codegen::canonc::said("stamped", sheets([&program, homes, spellings]));
    let answer = answer.unwrap_or_default();
    let [faults, roster, items, shown, worlds, counts] = unbound(&answer)[..] else {
        let message = "the compiler stopped on what this program writes with letters";
        return Stamped {
            faults: vec![Fault::of_all(message)],
            ..Stamped::default()
        };
    };
    let counts = counts.lines().map(|count| count.parse().unwrap_or(0));
    let each = blocks.iter().zip(counts);
    let origins = each.flat_map(|(block, count)| block.origins(count));
    let mut stamped = Stamped {
        roster: sheets([roster, items]),
        faults: Vec::new(),
        shown: shown.to_string(),
        worlds: worlds.to_string(),
        origins: origins.collect(),
    };
    let mut seen = HashSet::new();
    let mut faults = stamped.placed(faults);
    faults.retain(|e| seen.insert((e.message.clone(), e.at, e.path.clone())));
    stamped.faults = faults;
    stamped
}

impl Stamped {
    fn origin(&self, nth: &str) -> Origin {
        let nth = nth.parse().unwrap_or(0_usize);
        let origin = self.origins.get(nth.wrapping_sub(1));
        origin.copied().unwrap_or_default()
    }

    /// The faults that `canonc` writes, each behind its place in the program.
    pub(crate) fn placed(&self, faults: &str) -> Vec<Fault> {
        let faults = faults.lines().filter_map(|line| line.split_once(' '));
        let fault = |(place, message): (&str, &str)| {
            let (nth, path) = place.split_once('.').unwrap_or((place, ""));
            Fault {
                at: self.origin(nth),
                message: message.to_string(),
                path: path.to_string(),
            }
        };
        faults.map(fault).collect()
    }

    /// Where the items marked `mark` of the files it is entered at come from:
    /// `x` for an example, `e` for an entry.
    pub fn own(&self, mark: char) -> Vec<Origin> {
        let lines = unbound(&self.roster).first().copied().unwrap_or_default();
        let lines = lines.lines().filter_map(|line| line.split_once(' '));
        let own = lines.filter(|(_, flags)| flags.starts_with(mark) && flags[2..].starts_with('w'));
        own.map(|(nth, _)| self.origin(nth)).collect()
    }
}
