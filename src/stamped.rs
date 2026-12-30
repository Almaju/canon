//! The copies a program needs of what is written with letters, asked of
//! `canonc` (`canonc/src/stamped/`): it reads the files of the program packed
//! and gives them back as one, with a type under each letter and the names
//! several modules declare told apart, the copies on their own, and what was
//! wrong.

use crate::reading::{sheets, unbound};
use std::sync::Arc;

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

/// What `canonc` makes of a loaded program.
#[derive(Default)]
pub struct Stamped {
    /// What it was asked, a block for each file, and what it answers.
    pub program: String,
    pub answer: String,
    /// The program as it hands it from one phase to the next.
    pub roster: String,
    /// The text of what each example gives, where that has one, packed.
    pub shown: String,
    /// Where it starts: `r` for a `Run`, `h` for a server, `p` for a page.
    pub worlds: String,
    /// The file of each block, and where each item of its files comes from:
    /// the file, and the rank there.
    pub files: Vec<u32>,
    origins: Vec<(u32, usize)>,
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
    let stopped = "0 the compiler stopped on what this program writes with letters";
    let answer = answer.unwrap_or_else(|| sheets([stopped]));
    let parts = unbound(&answer);
    let part = |nth: usize| parts.get(nth).copied().unwrap_or_default();
    let counts = part(5).lines().map(|count| count.parse().unwrap_or(0));
    let each = blocks.iter().zip(counts);
    let origins = each.flat_map(|(block, count): (_, usize)| {
        let lines = block.lines.lines().chain(std::iter::repeat(""));
        (1..=count).zip(lines).map(|(nth, line)| {
            let rank = line.split_once(' ').and_then(|(rank, _)| rank.parse().ok());
            (block.file, rank.unwrap_or(nth))
        })
    });
    Stamped {
        program,
        roster: sheets([part(1), part(2)]),
        shown: part(3).to_string(),
        worlds: part(4).to_string(),
        files: blocks.iter().map(|block| block.file).collect(),
        origins: origins.collect(),
        answer,
    }
}

impl Stamped {
    /// Where the items marked `mark` of the files it is entered at come from:
    /// `x` for an example, `e` for an entry.
    pub fn own(&self, mark: char) -> Vec<(u32, usize)> {
        let lines = unbound(&self.roster).first().copied().unwrap_or_default();
        let lines = lines.lines().filter_map(|line| line.split_once(' '));
        let own = lines.filter(|(_, flags)| flags.starts_with(mark) && flags[2..].starts_with('w'));
        let nth = own.filter_map(|(nth, _)| nth.parse::<usize>().ok()?.checked_sub(1));
        nth.filter_map(|nth| self.origins.get(nth).copied())
            .collect()
    }

    /// `message` on the declaration `at`, for `canonc` to place.
    pub fn refusal(&self, at: (u32, usize), message: &str) -> String {
        let nth = self.files.iter().position(|file| *file == at.0);
        nth.map_or(String::new(), |nth| {
            format!("{} {} {message}", nth + 1, at.1)
        })
    }
}
