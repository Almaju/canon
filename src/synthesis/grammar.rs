//! Read a string by the shape of its text. A law gives the texts that a
//! constructor accepts, as a regular expression that may mention other
//! constructors and itself. Reading goes on as long as what was read can
//! still become such a text, and succeeds if it is one. The states of the
//! reader are what remains to be read. They are derived by removing one
//! byte at a time, and each must be decided by the next byte alone.
//! What is told to be kept is, and the result is the list of what was kept.
//! The state that stops knows which bytes it would have read, so a failure
//! can be left to it: `Said::Expected`.
use super::finite;
use crate::ast::{Expr, Item};
use crate::made::{hole, int, make, named, of, passage, phrase, raw, text, ty, var};
use std::collections::{BTreeMap, BTreeSet};

type Bytes = BTreeSet<u8>;

#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Any(Bytes),
    Call(String),
    // Read by another constructor, and kept.
    Keep(String),
    Choice(Vec<Text>),
    Maybe(Text),
    Star(Text),
}
pub type Text = Vec<Piece>;

/// One byte of `all`.
pub fn any(all: impl IntoIterator<Item = u8>) -> Piece {
    Piece::Any(all.into_iter().collect())
}

/// These bytes, one after the other.
pub fn fixed(all: &[u8]) -> Text {
    all.iter().map(|b| any([*b])).collect()
}

/// One of `all`. Alternative bytes are one set.
pub fn either(mut all: Vec<Text>) -> Text {
    if all.len() == 1 {
        return all.remove(0);
    }
    let mut set = Bytes::new();
    for text in &all {
        let [Piece::Any(more)] = &text[..] else {
            return vec![Piece::Choice(all)];
        };
        set.extend(more);
    }
    vec![Piece::Any(set)]
}

#[derive(Clone, Debug, PartialEq)]
enum Move {
    Read,
    Call(String),
    Keep(String),
}

/// What the next byte leads to, and whether stopping here is a success.
type Moves = (Vec<(Bytes, Move, Text)>, bool);

/// What a failure says: what was expected and where, or a fixed text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Said {
    Expected,
    Fixed(&'static str),
}

/// What reads the texts of a shape: `name`, a `ParseStep`, or an `Int` if it
/// cannot fail.
#[derive(Clone, Debug)]
pub struct Rule {
    pub name: String,
    pub way: Way,
    pub text: Text,
    /// Messages where the string ends and on an unexpected byte.
    pub fail: Option<(Said, Said)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Way {
    /// From an `Int` on, or back from a `Position`.
    Ahead,
    Back,
    /// The whole string, and what to do with what is kept of it.
    Whole(Option<Kept>),
}

/// A result that lists what was kept. An entry of several fields is filled
/// by as many pieces in turn.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub error: String,
    pub entry: String,
    pub fields: Vec<String>,
}

impl Rule {
    // The type of the cursor, or none if the whole string is read.
    fn cursor(&self) -> Option<&'static str> {
        match self.way {
            Way::Ahead => Some("Int"),
            Way::Back => Some("Position"),
            Way::Whole(_) => None,
        }
    }

    fn keep(&self) -> Option<&Kept> {
        match &self.way {
            Way::Whole(keep) => keep.as_ref(),
            _ => None,
        }
    }
}

fn then(text: &[Piece], rest: &[Piece]) -> Text {
    [text, rest].concat()
}

// Where the last item was read first.
fn reversed(text: &[Piece]) -> Text {
    let item = |item: &Piece| match item {
        Piece::Choice(all) => Piece::Choice(all.iter().map(|t| reversed(t)).collect()),
        Piece::Maybe(t) => Piece::Maybe(reversed(t)),
        Piece::Star(t) => Piece::Star(reversed(t)),
        item => item.clone(),
    };
    text.iter().rev().map(item).collect()
}

/// What is known of each constructor, computed to a fixpoint.
#[derive(Clone, Default, PartialEq)]
struct Facts {
    // Bytes a text may start with, whether it may be empty, whether
    // there is any, and bytes that may continue a complete one.
    first: Bytes,
    empty: bool,
    some: bool,
    more: Bytes,
    // Constructors called before any byte is read.
    starts: BTreeSet<String>,
}

