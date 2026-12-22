//! Read a string by the shape of its text. A law gives the texts that a
//! constructor accepts, as a regular expression that may mention other
//! constructors and itself. Reading goes on as long as what was read can
//! still become such a text, and succeeds if it is one. The states of the
//! reader are what remains to be read. They are derived by removing one
//! byte at a time, and each must be decided by the next byte alone.
//! What a pair of brackets surrounds is kept, and the result is the list
//! of what was kept.
//! The state that stops knows which bytes it would have read, so a failure
//! can be left to it: `Failure = expected`.
use super::{finite, identifier};
use std::collections::{BTreeMap, BTreeSet};

type Bytes = BTreeSet<u8>;

#[derive(Clone, Debug, PartialEq)]
enum Item {
    Any(Bytes),
    Call(String),
    // Read by another constructor, and kept.
    Keep(String),
    Choice(Vec<Text>),
    Maybe(Text),
    Star(Text),
}
type Text = Vec<Item>;

#[derive(Clone, Debug, PartialEq)]
enum Move {
    Read,
    Call(String),
    Keep(String),
}

/// What the next byte leads to, and whether stopping here is a success.
type Moves = (Vec<(Bytes, Move, Text)>, bool);

/// Head, input, output and laws.
type Spec<'a> = (&'a str, &'a str, &'a str, Vec<(&'a str, &'a str)>);

struct Rule<'a> {
    head: &'a str,
    // The name of the cursor, or none if the whole string is read.
    cursor: Option<&'a str>,
    back: bool,
    text: Text,
    // Messages where the string ends and on an unexpected byte. A reader
    // that cannot fail has none.
    fail: Option<(&'a str, &'a str)>,
    keep: Option<Kept<'a>>,
}

/// A result that lists what was kept. An entry of several fields is filled
/// by as many brackets in turn.
struct Kept<'a> {
    input: &'a str,
    error: &'a str,
    entry: &'a str,
    fields: Vec<&'a str>,
}

struct Tokens<'a> {
    rest: &'a str,
}

impl Tokens<'_> {
    fn eat(&mut self, token: &str) -> bool {
        let rest = self.rest.strip_prefix(token);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn choice(&mut self) -> Result<Text, String> {
        let mut all = vec![self.sequence()?];
        while self.eat(" + ") {
            all.push(self.sequence()?);
        }
        if all.len() == 1 {
            return Ok(all.remove(0));
        }
        // Alternative bytes are one set.
        let mut set = Bytes::new();
        for text in &all {
            let [Item::Any(more)] = &text[..] else {
                return Ok(vec![Item::Choice(all)]);
            };
            set.extend(more);
        }
        Ok(vec![Item::Any(set)])
    }

    fn sequence(&mut self) -> Result<Text, String> {
        let mut out = self.item()?;
        while !self.rest.starts_with(" + ") && self.eat(" ") {
            out.extend(self.item()?);
        }
        Ok(out)
    }

    fn item(&mut self) -> Result<Text, String> {
        let atom = if self.eat("(") {
            let inner = self.choice()?;
            if !self.eat(")") {
                return Err("expected a closing parenthesis".into());
            }
            inner
        } else if self.eat("[") {
            let inner = self.item()?;
            match (&inner[..], self.eat("]")) {
                ([Item::Call(name)], true) => vec![Item::Keep(name.clone())],
                _ => return Err("brackets keep what one constructor reads".into()),
            }
        } else if self.eat("\"") {
            let end = self.rest.find('"').ok_or("unterminated text")?;
            let (text, rest) = self.rest.split_at(end);
            self.rest = &rest[1..];
            if text.is_empty() || !text.bytes().all(|b| matches!(b, b' '..=b'~') && b != b'\\') {
                return Err("expected printable text without escapes".into());
            }
            text.bytes().map(|b| Item::Any([b].into())).collect()
        } else {
            let word = |c: char| !c.is_ascii_alphanumeric() && c != '.';
            let end = self.rest.find(word).unwrap_or(self.rest.len());
            let (name, rest) = self.rest.split_at(end);
            self.rest = rest;
            if identifier(name) {
                vec![Item::Call(name.into())]
            } else {
                let (a, b) = name.split_once("..").unwrap_or((name, name));
                let byte = |s: &str| s.parse::<u8>().map_err(|_| format!("{s:?} is not a byte"));
                let (a, b) = (byte(a)?, byte(b)?);
                if a > b {
                    return Err(format!("empty range {name}"));
                }
                vec![Item::Any((a..=b).collect())]
            }
        };
        Ok(if self.eat("*") {
            vec![Item::Star(atom)]
        } else if self.eat("?") {
            vec![Item::Maybe(atom)]
        } else if !self.rest.starts_with(" + ") && self.eat("+") {
            [atom.clone(), vec![Item::Star(atom)]].concat()
        } else {
            atom
        })
    }
}

