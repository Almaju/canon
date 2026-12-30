//! What `canonc` conducts (`canonc/src/score/`): it says which of its phases
//! to ask, and of what, and is handed the parts of the answers that it wants
//! to see, until it has nothing left to ask and says what to answer. What it does not see goes from
//! one question to the next without it. A phase written `+solved` keeps what it
//! answers.

use crate::codegen::canonc::{at_once, kept, said};
use crate::reading::{sheets, texts, unbound};

/// The answer to a phase that stopped.
const STOPPED: &str = "\0";

/// What the piece `name` answers, handed `slots`.
pub fn played(name: &str, mut slots: Vec<String>) -> String {
    let mut baton = format!("{name} opened");
    let mut shown = String::new();
    loop {
        let question = sheets([&baton[..]]) + &shown;
        let movement = said("score", question).unwrap_or_default();
        let movement = unbound(&movement);
        let [next, refs, jobs @ ..] = &movement[..] else {
            return STOPPED.to_string();
        };
        let answers = at_once(jobs, |job| {
            let job = unbound(job);
            let (phase, pieces) = job.split_first()?;
            let mut question = String::new();
            pieces
                .iter()
                .for_each(|piece| put(piece, &slots, &mut question));
            match phase.strip_prefix('+') {
                Some(phase) => kept(phase, question),
                None => said(phase, question),
            }
        });
        let answers = answers.into_iter();
        slots.extend(answers.map(|answer| answer.unwrap_or_else(|| STOPPED.to_string())));
        if next.is_empty() {
            let mut ending = String::new();
            put(refs, &slots, &mut ending);
            return ending;
        }
        shown = sheets(refs.lines().map(|at| part(&slots, at)));
        baton = next.to_string();
    }
}

/// Writes a piece of a question: a text (`=text`), a part of a slot (`#2.4`),
/// a piece as a sheet (`@#2.4`), or several one after the other (`(`).
fn put(piece: &str, slots: &[String], out: &mut String) {
    let Some((kind, rest)) = piece.split_at_checked(1) else {
        return;
    };
    match kind {
        "=" => *out += rest,
        "#" => *out += part(slots, rest),
        "@" => {
            let mut sheet = String::new();
            put(rest, slots, &mut sheet);
            *out += &sheets([&sheet[..]]);
        }
        _ => unbound(rest)
            .iter()
            .for_each(|piece| put(piece, slots, out)),
    }
}

/// The part `at` of `slots`: `2.4` is the fourth sheet of the second.
fn part<'a>(slots: &'a [String], at: &str) -> &'a str {
    let mut path = at.split('.').map(|nth| nth.parse().unwrap_or(0_usize));
    let nth = |nth: usize| nth.wrapping_sub(1);
    let slot = path.next().and_then(|slot| slots.get(nth(slot)));
    path.fold(slot.map_or("", |slot| slot), |text, sheet| {
        texts(text).nth(nth(sheet)).unwrap_or_default()
    })
}