struct Grammar {
    rules: BTreeMap<String, Rule>,
    facts: BTreeMap<String, Facts>,
    // Bytes that would have been read on wherever a reader stops.
    tails: BTreeMap<String, Bytes>,
}

pub fn derive(all: Vec<Rule>) -> Result<Vec<Item>, String> {
    let mut rules = BTreeMap::new();
    for mut rule in all {
        let name = rule.name.clone();
        if rule.way == Way::Back {
            rule.text = reversed(&rule.text);
        }
        if rule.keep().is_none() && holds(&rule.text, &|p| matches!(p, Piece::Keep(_))) {
            return Err(format!("{name}: nothing says what to do with what is kept"));
        }
        if rules.insert(name.clone(), rule).is_some() {
            return Err(format!("{name}: two texts for one result"));
        }
    }
    let mut grammar = Grammar {
        facts: (rules.keys().map(|n| (n.clone(), Facts::default()))).collect(),
        tails: (rules.keys().map(|n| (n.clone(), (0..=255).collect()))).collect(),
        rules,
    };
    grammar.settle()?;
    grammar.stops()?;
    let mut out = Vec::new();
    for (name, rule) in &grammar.rules {
        let reader = Reader {
            grammar: &grammar,
            name,
            rule,
            states: vec![],
            here: var(rule.cursor().unwrap_or("Int")),
        };
        out.extend(reader.emit().map_err(|e| format!("{name}: {e}"))?);
    }
    Ok(out)
}

/// Whether `test` holds of a piece anywhere in `text`.
pub fn holds(text: &[Piece], test: &dyn Fn(&Piece) -> bool) -> bool {
    text.iter().any(|piece| {
        let inside = match piece {
            Piece::Any(_) | Piece::Call(_) | Piece::Keep(_) => false,
            Piece::Choice(all) => all.iter().any(|text| holds(text, test)),
            Piece::Maybe(text) | Piece::Star(text) => holds(text, test),
        };
        inside || test(piece)
    })
}

impl Grammar {
    fn known(&self, name: &str) -> Result<&Facts, String> {
        let missing = || format!("no text is given for {name}");
        self.facts.get(name).ok_or_else(missing)
    }

    fn settle(&mut self) -> Result<(), String> {
        loop {
            let mut next = BTreeMap::new();
            for (name, rule) in &self.rules {
                let facts = self.facts(&rule.text);
                next.insert(name.clone(), facts.map_err(|e| format!("{name}: {e}"))?);
            }
            if next == self.facts {
                break;
            }
            self.facts = next;
        }
        for (name, facts) in &self.facts {
            if facts.starts.contains(name) {
                return Err(format!(
                    "{name}: it would call itself before reading a byte"
                ));
            }
            if !facts.some {
                return Err(format!("{name}: no text is finite"));
            }
        }
        Ok(())
    }

    fn stops(&mut self) -> Result<(), String> {
        loop {
            let mut next = BTreeMap::new();
            for (name, rule) in &self.rules {
                let tail = self.tail(&rule.text);
                next.insert(name.clone(), tail.map_err(|e| format!("{name}: {e}"))?);
            }
            if next == self.tails {
                return Ok(());
            }
            self.tails = next;
        }
    }

    fn tail(&self, text: &[Piece]) -> Result<Bytes, String> {
        let mut out: Bytes = (0..=255).collect();
        let mut states = vec![(text.to_vec(), Bytes::new())];
        let mut at = 0;
        while at < states.len() {
            let (text, before) = states[at].clone();
            let (moves, stop) = match &text[..] {
                [Piece::Call(name) | Piece::Keep(name), rest @ ..] => (
                    vec![(Bytes::new(), Move::Call(name.clone()), rest.to_vec())],
                    false,
                ),
                text => self.moves(text)?,
            };
            if stop {
                let on = moves.iter().flat_map(|m| &m.0).chain(&before);
                let on = on.copied().collect::<Bytes>();
                out.retain(|b| on.contains(b));
            }
            for (_, step, rest) in moves {
                let before = match step {
                    Move::Read => Bytes::new(),
                    Move::Call(name) | Move::Keep(name) => {
                        self.tails.get(&name[..]).cloned().unwrap_or_default()
                    }
                };
                let state = (rest, before);
                if !states.contains(&state) {
                    states.push(state);
                }
            }
            at += 1;
        }
        Ok(out)
    }