fn then(text: &[Item], rest: &[Item]) -> Text {
    [text, rest].concat()
}

// Where the last item was read first.
fn reversed(text: &[Item]) -> Text {
    let item = |item: &Item| match item {
        Item::Choice(all) => Item::Choice(all.iter().map(|t| reversed(t)).collect()),
        Item::Maybe(t) => Item::Maybe(reversed(t)),
        Item::Star(t) => Item::Star(reversed(t)),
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

struct Grammar<'a> {
    rules: BTreeMap<&'a str, Rule<'a>>,
    facts: BTreeMap<&'a str, Facts>,
    // Bytes that would have been read on wherever a reader stops.
    tails: BTreeMap<&'a str, Bytes>,
}

pub(super) fn derive(types: &BTreeMap<&str, &str>, specs: &[Spec]) -> Result<Vec<String>, String> {
    let mut rules = BTreeMap::new();
    for (head, input, output, laws) in specs {
        let wrong = |e: &str| format!("{head}: {e}");
        let keep = kept(types, input, output);
        let cursor = match *input {
            _ if keep.is_some() => None,
            "String" => None,
            "Int * String" => Some("Int"),
            "Position * String" => Some("Position"),
            _ => return Err(wrong("expected a byte cursor and a string")),
        };
        let mut laws: BTreeMap<_, _> = laws.iter().copied().collect();
        let law = if cursor.is_none() { "Whole" } else { "Prefix" };
        let (text, back) = match (laws.remove(law), laws.remove("Suffix")) {
            (Some(text), None) => (text, false),
            (None, Some(text)) if cursor.is_some() => (text, true),
            _ => return Err(wrong("expected the text to read")),
        };
        let fail = match types.get(output) {
            _ if keep.is_some() => {
                let fail = laws.remove("Failure").ok_or(wrong("missing Failure"))?;
                Some((laws.remove("End").unwrap_or(fail), fail))
            }
            Some(&"Int") if cursor.is_some() => None,
            Some(&"ParseStep") => {
                let fail = laws.remove("Failure").ok_or(wrong("missing Failure"))?;
                Some((laws.remove("End").unwrap_or(fail), fail))
            }
            _ => return Err(wrong("expected a cursor or a ParseStep")),
        };
        if let Some((law, _)) = laws.first_key_value() {
            return Err(wrong(&format!("unexpected {law}")));
        }
        let mut tokens = Tokens { rest: text };
        let mut text = tokens.choice().map_err(|e| wrong(&e))?;
        if !tokens.rest.is_empty() {
            return Err(wrong(&format!("cannot read {:?}", tokens.rest)));
        }
        if back {
            text = reversed(&text);
        }
        let rule = Rule {
            head,
            cursor,
            back,
            text,
            fail,
            keep,
        };
        if rule.keep.is_none() && rule.text.iter().any(keeps) {
            return Err(wrong("nothing says what to do with what is kept"));
        }
        let name = result(output).map_or(*output, |(name, _)| name);
        if rules.insert(name, rule).is_some() {
            return Err(wrong("two texts for one result"));
        }
    }
    let mut grammar = Grammar {
        facts: rules.keys().map(|n| (*n, Facts::default())).collect(),
        tails: rules.keys().map(|n| (*n, (0..=255).collect())).collect(),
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
        };
        out.push(reader.emit().map_err(|e| format!("{}: {e}", rule.head))?);
    }
    Ok(out)
}

fn result(ty: &str) -> Option<(&str, &str)> {
    let inner = ty.strip_prefix("Result<")?.strip_suffix('>')?;
    inner.split_once(", ")
}

fn kept<'a>(types: &BTreeMap<&str, &'a str>, input: &'a str, output: &'a str) -> Option<Kept<'a>> {
    let (list, error) = result(output)?;
    let entry = types.get(list)?.strip_prefix("List<")?.strip_suffix('>')?;
    let fields = types.get(entry).filter(|body| body.contains(" * "));
    Some(Kept {
        input,
        error,
        entry,
        fields: fields.map_or(vec![], |body| body.split(" * ").collect()),
    })
}

