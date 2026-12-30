//! What `canonc` makes of the files of a program (`canonc/src/stamped/`): one
//! program, with a type under each letter and the names several modules
//! declare told apart, the copies on their own, and what was wrong.

use crate::reading::{sheets, unbound};
use std::sync::Arc;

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
    /// The file of each block, with its text.
    pub files: Vec<(u32, Arc<str>)>,
    /// What the places of its faults are found from.
    pub traces: [String; 2],
}

impl Stamped {
    pub fn new(program: String, answer: String) -> Stamped {
        let stopped = "0 the compiler stopped on what this program writes with letters";
        let answer = match unbound(&answer)[..] {
            [] => sheets([stopped]),
            _ => answer,
        };
        let parts = unbound(&answer);
        let part = |nth: usize| parts.get(nth).copied().unwrap_or_default();
        Stamped {
            program,
            roster: sheets([part(1), part(2)]),
            shown: part(3).to_string(),
            worlds: part(4).to_string(),
            answer: answer.clone(),
            ..Stamped::default()
        }
    }

    /// Where each item of the files comes from: the file, and the rank there.
    fn origins(&self) -> Vec<(u32, usize)> {
        let counts = unbound(&self.answer).get(5).copied().unwrap_or_default();
        let counts = counts.lines().map(|count| count.parse().unwrap_or(0));
        let blocks = unbound(&self.program);
        let each = self.files.iter().zip(blocks).zip(counts);
        let origins = each.flat_map(|(((file, _), block), count): (_, usize)| {
            let lines = unbound(block).get(3).copied().unwrap_or_default();
            let lines = lines.lines().chain(std::iter::repeat(""));
            (1..=count).zip(lines).map(|(nth, line)| {
                let rank = line.split_once(' ').and_then(|(rank, _)| rank.parse().ok());
                (*file, rank.unwrap_or(nth))
            })
        });
        origins.collect()
    }

    /// Where the items marked `mark` of the files it is entered at come from:
    /// `x` for an example, `e` for an entry.
    pub fn own(&self, mark: char) -> Vec<(u32, usize)> {
        let origins = self.origins();
        let lines = unbound(&self.roster).first().copied().unwrap_or_default();
        let lines = lines.lines().filter_map(|line| line.split_once(' '));
        let own = lines.filter(|(_, flags)| flags.starts_with(mark) && flags[2..].starts_with('w'));
        let nth = own.filter_map(|(nth, _)| nth.parse::<usize>().ok()?.checked_sub(1));
        nth.filter_map(|nth| origins.get(nth).copied()).collect()
    }

    /// `message` on the declaration `at`, for `canonc` to place.
    pub fn refusal(&self, at: (u32, usize), message: &str) -> String {
        let nth = self.files.iter().position(|(file, _)| *file == at.0);
        nth.map_or(String::new(), |nth| {
            format!("{} {} {message}", nth + 1, at.1)
        })
    }
}