    fn facts(&self, text: &[Piece]) -> Result<Facts, String> {
        let mut out = Facts {
            empty: true,
            some: true,
            ..Facts::default()
        };
        for item in text {
            let next = match item {
                Piece::Any(set) => Facts {
                    first: set.clone(),
                    some: true,
                    ..Facts::default()
                },
                Piece::Call(name) | Piece::Keep(name) => {
                    let mut facts = self.known(name)?.clone();
                    facts.starts.insert(name.clone());
                    facts
                }
                Piece::Choice(all) => {
                    let mut out = Facts::default();
                    for text in all {
                        let facts = self.facts(text)?;
                        out.first.extend(facts.first);
                        out.more.extend(facts.more);
                        out.starts.extend(facts.starts);
                        out.empty |= facts.empty;
                        out.some |= facts.some;
                    }
                    out
                }
                Piece::Maybe(text) | Piece::Star(text) => {
                    let mut facts = self.facts(text)?;
                    if facts.empty {
                        return Err("a repetition of nothing never ends".into());
                    }
                    facts.empty = true;
                    facts.some = true;
                    facts.more.extend(&facts.first);
                    facts
                }
            };
            if out.empty {
                out.first.extend(&next.first);
                out.starts.extend(next.starts);
            }
            if !next.empty {
                out.more.clear();
            }
            out.more.extend(next.more);
            out.empty &= next.empty;
            out.some &= next.some;
        }
        Ok(out)
    }

    fn moves(&self, text: &[Piece]) -> Result<Moves, String> {
        let Some((item, rest)) = text.split_first() else {
            return Ok((vec![], true));
        };
        let paths = match item {
            Piece::Any(set) => return Ok((vec![(set.clone(), Move::Read, rest.to_vec())], false)),
            Piece::Call(name) | Piece::Keep(name) => {
                let facts = self.known(name)?;
                let step = match item {
                    Piece::Keep(_) => Move::Keep(name.clone()),
                    _ => Move::Call(name.clone()),
                };
                let call = (facts.first.clone(), step, rest.to_vec());
                let (mut moves, mut stop) = (vec![call], false);
                if facts.empty {
                    let (more, end) = self.moves(rest)?;
                    moves.extend(more);
                    stop = end;
                }
                return Ok((moves, stop));
            }
            Piece::Choice(all) => all.iter().map(|t| then(t, rest)).collect(),
            Piece::Maybe(inner) => vec![then(inner, rest), rest.to_vec()],
            Piece::Star(inner) => vec![then(inner, text), rest.to_vec()],
        };
        let mut out: Moves = (vec![], false);
        for path in paths {
            let (moves, stop) = self.moves(&path)?;
            out.1 |= stop;
            for (set, step, rest) in moves {
                let same = out.0.iter_mut().find(|m| m.1 == step && m.2 == rest);
                match same {
                    Some(same) => same.0.extend(set),
                    None => out.0.push((set, step, rest)),
                }
            }
        }
        Ok(out)
    }
}

/// What remains to be read, how many fields of the next entry are known,
/// and whether the state starts by keeping what was just read.
#[derive(Clone, PartialEq)]
struct State {
    text: Text,
    filled: usize,
    keeping: bool,
    // Reached from a position, or from a call that may have failed.
    plain: bool,
    after: bool,
    // What the last reader would have read on, however it was reached.
    before: Bytes,
    // What it would have read itself, and whether it may be the end.
    wanted: (Vec<Bytes>, bool),
}

/// One constructor and a helper for each state it needs.
struct Reader<'a> {
    grammar: &'a Grammar,
    name: &'a str,
    rule: &'a Rule,
    states: Vec<State>,
    // The position a body starts from.
    here: Expr,
}

/// The list of what was kept, and the fields known of its next entry.
#[derive(Clone)]
struct Got {
    list: Expr,
    fields: Vec<Expr>,
}

