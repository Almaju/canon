//! What `canonc` conducts (`canonc/src/score/`): it says which of its phases
//! to ask, and of what, and is handed the parts of the answers that it wants
//! to see, until it has nothing left to ask and says what to answer. What it does not see goes from
//! one question to the next without it. A phase written `+solved` keeps what it
//! answers.

use crate::codegen::canonc::{at_once, kept, said};
use crate::reading::{sheets, texts, unbound};

/// The answer to a phase that stopped.
pub(crate) const STOPPED: &str = "\0";

/// What the piece `name` answers, handed `slots`.
pub fn played(name: &str, slots: Vec<String>) -> String {
    conducted(name, slots, &mut |_, _| String::new())
}

/// The same, for a piece that asks things of the machine, a phase written
/// `!name`, or another piece, written `*name`.
pub fn conducted(
    name: &str,
    mut slots: Vec<String>,
    machine: &mut dyn FnMut(&str, &[&str]) -> String,
) -> String {
    let mut baton = format!("{name} opened");
    let mut shown = String::new();
    loop {
        let question = sheets([&baton[..]]) + &shown;
        let movement = said("score", question).unwrap_or_default();
        let movement = unbound(&movement);
        let [next, refs, jobs @ ..] = &movement[..] else {
            return STOPPED.to_string();
        };
        let asked = |slots: &[String], job: &str| {
            let job = unbound(job);
            let (phase, pieces) = job.split_first()?;
            let mut question = String::new();
            pieces
                .iter()
                .for_each(|piece| put(piece, slots, &mut question));
            Some((phase.to_string(), question))
        };
        // Jobs of one phase are done at once; the rest in its turn, where it
        // may see what those before it answered.
        let phase = |job: &str| {
            unbound(job)
                .first()
                .copied()
                .unwrap_or_default()
                .to_string()
        };
        let is_told = |job: &str| phase(job).starts_with(['!', '*']);
        for some in jobs.chunk_by(|one, other| !is_told(one) && phase(one) == phase(other)) {
            let answers = match is_told(some[0]) {
                true => {
                    let (call, words) = asked(&slots, some[0]).unwrap_or_default();
                    let words = unbound(&words);
                    vec![match call.strip_prefix('*') {
                        Some(name) => {
                            let slots = words.iter().map(|slot| slot.to_string());
                            conducted(name, slots.collect(), machine)
                        }
                        None => machine(&call[1..], &words),
                    }]
                }
                false => at_once(some, |job| {
                    let (phase, question) = asked(&slots, job)?;
                    match phase.strip_prefix('+') {
                        Some(phase) => kept(phase, question),
                        None => said(&phase, question),
                    }
                })
                .into_iter()
                .map(|answer| answer.unwrap_or_else(|| STOPPED.to_string()))
                .collect(),
            };
            // What a piece does not say, the one that asked cannot go without.
            if phase(some[0]).starts_with('*') && answers[0] == STOPPED {
                return STOPPED.to_string();
            }
            slots.extend(answers);
        }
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
/// how long that is (`~2.4`), a piece as a sheet (`@#2.4`), or several one
/// after the other (`(`).
fn put(piece: &str, slots: &[String], out: &mut String) {
    let Some((kind, rest)) = piece.split_at_checked(1) else {
        return;
    };
    match kind {
        "=" => *out += rest,
        "#" => *out += part(slots, rest),
        "~" => *out += &part(slots, rest).len().to_string(),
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