fn keeps(item: &Item) -> bool {
    match item {
        Item::Any(_) | Item::Call(_) => false,
        Item::Keep(_) => true,
        Item::Choice(all) => all.iter().flatten().any(keeps),
        Item::Maybe(text) | Item::Star(text) => text.iter().any(keeps),
    }
}

impl Grammar<'_> {
    fn known(&self, name: &str) -> Result<&Facts, String> {
        let missing = || format!("no text is given for {name}");
        self.facts.get(name).ok_or_else(missing)
    }

    fn settle(&mut self) -> Result<(), String> {
        loop {
            let mut next = BTreeMap::new();
            for (name, rule) in &self.rules {
                let facts = self.facts(&rule.text);
                next.insert(*name, facts.map_err(|e| format!("{}: {e}", rule.head))?);
            }
            if next == self.facts {
                break;
            }
            self.facts = next;
        }
        for (name, rule) in &self.rules {
            let facts = &self.facts[name];
            if facts.starts.contains(*name) {
                return Err(format!(
                    "{}: {name} would call itself before reading a byte",
                    rule.head
                ));
            }
            if !facts.some {
                return Err(format!("{}: no text is finite", rule.head));
            }
        }
        Ok(())
    }

    fn stops(&mut self) -> Result<(), String> {
        loop {
            let mut next = BTreeMap::new();
            for (name, rule) in &self.rules {
                let tail = self.tail(&rule.text);
                next.insert(*name, tail.map_err(|e| format!("{}: {e}", rule.head))?);
            }
            if next == self.tails {
                return Ok(());
            }
            self.tails = next;
        }
    }

    fn tail(&self, text: &[Item]) -> Result<Bytes, String> {
        let mut out: Bytes = (0..=255).collect();
        let mut states = vec![(text.to_vec(), Bytes::new())];
        let mut at = 0;
        while at < states.len() {
            let (text, before) = states[at].clone();
            let (moves, stop) = match &text[..] {
                [Item::Call(name) | Item::Keep(name), rest @ ..] => (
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

    fn facts(&self, text: &[Item]) -> Result<Facts, String> {
        let mut out = Facts {
            empty: true,
            some: true,
            ..Facts::default()
        };
        for item in text {
            let next = match item {
                Item::Any(set) => Facts {
                    first: set.clone(),
                    some: true,
                    ..Facts::default()
                },
                Item::Call(name) | Item::Keep(name) => {
                    let mut facts = self.known(name)?.clone();
                    facts.starts.insert(name.clone());
                    facts
                }
                Item::Choice(all) => {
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
                Item::Maybe(text) | Item::Star(text) => {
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

    fn moves(&self, text: &[Item]) -> Result<Moves, String> {
        let Some((item, rest)) = text.split_first() else {
            return Ok((vec![], true));
        };
        let paths = match item {
            Item::Any(set) => return Ok((vec![(set.clone(), Move::Read, rest.to_vec())], false)),
            Item::Call(name) | Item::Keep(name) => {
                let facts = self.known(name)?;
                let step = match item {
                    Item::Keep(_) => Move::Keep(name.clone()),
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
            Item::Choice(all) => all.iter().map(|t| then(t, rest)).collect(),
            Item::Maybe(inner) => vec![then(inner, rest), rest.to_vec()],
            Item::Star(inner) => vec![then(inner, text), rest.to_vec()],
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
    grammar: &'a Grammar<'a>,
    name: &'a str,
    rule: &'a Rule<'a>,
    states: Vec<State>,
}

impl Reader<'_> {
    fn emit(mut self) -> Result<String, String> {
        let mut bodies = Vec::new();
        let mut heads = String::new();
        let source = self.source();
        let rule = self.rule;
        if self.rule.cursor.is_some() {
            self.at(&rule.text, 0, false, None);
        } else {
            let start = self.go(&rule.text, "1", 0, "List()")?;
            let text = if self.rule.keep.is_some() {
                start
            } else {
                format!("{start} -> {}", self.name)
            };
            bodies.push(format!("{} {{\n{text}\n}}\n\n", self.rule.head));
        }
        if let Some(keep) = &self.rule.keep {
            let name = self.name;
            let entry = if keep.fields.is_empty() {
                heads.push_str(&format!("{name}Entry = {}\n\n", keep.entry));
                format!("{name}Entry")
            } else {
                keep.entry.into()
            };
            heads.push_str(&format!(
                "{name}Kept = List<{entry}>\n\n{name}Start = Int\n\n"
            ));
        }
        let mut at = 0;
        while at < self.states.len() {
            // A state is needed by position, after a call, or both.
            let State {
                text,
                filled,
                keeping,
                ..
            } = self.states[at].clone();
            let name = self.called(at);
            let cursor = rule.cursor.unwrap_or("Int");
            let body = if keeping {
                self.keep(&text, filled)?
            } else {
                self.state(at, &text, filled)?
            };
            // Another state answers as a type of its own.
            let calls = matches!(text[..], [Item::Call(_), ..]) && rule.keep.is_none();
            let body = match calls {
                true => format!("{body} -> {name}"),
                false => body,
            };
            let State { plain, after, .. } = self.states[at];
            if name != self.name {
                let ty = match (&self.rule.keep, self.rule.fail) {
                    (Some(_), _) => self.name,
                    (_, Some(_)) => "ParseStep",
                    _ => "Int",
                };
                heads.push_str(&format!("{name} = {ty}\n\n"));
            }
            let held = self.held(filled, keeping);
            let output = match &self.rule.keep {
                Some(keep) => format!("Result<{name}, {}>", keep.error),
                None => name.clone(),
            };
            let whole = after && !plain;
            if !whole {
                bodies.push(format!(
                    "{cursor} * {source}{held} => {output} {{\n{body}\n}}\n\n"
                ));
            }
            if after {
                let inner = if whole {
                    body.replace(&format!("{cursor} -> "), "ParsePos.Int -> ")
                        .replace(&format!("{{{cursor}}}"), "{ParsePos.Int}")
                        .replace(&format!("ByteAt({cursor})"), "ByteAt(ParsePos.Int)")
                } else {
                    format!("ParsePos.Int -> {name}({source}{held})")
                };
                let failed = match &self.rule.keep {
                    Some(keep) => format!("ParseFail.String -> {} -> Err", keep.error),
                    None => "ParseFail".into(),
                };
                bodies.push(format!(
                    "ParseStep * {source}{held} => {output} {{\nParseStep -> (\n* ParseFail {{ {failed} }}\n* ParsePos {{ {inner} }}\n)\n}}\n\n"
                ));
            }
            at += 1;
        }
        let mut bodies = bodies.concat();
        for (at, state) in self.states.iter().enumerate() {
            let (sets, stop) = &state.wanted;
            let mut sets = sets.clone();
            sets.push(state.before.clone());
            bodies = bodies.replace(&format!("\0{at}\0"), &wanted(&sets, *stop));
        }
        Ok(heads + &bodies)
    }

    // What a state is given besides a position: nothing, or what was kept.
    fn held(&self, filled: usize, keeping: bool) -> String {
        let Some(keep) = &self.rule.keep else {
            return String::new();
        };
        let mut out = format!(" * {}Kept", self.name);
        for field in &keep.fields[..filled] {
            out.push_str(&format!(" * {field}"));
        }
        if keeping {
            out.push_str(&format!(" * {}Start", self.name));
        }
        out
    }

    fn source(&self) -> String {
        let keep = self.rule.keep.as_ref();
        keep.map_or("String", |k| k.input).to_string()
    }

    // Keep the text from its start to the position reached.
    fn keep(&mut self, text: &[Item], filled: usize) -> Result<String, String> {
        let rule = self.rule;
        let keep = rule.keep.as_ref().expect("a list to keep it in");
        let (list, start) = (format!("{}Kept", self.name), format!("{}Start", self.name));
        let part = format!(
            "{} -> Substring({start} -> From * Int -> Difference(1) -> To)",
            self.source()
        );
        let (filled, list) = match &keep.fields[..] {
            [] => (0, format!("{list} -> Append({part} -> {}Entry)", self.name)),
            all if filled + 1 < all.len() => {
                let next = self.go(text, "Int", filled + 1, &list)?;
                // The field is known from here on.
                let (known, field) = (self.held(filled + 1, false), all[filled]);
                let given =
                    known.replacen(&format!(" * {field}"), &format!(" * {part} -> {field}"), 1);
                return Ok(next.replace(&known, &given));
            }
            all => {
                let last = format!("{part} -> {}", all[filled]);
                let given = [&all[..filled], &[&last]].concat().join(" * ");
                let (first, rest) = given.split_once(" * ").expect("several fields");
                (
                    0,
                    format!("{list} -> Append({first} -> {}({rest}))", keep.entry),
                )
            }
        };
        self.go(text, "Int", filled, &format!("{list} -> {}Kept", self.name))
    }

    fn cursor(&self) -> &str {
        self.rule.cursor.unwrap_or("Int")
    }

    fn called(&self, at: usize) -> String {
        // The start of a whole string is no state.
        match at + usize::from(self.rule.cursor.is_none()) {
            0 => self.name.into(),
            1 => format!("{}Rest", self.name),
            n => format!("{}Rest{n}", self.name),
        }
    }

    fn at(&mut self, text: &[Item], filled: usize, keeping: bool, after: Option<&str>) -> String {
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
    fn go(
        &mut self,
        text: &[Item],
        from: &str,
        filled: usize,
        list: &str,
    ) -> Result<String, String> {
        let source = self.source();
        let kept = format!("{}Kept", self.name);
        let given = |held: String| match list {
            "List()" => held.replacen(&kept, &format!("List() -> {kept}"), 1),
            list => held.replacen(&kept, list, 1),
        };
        match text {
            [] if self.rule.cursor.is_some() => self.stop(from, filled, list),
            [Item::Call(name) | Item::Keep(name), rest @ ..] => {
                let facts = self.grammar.known(name)?;
                let next = self.grammar.facts(rest)?.first;
                if let Some(byte) = facts.more.intersection(&next).next() {
                    return Err(format!("byte {byte} may continue {name} or follow it"));
                }
                let callee = &self.grammar.rules[&name[..]];
                if callee.back != self.rule.back || callee.cursor != Some(self.cursor()) {
                    return Err(format!("{name} reads another way"));
                }
                let call = format!("{from} -> {name}({source})");
                let keeping = matches!(text[0], Item::Keep(_));
                if callee.fail.is_none() {
                    if keeping {
                        return Err(format!("{name} cannot fail and is not worth keeping"));
                    }
                    return self.go(rest, &call, filled, list);
                }
                if self.rule.fail.is_none() {
                    return Err(format!("{name} may fail"));
                }
                if rest.is_empty() && self.rule.cursor.is_some() {
                    return Ok(call);
                }
                let mut held = given(self.held(filled, false));
                if keeping {
                    held.push_str(&format!(" * {from} -> {}Start", self.name));
                }
                Ok(format!(
                    "{call} -> {}({source}{held})",
                    self.at(rest, filled, keeping, Some(name))
                ))
            }
            _ => {
                let cast = if self.cursor() == "Int" {
                    ""
                } else {
                    " -> Position"
                };
                let held = given(self.held(filled, false));
                Ok(format!(
                    "{from}{cast} -> {}({source}{held})",
                    self.at(text, filled, false, None)
                ))
            }
        }
    }

    fn stop(&self, at: &str, filled: usize, list: &str) -> Result<String, String> {
        if let Some(keep) = &self.rule.keep {
            if filled > 0 {
                return Err(format!(
                    "the text may end before {} is complete",
                    keep.entry
                ));
            }
            return Ok(format!("{list} -> {} -> Ok", self.name));
        }
        Ok(match self.rule.fail {
            Some(_) => format!("{at} -> ParsePos"),
            None if at == "Int" => at.into(),
            None => format!("{at} -> {}", self.name),
        })
    }

    fn failure(&self, message: &str, wanted: &str) -> String {
        let said = format!("`expected {wanted} at {{{}}}`", self.cursor());
        let message = match message {
            "expected" => &said,
            message => message,
        };
        match &self.rule.keep {
            Some(keep) => format!("{}({message}) -> Err", keep.error),
            None => format!("ParseFail({message})"),
        }
    }

    fn state(&mut self, at: usize, text: &[Item], filled: usize) -> Result<String, String> {
        let cursor = self.cursor().to_string();
        let source = self.source();
        let list = format!("{}Kept", self.name);
        if let [Item::Call(_) | Item::Keep(_), ..] = text {
            return self.go(text, &cursor, filled, &list);
        }
        let step = if self.rule.back {
            "Difference(1)"
        } else {
            "Sum(1)"
        };
        // Several fixed bytes are compared at once.
        let fixed = text.iter().map_while(|item| match item {
            Item::Any(set) if set.len() == 1 => set.first().filter(|b| b.is_ascii_graphic()),
            _ => None,
        });
        let word = fixed.map(|b| *b as char).collect::<String>();
        if let (Some((end, fail)), false, 2..) = (self.rule.fail, self.rule.back, word.len()) {
            if end == fail && !word.contains(['"', '\\']) {
                let next = self.go(
                    &text[word.len()..],
                    &format!("{cursor} -> Sum({})", word.len()),
                    filled,
                    &list,
                )?;
                return Ok(format!(
                    "Checked(0) -> Matches(\"{word}\" -> Pattern * {cursor} -> Position * {source}) -> (\n* False {{ {} }}\n* True {{ {next} }}\n)",
                    self.failure(fail, &format!("\\`{word}\\`"))
                ));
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
        let end = if stop {
            self.stop(&cursor, filled, &list)?
        } else {
            String::new()
        };
        self.states[at].wanted = (moves.iter().map(|m| m.0.clone()).collect(), stop);
        // Every way to the state has to be known first.
        let wanted = format!("\0{at}\0");
        let (none, other) = match self.rule.fail {
            None if stop => (end.clone(), end),
            None => return Err("a cursor alone cannot report a failure".into()),
            Some((_, fail)) if stop && self.rule.cursor.is_none() => {
                (end, self.failure(fail, &wanted))
            }
            Some(_) if stop => (end.clone(), end),
            Some((end, fail)) => (self.failure(end, &wanted), self.failure(fail, &wanted)),
        };
        // The only reader that could start here knows better what is wrong,
        // unless this state says what it wanted itself.
        let own = matches!(self.rule.fail, Some((_, "expected")));
        let calls = moves.iter().filter(|m| m.1 != Move::Read);
        let calls = calls.collect::<Vec<_>>();
        let only = match calls[..] {
            [one] if !stop && (moves.len() == 1 || !own) => Some(one.clone()),
            _ => None,
        };
        let mut leaves = Vec::new();
        for (set, step_by, rest) in &moves {
            let body = match step_by {
                Move::Read => self.go(rest, &format!("{cursor} -> {step}"), filled, &list)?,
                Move::Call(name) => {
                    let text = then(&[Item::Call(name.clone())], rest);
                    self.go(&text, &cursor, filled, &list)?
                }
                Move::Keep(name) => {
                    let text = then(&[Item::Keep(name.clone())], rest);
                    self.go(&text, &cursor, filled, &list)?
                }
            };
            if only
                .as_ref()
                .is_none_or(|o| (o.1 != *step_by) || o.2 != *rest)
            {
                leaves.push((ranges(set), body));
            }
        }
        let other = match only {
            Some((_, Move::Call(name), rest)) => {
                self.go(&then(&[Item::Call(name)], &rest), &cursor, filled, &list)?
            }
            Some((_, Move::Keep(name), rest)) => {
                self.go(&then(&[Item::Keep(name)], &rest), &cursor, filled, &list)?
            }
            _ => other,
        };
        // Which leaf a byte reaches is a finite question.
        let labels = (0..=leaves.len())
            .map(|i| format!("K{i}"))
            .collect::<Vec<_>>();
        let laws = leaves.iter().zip(&labels);
        let mut laws = laws
            .map(|((set, _), l)| (&l[..], &set[..]))
            .collect::<Vec<_>>();
        laws.push((&labels[leaves.len()], "_"));
        let mut tree =
            finite::derive("Int", "Leaf", "String", &laws)?.replace("Int -> ", "Byte -> ");
        for (label, body) in labels
            .iter()
            .zip(leaves.iter().map(|l| &l.1).chain([&other]))
        {
            tree = tree.replace(&format!("{label}()"), body);
        }
        Ok(format!(
            "{source} -> ByteAt({cursor}) -> (\n* None {{ {none} }}\n* Some<Byte> {{ {tree} }}\n)"
        ))
    }
}

// The bytes a state would have read, in the words of a message.
pub(super) fn wanted(sets: &[Bytes], stop: bool) -> String {
    let written = |b: u8| match b {
        b'`' | b'\\' => format!("\\`\\{}\\`", b as char),
        b'{' | b'}' => format!("\\`{0}{0}\\`", b as char),
        b'!'..=b'~' => format!("\\`{}\\`", b as char),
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

fn ranges(set: &Bytes) -> String {
    let text = |(a, b): &(u8, u8)| {
        if a == b {
            a.to_string()
        } else {
            format!("{a}..{b}")
        }
    };
    runs(set).iter().map(text).collect::<Vec<_>>().join(" + ")
}