impl Reader<'_> {
    fn emit(mut self) -> Result<Vec<Item>, String> {
        let rule = self.rule;
        let name = self.name;
        let mut out = Vec::new();
        let output = |name: &str| match rule.keep() {
            Some(keep) => of("Result", vec![ty(name), ty(&keep.error)]),
            None => ty(name),
        };
        let gives = match (rule.keep(), rule.fail) {
            (Some(_), _) => ty(name),
            (_, Some(_)) => ty("ParseStep"),
            _ => ty("Int"),
        };
        if rule.cursor().is_some() {
            out.push(named(name, gives.clone()));
            self.at(&rule.text, 0, false, None);
        } else {
            let got = Got {
                list: make("List", []).to(&self.kept()),
                fields: vec![],
            };
            let start = self.go(&rule.text, int(1), &got)?;
            let start = match rule.keep() {
                Some(_) => start,
                None => start.to(name),
            };
            let whole = match rule.keep() {
                Some(keep) => {
                    out.push(named(&keep.error, ty("String")));
                    of("List", vec![ty(&keep.entry)])
                }
                None => gives.clone(),
            };
            out.push(named(name, whole));
            out.push(passage(vec![ty("String")], output(name), start));
        }
        if let Some(keep) = rule.keep() {
            let mut entry = keep.entry.clone();
            if keep.fields.is_empty() {
                entry = self.entry();
                out.push(named(&entry, ty(&keep.entry)));
            }
            out.push(named(&self.kept(), of("List", vec![ty(&entry)])));
            out.push(named(&self.start(), ty("Int")));
        }
        // Every way to a state has to be known before its body is.
        let cursor = rule.cursor().unwrap_or("Int");
        let mut at = 0;
        while at < self.states.len() {
            self.body(at)?;
            at += 1;
        }
        for at in 0..self.states.len() {
            // A state is needed by position, after a call, or both.
            let State { plain, after, .. } = self.states[at];
            let called = self.called(at);
            if called != name {
                out.push(named(&called, gives.clone()));
            }
            let State {
                filled, keeping, ..
            } = self.states[at];
            let held = self.held(filled, keeping);
            let given = |first: &str| {
                let held = held.iter().map(|name| ty(name));
                [ty(first), ty("String")].into_iter().chain(held).collect()
            };
            let reached = var("ParsePos").part("Int");
            let mut found = None;
            if plain {
                found = Some(self.body(at)?);
            }
            if after {
                let inner = match plain {
                    true => {
                        let held = held.iter().map(|name| var(name));
                        reached.with(&called, [var("String")].into_iter().chain(held))
                    }
                    false => {
                        let before = std::mem::replace(&mut self.here, reached);
                        let body = self.body(at)?;
                        self.here = before;
                        body
                    }
                };
                let failed = match rule.keep() {
                    Some(keep) => var("ParseFail").part("String").to(&keep.error).to("Err"),
                    None => var("ParseFail"),
                };
                if let Some(body) = found.take() {
                    out.push(passage(given(cursor), output(&called), body));
                }
                let body = var("ParseStep").stepping(failed, inner);
                out.push(passage(given("ParseStep"), output(&called), body));
            }
            if let Some(body) = found {
                out.push(passage(given(cursor), output(&called), body));
            }
        }
        Ok(out)
    }

    fn body(&mut self, at: usize) -> Result<Expr, String> {
        let State {
            text,
            filled,
            keeping,
            ..
        } = self.states[at].clone();
        let body = match keeping {
            true => self.keep(&text, filled)?,
            false => self.state(at, &text, filled)?,
        };
        // Another state answers as a type of its own.
        let calls = matches!(text[..], [Piece::Call(_), ..]) && self.rule.keep().is_none();
        Ok(match calls {
            true => body.to(&self.called(at)),
            false => body,
        })
    }

    fn kept(&self) -> String {
        format!("{}Kept", self.name)
    }

    fn start(&self) -> String {
        format!("{}Start", self.name)
    }

    fn entry(&self) -> String {
        format!("{}Entry", self.name)
    }

    // What a state is given besides a position: nothing, or what was kept.
    fn held(&self, filled: usize, keeping: bool) -> Vec<String> {
        let Some(keep) = self.rule.keep() else {
            return vec![];
        };
        let mut out = vec![self.kept()];
        out.extend(keep.fields[..filled].iter().cloned());
        out.extend(keeping.then(|| self.start()));
        out
    }

    // The same as a state has it.
    fn got(&self, filled: usize) -> Got {
        let fields = self.held(filled, false);
        Got {
            list: var(&self.kept()),
            fields: fields.iter().skip(1).map(|f| var(f)).collect(),
        }
    }

    // Keep the text from its start to the position reached.
    fn keep(&mut self, text: &[Piece], filled: usize) -> Result<Expr, String> {
        let keep = self.rule.keep().expect("a list to keep it in");
        let from = var(&self.start()).to("From");
        let to = self.here.clone().by("Difference", 1).to("To");
        let part = var("String").with("Substring", [from, to]);
        let mut got = self.got(filled);
        let entry = match keep.fields.get(filled) {
            None => part.to(&self.entry()),
            Some(field) => {
                got.fields.push(part.to(field));
                if got.fields.len() < keep.fields.len() {
                    return self.go(text, self.here.clone(), &got);
                }
                let first = got.fields.remove(0);
                first.with(&keep.entry, std::mem::take(&mut got.fields))
            }
        };
        got.list = got.list.with("Append", [entry]).to(&self.kept());
        self.go(text, self.here.clone(), &got)
    }

    fn cursor(&self) -> &'static str {
        self.rule.cursor().unwrap_or("Int")
    }

    fn called(&self, at: usize) -> String {
        // The start of a whole string is no state.
        match at + usize::from(self.rule.cursor().is_none()) {
            0 => self.name.into(),
            1 => format!("{}Rest", self.name),
            n => format!("{}Rest{n}", self.name),
        }
    }

    fn at(&mut self, text: &[Piece], filled: usize, keeping: bool, after: Option<&str>) -> String {
        let same = |s: &State| s.text == text && s.filled == filled && s.keeping == keeping;
        let tail = after.and_then(|name| self.grammar.tails.get(name));
        let mut tail = tail.cloned().unwrap_or_default();
        // Neither spaces nor free text help who reads the message.
        tail.retain(u8::is_ascii_graphic);
        if tail.len() > 16 {
            tail.clear();
        }
        let at = self.states.iter().position(same).unwrap_or_else(|| {
            self.states.push(State {
                text: text.to_vec(),
                filled,
                keeping,
                plain: false,
                after: false,
                before: tail.clone(),
                wanted: (vec![], false),
            });
            self.states.len() - 1
        });
        let state = &mut self.states[at];
        state.before.retain(|b| tail.contains(b));
        *(if after.is_some() {
            &mut state.after
        } else {
            &mut state.plain
        }) = true;
        self.called(at)
    }

    // Read the rest from a position. What starts with another reader
    // leaves the first decision to it.
    fn go(&mut self, text: &[Piece], from: Expr, got: &Got) -> Result<Expr, String> {
        let filled = got.fields.len();
        let mut given = vec![var("String")];
        if self.rule.keep().is_some() {
            given.push(got.list.clone());
            given.extend(got.fields.iter().cloned());
        }
        match text {
            [] if self.rule.cursor().is_some() => self.stop(from, got),
            [Piece::Call(name) | Piece::Keep(name), rest @ ..] => {
                let facts = self.grammar.known(name)?;
                let next = self.grammar.facts(rest)?.first;
                if let Some(byte) = facts.more.intersection(&next).next() {
                    return Err(format!("byte {byte} may continue {name} or follow it"));
                }
                let callee = &self.grammar.rules[&name[..]];
                let back = |rule: &Rule| rule.way == Way::Back;
                if back(callee) != back(self.rule) || callee.cursor() != Some(self.cursor()) {
                    return Err(format!("{name} reads another way"));
                }
                let call = from.clone().with(name, [var("String")]);
                let keeping = matches!(text[0], Piece::Keep(_));
                if callee.fail.is_none() {
                    if keeping {
                        return Err(format!("{name} cannot fail and is not worth keeping"));
                    }
                    return self.go(rest, call, got);
                }
                if self.rule.fail.is_none() {
                    return Err(format!("{name} may fail"));
                }
                if rest.is_empty() && self.rule.cursor().is_some() {
                    return Ok(call);
                }
                if keeping {
                    given.push(from.to(&self.start()));
                }
                Ok(call.with(&self.at(rest, filled, keeping, Some(name)), given))
            }
            _ => {
                let from = match self.cursor() {
                    "Int" => from,
                    cursor => from.to(cursor),
                };
                Ok(from.with(&self.at(text, filled, false, None), given))
            }
        }
    }

    fn stop(&self, at: Expr, got: &Got) -> Result<Expr, String> {
        if let Some(keep) = self.rule.keep() {
            if !got.fields.is_empty() {
                return Err(format!(
                    "the text may end before {} is complete",
                    keep.entry
                ));
            }
            return Ok(got.list.clone().to(self.name).to("Ok"));
        }
        Ok(match self.rule.fail {
            Some(_) => at.to("ParsePos"),
            None if at == var("Int") => at,
            None => at.to(self.name),
        })
    }

    fn failure(&self, message: Said, wanted: &str) -> Expr {
        let message = match message {
            Said::Expected => phrase(vec![
                raw(&format!("expected {wanted} at ")),
                hole(self.here.clone()),
            ]),
            Said::Fixed(message) => text(message),
        };
        match self.rule.keep() {
            Some(keep) => make(&keep.error, [message]).to("Err"),
            None => make("ParseFail", [message]),
        }
    }

    fn state(&mut self, at: usize, text: &[Piece], filled: usize) -> Result<Expr, String> {
        let here = self.here.clone();
        let got = self.got(filled);
        if let [Piece::Call(_) | Piece::Keep(_), ..] = text {
            return self.go(text, here, &got);
        }
        let step = match self.rule.way {
            Way::Back => "Difference",
            _ => "Sum",
        };
        // Several fixed bytes are compared at once.
        let fixed = text.iter().map_while(|item| match item {
            Piece::Any(set) if set.len() == 1 => set.first().filter(|b| b.is_ascii_graphic()),
            _ => None,
        });
        let word = fixed.map(|b| *b as char).collect::<String>();
        if let (Some((end, fail)), true, 2..) = (self.rule.fail, step == "Sum", word.len()) {
            if end == fail && !word.contains(['"', '\\']) {
                let past = here.clone().by("Sum", word.len() as i64);
                let next = self.go(&text[word.len()..], past, &got)?;
                let given = [
                    crate::made::text(&word[..]).to("Pattern"),
                    here.to("Position"),
                    var("String"),
                ];
                let found = make("Checked", [int(0)]).with("Matches", given);
                return Ok(found.choosing(self.failure(fail, &format!("`{word}`")), next));
            }
        }
        let (moves, stop) = self.grammar.moves(text)?;
        for (i, (a, ..)) in moves.iter().enumerate() {
            for (b, ..) in &moves[i + 1..] {
                if let Some(byte) = a.intersection(b).next() {
                    return Err(format!("byte {byte} may be read in two ways"));
                }
            }
        }
        let state = &mut self.states[at];
        state.wanted = (moves.iter().map(|m| m.0.clone()).collect(), stop);
        let mut sets = state.wanted.0.clone();
        sets.push(state.before.clone());
        let wanted = wanted(&sets, stop);
        let (none, other) = match self.rule.fail {
            None if !stop => return Err("a cursor alone cannot report a failure".into()),
            Some((end, fail)) if !stop => (self.failure(end, &wanted), self.failure(fail, &wanted)),
            Some((_, fail)) if self.rule.cursor().is_none() => {
                (self.stop(here.clone(), &got)?, self.failure(fail, &wanted))
            }
            _ => {
                let end = self.stop(here.clone(), &got)?;
                (end.clone(), end)
            }
        };
        // The only reader that could start here knows better what is wrong,
        // unless this state says what it wanted itself.
        let own = matches!(self.rule.fail, Some((_, Said::Expected)));
        let calls = moves.iter().filter(|m| m.1 != Move::Read);
        let calls = calls.collect::<Vec<_>>();
        let only = match calls[..] {
            [one] if !stop && (moves.len() == 1 || !own) => Some(one.clone()),
            _ => None,
        };
        let mut leaves = Vec::new();
        let mut other = other;
        for (set, step_by, rest) in &moves {
            let from = here.clone();
            let body = match step_by {
                Move::Read => self.go(rest, from.by(step, 1), &got)?,
                Move::Call(name) => {
                    self.go(&then(&[Piece::Call(name.clone())], rest), from, &got)?
                }
                Move::Keep(name) => {
                    self.go(&then(&[Piece::Keep(name.clone())], rest), from, &got)?
                }
            };
            match &only {
                Some(only) if only.1 == *step_by && only.2 == *rest => other = body,
                _ => leaves.push((runs(set), body)),
            }
        }
        // Which leaf a byte reaches is a finite question.
        let tree = finite::decided(&leaves, &other)?;
        let byte = var("String").with("ByteAt", [here]);
        Ok(byte.holding(ty("Byte"), none, tree))
    }
}

