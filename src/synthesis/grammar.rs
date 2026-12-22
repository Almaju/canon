//! Read a string by the shape of its text. A law gives the texts that a
//! constructor accepts, as a regular expression that may mention other
//! constructors and itself. Reading goes on as long as what was read can
//! still become such a text, and succeeds if it is one. The states of the
//! reader are what remains to be read. They are derived by removing one
//! byte at a time, and each must be decided by the next byte alone.
use super::{finite, identifier};
use std::collections::{BTreeMap, BTreeSet};

type Bytes = BTreeSet<u8>;

#[derive(Clone, Debug, PartialEq)]
enum Item {
    Any(Bytes),
    Call(String),
    Choice(Vec<Text>),
    Maybe(Text),
    Star(Text),
}
type Text = Vec<Item>;

#[derive(Clone, Debug, PartialEq)]
enum Move {
    Read,
    Call(String),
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
}

pub(super) fn derive(types: &BTreeMap<&str, &str>, specs: &[Spec]) -> Result<Vec<String>, String> {
    let mut rules = BTreeMap::new();
    for (head, input, output, laws) in specs {
        let wrong = |e: &str| format!("{head}: {e}");
        let cursor = match *input {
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
        };
        if rules.insert(*output, rule).is_some() {
            return Err(wrong("two texts for one result"));
        }
    }
    let mut grammar = Grammar {
        facts: rules.keys().map(|n| (*n, Facts::default())).collect(),
        rules,
    };
    grammar.settle()?;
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
                Item::Call(name) => {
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
            Item::Call(name) => {
                let facts = self.known(name)?;
                let call = (facts.first.clone(), Move::Call(name.clone()), rest.to_vec());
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

/// One constructor and a helper for each state it needs.
struct Reader<'a> {
    grammar: &'a Grammar<'a>,
    name: &'a str,
    rule: &'a Rule<'a>,
    // What remains to be read, and whether it follows a call that may
    // have failed.
    states: Vec<(Text, bool, bool)>,
}

impl Reader<'_> {
    fn emit(mut self) -> Result<String, String> {
        let mut bodies = Vec::new();
        let mut heads = String::new();
        if self.rule.cursor.is_some() {
            self.states.push((self.rule.text.clone(), true, false));
        } else {
            self.states.push((vec![], false, false));
            let start = self.go(&self.rule.text, "1")?;
            bodies.push(format!(
                "{} {{\n{start} -> {}\n}}\n\n",
                self.rule.head, self.name
            ));
        }
        let mut at = 0;
        while at < self.states.len() {
            // A state is needed by position, after a call, or both.
            let (text, _, _) = self.states[at].clone();
            if self.states[at].1 || at > 0 {
                let body = self.state(&text)?;
                let (_, plain, after) = self.states[at];
                let name = self.called(at);
                let cursor = self.cursor();
                if at > 0 {
                    let ty = if self.rule.fail.is_some() {
                        "ParseStep"
                    } else {
                        "Int"
                    };
                    heads.push_str(&format!("{name} = {ty}\n\n"));
                }
                let whole = after && !plain;
                if !whole {
                    bodies.push(format!("{cursor} * String => {name} {{\n{body}\n}}\n\n"));
                }
                if after {
                    let inner = if whole {
                        body.replace(&format!("{cursor} -> "), "ParsePos.Int -> ")
                            .replace(&format!("ByteAt({cursor})"), "ByteAt(ParsePos.Int)")
                    } else {
                        format!("ParsePos.Int -> {name}(String)")
                    };
                    bodies.push(format!(
                        "ParseStep * String => {name} {{\nParseStep -> (\n* ParseFail {{ ParseFail }}\n* ParsePos {{ {inner} }}\n)\n}}\n\n"
                    ));
                }
            }
            at += 1;
        }
        Ok(heads + &bodies.concat())
    }

    fn cursor(&self) -> &str {
        self.rule.cursor.unwrap_or("Int")
    }

    fn called(&self, at: usize) -> String {
        match at {
            0 => self.name.into(),
            1 => format!("{}Rest", self.name),
            n => format!("{}Rest{n}", self.name),
        }
    }

    fn at(&mut self, text: &[Item], after: bool) -> String {
        // The start of a whole string is no state.
        let first = usize::from(self.rule.cursor.is_none());
        let old = self.states[first..].iter().position(|s| s.0 == text);
        let old = old.map(|i| i + first);
        let at = old.unwrap_or_else(|| {
            self.states.push((text.to_vec(), false, false));
            self.states.len() - 1
        });
        let state = &mut self.states[at];
        *(if after { &mut state.2 } else { &mut state.1 }) = true;
        self.called(at)
    }

    // Read the rest from a position. What starts with another reader
    // leaves the first decision to it.
    fn go(&mut self, text: &[Item], from: &str) -> Result<String, String> {
        match text {
            [] if self.rule.cursor.is_some() => Ok(self.stop(from)),
            [Item::Call(name), rest @ ..] => {
                let facts = self.grammar.known(name)?;
                let next = self.grammar.facts(rest)?.first;
                if let Some(byte) = facts.more.intersection(&next).next() {
                    return Err(format!("byte {byte} may continue {name} or follow it"));
                }
                let callee = &self.grammar.rules[&name[..]];
                if callee.back != self.rule.back || callee.cursor != Some(self.cursor()) {
                    return Err(format!("{name} reads another way"));
                }
                let call = format!("{from} -> {name}(String)");
                if callee.fail.is_none() {
                    return self.go(rest, &call);
                }
                if self.rule.fail.is_none() {
                    return Err(format!("{name} may fail"));
                }
                if rest.is_empty() && self.rule.cursor.is_some() {
                    return Ok(call);
                }
                Ok(format!("{call} -> {}(String)", self.at(rest, true)))
            }
            _ => {
                let cast = if self.cursor() == "Int" {
                    ""
                } else {
                    " -> Position"
                };
                Ok(format!("{from}{cast} -> {}(String)", self.at(text, false)))
            }
        }
    }

    fn stop(&self, at: &str) -> String {
        match self.rule.fail {
            Some(_) => format!("{at} -> ParsePos"),
            None if at == "Int" => at.into(),
            None => format!("{at} -> {}", self.name),
        }
    }

    fn state(&mut self, text: &[Item]) -> Result<String, String> {
        let cursor = self.cursor().to_string();
        if let [Item::Call(_), ..] = text {
            return self.go(text, &cursor);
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
                )?;
                return Ok(format!(
                    "Checked(0) -> Matches(\"{word}\" -> Pattern * {cursor} -> Position * String) -> (\n* False {{ ParseFail({fail}) }}\n* True {{ {next} }}\n)"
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
        let end = self.stop(&cursor);
        let (none, other) = match self.rule.fail {
            None if stop => (end.clone(), end),
            None => return Err("a cursor alone cannot report a failure".into()),
            Some((_, fail)) if stop && self.rule.cursor.is_none() => {
                (end, format!("ParseFail({fail})"))
            }
            Some(_) if stop => (end.clone(), end),
            Some((end, fail)) => (format!("ParseFail({end})"), format!("ParseFail({fail})")),
        };
        // The only reader that could start here knows better what is wrong.
        let calls = moves.iter().filter(|m| matches!(m.1, Move::Call(_)));
        let calls = calls.collect::<Vec<_>>();
        let only = match calls[..] {
            [one] if !stop => Some(one.clone()),
            _ => None,
        };
        let mut leaves = Vec::new();
        for (set, step_by, rest) in &moves {
            let body = match step_by {
                Move::Read => self.go(rest, &format!("{cursor} -> {step}"))?,
                Move::Call(name) => self.go(&then(&[Item::Call(name.clone())], rest), &cursor)?,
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
                self.go(&then(&[Item::Call(name)], &rest), &cursor)?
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
            "String -> ByteAt({cursor}) -> (\n* None {{ {none} }}\n* Some<Byte> {{ {tree} }}\n)"
        ))
    }
}

fn ranges(set: &Bytes) -> String {
    let mut out: Vec<(u8, u8)> = Vec::new();
    for &b in set {
        match out.last_mut() {
            Some((_, end)) if *end + 1 == b => *end = b,
            _ => out.push((b, b)),
        }
    }
    let text = |(a, b): &(u8, u8)| {
        if a == b {
            a.to_string()
        } else {
            format!("{a}..{b}")
        }
    };
    out.iter().map(text).collect::<Vec<_>>().join(" + ")
}