// The bytes a state would have read, in the words of a message.
pub(super) fn wanted(sets: &[Bytes], stop: bool) -> String {
    let written = |b: u8| match b {
        b'!'..=b'~' => format!("`{}`", b as char),
        b' ' => "a space".into(),
        b => format!("byte {b}"),
    };
    let printed = |set: &&Bytes| set.iter().all(|b| matches!(b, b' '..=b'~')) || set.len() < 9;
    let (few, many): (Vec<_>, Vec<_>) = sets.iter().partition(printed);
    let few = few.into_iter().flatten().copied().collect::<Bytes>();
    let mut all = Vec::new();
    for (a, b) in runs(&few) {
        match b - a {
            0 | 1 => all.extend((a..=b).map(written)),
            _ => all.push(format!("{} to {}", written(a), written(b))),
        }
    }
    for set in many {
        let but = (0..=255).filter(|b| !set.contains(b)).map(written);
        let but = but.collect::<Vec<_>>();
        all.push(match (but.len(), set.first(), set.last()) {
            (0, ..) => "any byte".into(),
            (5.., Some(a), Some(b)) => format!("a byte from {a} to {b}"),
            _ => format!("any byte but {}", but.join(", ")),
        });
    }
    if stop {
        all.push("the end".into());
    }
    let last = all.pop().unwrap_or_default();
    match all.is_empty() {
        true => last,
        false => format!("{} or {last}", all.join(", ")),
    }
}

pub(super) fn runs(set: &Bytes) -> Vec<(u8, u8)> {
    let mut out: Vec<(u8, u8)> = Vec::new();
    for &b in set {
        match out.last_mut() {
            Some((_, end)) if *end + 1 == b => *end = b,
            _ => out.push((b, b)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO: Option<(Said, Said)> = Some((Said::Fixed("no"), Said::Fixed("no")));

    fn rule(name: &str, text: Text, fail: Option<(Said, Said)>) -> Rule {
        Rule {
            name: name.into(),
            way: Way::Ahead,
            text,
            fail,
        }
    }

    #[test]
    fn a_text_is_refused_unless_the_next_byte_decides() {
        let a = || Piece::Call("A".into());
        let (x, y) = (fixed(b"x"), fixed(b"y"));
        let choice = |all: &[&[Piece]]| Piece::Choice(all.iter().map(|t| t.to_vec()).collect());
        let letters = Piece::Star(fixed(b"a"));
        for (text, why) in [
            (
                vec![choice(&[&[a(), x[0].clone()], &y])],
                "it would call itself before reading a byte",
            ),
            (
                vec![choice(&[&[Piece::Maybe(x.clone()), a()], &y])],
                "it would call itself before reading a byte",
            ),
            (vec![x[0].clone(), a()], "no text is finite"),
            (
                vec![Piece::Star(vec![Piece::Star(x.clone())])],
                "a repetition of nothing never ends",
            ),
            (
                vec![choice(&[&fixed(b"ab"), &fixed(b"ac")])],
                "byte 97 may be read in two ways",
            ),
            (
                then(&[letters.clone()], &fixed(b"a")),
                "byte 97 may be read in two ways",
            ),
            (vec![Piece::Call("C".into())], "no text is given for C"),
        ] {
            let error = derive(vec![rule("A", text, NO)]).unwrap_err();
            assert!(error.contains(why), "{error}");
        }
        let error = derive(vec![rule("B", x, None)]).unwrap_err();
        assert!(error.contains("a cursor alone cannot report a failure"));
        let text = then(&[Piece::Call("B".into())], &fixed(b"a"));
        let error = derive(vec![rule("B", vec![letters], None), rule("A", text, NO)]);
        assert!(error
            .unwrap_err()
            .contains("byte 97 may continue B or follow it"));
    }
}
