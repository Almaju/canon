//! A source file's tree, read from its text. A line that starts further
//! right than the law it follows continues it.

use super::tree::*;
use crate::error::{CanonError, Result, Span};

/// Past this many groups inside one another, reading stops with an error
/// rather than with the stack.
const MAX_DEPTH: usize = 200;

pub struct Parser<'a> {
    text: &'a str,
    file: u32,
    at: usize,
    line: u32,
    /// Where the current line starts.
    start: usize,
    /// A token that opens a line at this column or before ends what is
    /// being read.
    margin: usize,
    depth: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Token<'a> {
    Name(&'a str),
    Number(&'a str),
    Sign(&'a str),
    Quote,
    End,
}

const WORDS: [&str; 8] = [
    "from", "new", "old", "then", "when", "where", "with", "without",
];

const SIGNS: [&str; 22] = [
    "->", "<=", ">=", "!=", "=", "<", ">", "(", ")", "!", "+", "-", "*", "{", "}", "[", "]", ":",
    ",", "&", "|", ".",
];

pub fn parse(text: &str, file: u32) -> Result<File> {
    let (file, mut errors) = parse_all(text, file);
    match errors.is_empty() {
        true => Ok(file),
        false => Err(errors.remove(0)),
    }
}

/// The file with every declaration that reads, and what is wrong with
/// the others.
pub fn parse_all(text: &str, file: u32) -> (File, Vec<CanonError>) {
    let mut parser = Parser::new(text, file);
    let mut found = File::default();
    let mut errors = Vec::new();
    loop {
        parser.margin = 0;
        if parser.peek() == Token::End {
            return (found, errors);
        }
        let at = parser.at_token();
        if let Err(error) = parser.item(&mut found) {
            errors.push(error);
            parser.skip_item(at);
        }
    }
}

impl<'a> Parser<'a> {
    pub fn new(text: &'a str, file: u32) -> Self {
        Parser {
            text,
            file,
            at: 0,
            line: 1,
            start: 0,
            margin: 0,
            depth: 0,
        }
    }

    // Tokens

    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    /// Moves past blanks, and says whether a line was ended on the way.
    fn blanks(&mut self) -> bool {
        let line = self.line;
        while let Some(c) = self.rest().chars().next() {
            match c {
                '\n' => {
                    self.at += 1;
                    self.line += 1;
                    self.start = self.at;
                }
                c if c.is_whitespace() => self.at += c.len_utf8(),
                _ => break,
            }
        }
        self.line > line
    }

    fn column(&self) -> usize {
        self.at - self.start + 1
    }

    fn at_token(&mut self) -> usize {
        self.blanks();
        self.at
    }

    fn peek(&mut self) -> Token<'a> {
        let (at, line, start) = (self.at, self.line, self.start);
        let opens = self.blanks();
        // What closes a group may stand under the line that opens it.
        let closes = self.rest().starts_with([')', ']', '}']);
        let ends = opens && self.column() <= self.margin && !closes;
        let token = if ends { Token::End } else { self.token() };
        (self.at, self.line, self.start) = (at, line, start);
        token
    }

    fn token(&self) -> Token<'a> {
        let rest = self.rest();
        let Some(first) = rest.chars().next() else {
            return Token::End;
        };
        let run = |more: fn(char) -> bool| {
            let end = rest.find(|c: char| !more(c)).unwrap_or(rest.len());
            &rest[..end]
        };
        if first.is_ascii_digit() {
            let whole = run(|c| c.is_ascii_digit());
            let after = &rest[whole.len()..];
            let part = after.strip_prefix('.').unwrap_or("");
            let part = part.len() - part.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            let mut end = whole.len() + if part > 0 { part + 1 } else { 0 };
            let power = rest[end..].strip_prefix('e').unwrap_or("");
            let digits = power.strip_prefix('-').unwrap_or(power);
            let digits = digits.len()
                - digits
                    .trim_start_matches(|c: char| c.is_ascii_digit())
                    .len();
            if digits > 0 {
                end += 1 + digits + usize::from(power.starts_with('-'));
            }
            return Token::Number(&rest[..end]);
        }
        if first.is_alphabetic() {
            return Token::Name(run(|c| c.is_alphanumeric()));
        }
        if first == '"' {
            return Token::Quote;
        }
        let sign = SIGNS.iter().find(|s| rest.starts_with(**s));
        Token::Sign(sign.copied().unwrap_or(&rest[..first.len_utf8()]))
    }

    fn next(&mut self) -> (Token<'a>, Span) {
        let token = self.peek();
        if token != Token::End {
            self.blanks();
        }
        let len = match token {
            Token::Name(t) | Token::Number(t) | Token::Sign(t) => t.len(),
            Token::Quote => 1,
            Token::End => 0,
        };
        let span = self.span_from(self.at, len);
        self.at += len;
        (token, span)
    }

    fn span_from(&self, at: usize, len: usize) -> Span {
        let column = self.text[self.start.min(at)..at].chars().count() as u32 + 1;
        Span::new(at, at + len, self.line, column).with_file(self.file)
    }

    fn sees(&mut self, sign: &str) -> bool {
        match self.peek() {
            Token::Sign(s) => s == sign,
            Token::Name(n) => n == sign,
            _ => false,
        }
    }

    fn takes(&mut self, sign: &str) -> bool {
        let seen = self.sees(sign);
        if seen {
            self.next();
        }
        seen
    }

    fn wants(&mut self, sign: &str) -> Result<()> {
        match self.takes(sign) {
            true => Ok(()),
            false => Err(self.unexpected(&format!("`{sign}`"))),
        }
    }

    fn unexpected(&mut self, wanted: &str) -> CanonError {
        let is_comment = self.text[self.at..].trim_start().starts_with(['#', '/']);
        let (token, span) = self.next();
        if is_comment {
            return CanonError::ParseError {
                message: "there are no comments: a law or an example says it".to_string(),
                span,
            };
        }
        let found = match token {
            Token::Name(t) | Token::Number(t) | Token::Sign(t) => format!("`{t}`"),
            Token::Quote => "a text".to_string(),
            Token::End => "the end of the line".to_string(),
        };
        CanonError::ParseError {
            message: format!("expected {wanted}, found {found}"),
            span,
        }
    }

    fn error<T>(&self, message: impl Into<String>, span: Span) -> Result<T> {
        Err(CanonError::ParseError {
            message: message.into(),
            span,
        })
    }

    fn here(&mut self) -> Span {
        let (at, line, start) = (self.at, self.line, self.start);
        self.blanks();
        let span = self.span_from(self.at, 0);
        (self.at, self.line, self.start) = (at, line, start);
        span
    }

    /// From where `from` starts to the last sign read.
    fn since(&self, from: Span) -> Span {
        Span {
            end: self.at,
            ..from
        }
    }

    // Declarations

    fn skip_item(&mut self, from: usize) {
        self.at = self.at.max(from + 1).min(self.text.len());
        while !self.text.is_char_boundary(self.at) {
            self.at += 1;
        }
        while let Some(end) = self.rest().find('\n') {
            self.at += end + 1;
            self.line += 1;
            self.start = self.at;
            if !self.rest().starts_with([' ', '\n']) {
                return;
            }
        }
        self.at = self.text.len();
    }

    fn item(&mut self, file: &mut File) -> Result<()> {
        self.blanks();
        let from = self.here();
        if self.column() > 1 {
            return self.error("a law stands under the passage it speaks of", from);
        }
        self.margin = 3;
        let line = self.rest().lines().next().unwrap_or("");
        if line.contains(" from ") && !line.contains('"') {
            let import = self.import()?;
            if !file.items.is_empty() {
                return self.error("a file's imports come before its declarations", from);
            }
            file.imports.push(import);
            return self.ends();
        }
        let start = (self.at, self.line, self.start);
        let left = self.link(Self::sum)?;
        if self.is_fact(&left) {
            // `1 < 2`, an example that is a fact.
            (self.at, self.line, self.start) = start;
            self.margin = 1;
            let fact = self.condition()?;
            let is_true = Node::name("True", fact.span);
            file.items.push(Item::Example(fact, is_true));
            return self.ends();
        }
        if self.sees("->") {
            let mut passage = self.header(left, from)?;
            self.margin = 0;
            while self.blanks() && self.column() == 3 {
                self.margin = 3;
                passage.laws.push(self.law()?);
                self.ends()?;
                self.margin = 0;
            }
            if self.at < self.text.len() && self.column() > 1 {
                let at = self.here();
                return self.error("a law starts two spaces in", at);
            }
            passage.span = self.since(from);
            in_words(&mut passage);
            file.items.push(Item::Passage(passage));
            return Ok(());
        }
        self.margin = 1;
        self.wants("=")?;
        let named = match &left.kind {
            Kind::Name(name) => Some((name.clone(), vec![])),
            Kind::Of(name, args) if !args.is_empty() && args.iter().all(Node::is_any) => {
                let params = args.iter().filter_map(|a| a.head()).map(str::to_string);
                Some((name.clone(), params.collect()))
            }
            _ => None,
        };
        let Some((name, params)) = named else {
            let right = self.value()?;
            file.items.push(Item::Example(left, right));
            return self.ends();
        };
        let body = self.link(Self::sum)?;
        let body = self.arrow(body)?;
        let cond = match self.takes("where") {
            true => Some(self.condition()?),
            false => None,
        };
        file.items.push(Item::Type(Type {
            name,
            params,
            body,
            cond,
            units: vec![],
            span: self.since(from),
        }));
        self.ends()
    }

    fn ends(&mut self) -> Result<()> {
        match self.peek() {
            Token::End => Ok(()),
            _ => Err(self.unexpected("the end of the line")),
        }
    }

    fn import(&mut self) -> Result<Import> {
        let mut names = Vec::new();
        loop {
            match self.next() {
                (Token::Name(name), span) => names.push((name.to_string(), span)),
                (_, span) => return self.error("expected a name to import", span),
            }
            if !self.takes("&") {
                break;
            }
        }
        self.wants("from")?;
        self.blanks();
        let rest = self.rest();
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        self.at += end;
        Ok(Import {
            names,
            path: rest[..end].to_string(),
        })
    }

    /// `Order -> Fee | TooHeavy ! Clock where …`, its left side read.
    fn header(&mut self, inputs: Node, from: Span) -> Result<Passage> {
        self.wants("->")?;
        let answers = self.link(Self::sum)?;
        let world = match self.takes("!") {
            true => flat_and(self.link(Self::sum)?),
            false => vec![],
        };
        let bounds = match self.takes("where") {
            true => flat_and(self.condition()?),
            false => vec![],
        };
        Ok(Passage {
            inputs: flat_and(inputs),
            answers: match answers.kind {
                Kind::Or(answers) => answers,
                kind => vec![Node { kind, ..answers }],
            },
            world,
            bounds,
            laws: vec![],
            operation: None,
            span: self.since(from),
        })
    }

    fn law(&mut self) -> Result<Law> {
        let from = self.here();
        let acts = self.takes("!");
        let left = self.fact()?;
        // `A <= B` is a fact of its own, `A = B` has two sides.
        let right = match self.takes("=") {
            true => Some(self.value()?),
            false => None,
        };
        let when = match self.takes("when") {
            true => Some(self.condition()?),
            false => None,
        };
        Ok(Law {
            acts,
            left,
            right,
            when,
            span: self.since(from),
        })
    }

    /// The left side of a law: all of it, for a law without `=`.
    fn fact(&mut self) -> Result<Node> {
        let from = (self.at, self.line, self.start);
        let left = self.link(Self::sum)?;
        if !self.is_fact(&left) {
            return Ok(left);
        }
        (self.at, self.line, self.start) = from;
        self.condition()
    }

    /// Whether `left` starts a fact, and not what a value is: `A < B`, and
    /// `A & B = C`, where `=` is about B alone.
    fn is_fact(&mut self, left: &Node) -> bool {
        let several = matches!(left.kind, Kind::And(_) | Kind::Or(_))
            && self.text.as_bytes()[left.span.start] != b'(';
        match self.peek() {
            Token::Sign("<" | "<=" | ">" | ">=" | "!=") => true,
            Token::Sign("=") => several,
            _ => false,
        }
    }

    /// The right side of a law.
    fn value(&mut self) -> Result<Node> {
        let from = self.here();
        let first = self.link(Self::sum)?;
        self.compared(first, from, Self::sum)
    }

    // Nodes

    fn nest<T>(&mut self, read: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            let span = self.here();
            return self.error(
                format!("nested too deeply (limit: {MAX_DEPTH} levels)"),
                span,
            );
        }
        let read = read(self);
        self.depth -= 1;
        read
    }

    /// Elements joined by one word or sign: two of them need parentheses.
    fn link(&mut self, element: fn(&mut Self) -> Result<Node>) -> Result<Node> {
        let from = self.here();
        let mut items = vec![element(self)?];
        let mut link = None;
        while let Token::Name(word @ ("then" | "with" | "without"))
        | Token::Sign(word @ ("&" | "|")) = self.peek()
        {
            let (_, span) = self.next();
            if link.is_some_and(|l| l != word) {
                let link = link.unwrap_or_default();
                return self.error(
                    format!("`{link}` and `{word}` in one group: one of them needs parentheses"),
                    span,
                );
            }
            link = Some(word);
            items.push(element(self)?);
        }
        let span = self.since(from);
        let kind = match link {
            None => return Ok(items.remove(0)),
            Some("&") => {
                let mut items = ranged(items);
                match items.len() {
                    1 => {
                        return Ok(Node {
                            span,
                            ..items.remove(0)
                        })
                    }
                    _ => Kind::And(items),
                }
            }
            Some("|") => Kind::Or(items),
            Some("then") => Kind::Then(items),
            Some(word) => {
                let mut items = items.into_iter();
                let first = items.next().unwrap();
                return Ok(items.fold(first, |a, b| {
                    let kind = match word {
                        "with" => Kind::With(Box::new(a), Box::new(called(b))),
                        _ => Kind::Without(Box::new(a), Box::new(b)),
                    };
                    Node::new(kind, span)
                }));
            }
        };
        Ok(Node::new(kind, span))
    }

    /// `Name = X` among the values given to a passage: X, as a Name. In
    /// parentheses it is whether they are equal.
    fn as_called(&self, node: Node) -> Node {
        match self.text.as_bytes()[node.span.start] {
            b'(' => node,
            _ => called(node),
        }
    }

    fn condition(&mut self) -> Result<Node> {
        Ok(asserted(self.link(Self::comparison)?))
    }

    fn comparison(&mut self) -> Result<Node> {
        let from = self.here();
        let first = self.sum()?;
        self.compared(first, from, Self::sum)
    }

    fn compared(
        &mut self,
        first: Node,
        from: Span,
        side: fn(&mut Self) -> Result<Node>,
    ) -> Result<Node> {
        let mut sides = vec![first];
        let mut signs = Vec::new();
        loop {
            let sign = match self.peek() {
                Token::Sign("=") => Sign::Equal,
                Token::Sign(">") => Sign::Greater,
                Token::Sign(">=") => Sign::GreaterOrEqual,
                Token::Sign("<") => Sign::Less,
                Token::Sign("<=") => Sign::LessOrEqual,
                Token::Sign("!=") => Sign::NotEqual,
                _ => break,
            };
            self.next();
            signs.push(sign);
            sides.push(side(self)?);
        }
        if signs.is_empty() {
            return Ok(sides.remove(0));
        }
        Ok(Node::new(Kind::Compare(sides, signs), self.since(from)))
    }

    fn sum(&mut self) -> Result<Node> {
        let from = self.here();
        let mut left = self.product()?;
        loop {
            let operation = match self.peek() {
                Token::Sign("+") => Operation::Sum,
                Token::Sign("-") => Operation::Difference,
                _ => return Ok(left),
            };
            self.next();
            let right = self.product()?;
            let kind = Kind::Math(operation, Box::new(left), Box::new(right));
            left = Node::new(kind, self.since(from));
        }
    }

    fn product(&mut self) -> Result<Node> {
        let from = self.here();
        let mut left = self.factor()?;
        while self.takes("*") {
            let right = self.factor()?;
            let kind = Kind::Math(Operation::Product, Box::new(left), Box::new(right));
            left = Node::new(kind, self.since(from));
        }
        Ok(left)
    }

    fn factor(&mut self) -> Result<Node> {
        self.nest(Self::factor_inside)
    }

    fn factor_inside(&mut self) -> Result<Node> {
        let from = self.here();
        match self.peek() {
            Token::Sign("(") => {
                self.next();
                let mut group = self.group()?;
                self.wants(")")?;
                // `(A = 1 & B = 2)` gives values; with `B > 2`, or a choice
                // between facts, it is a condition.
                if let Kind::And(parts) = &group.kind {
                    let given: Vec<_> = { parts.iter() }
                        .map(|p| self.as_called(p.clone()))
                        .collect();
                    if !given
                        .iter()
                        .any(|p| matches!(p.kind, Kind::Compare(..) | Kind::Or(_)))
                    {
                        group.kind = Kind::And(given);
                    }
                }
                Ok(Node {
                    span: self.since(from),
                    ..group
                })
            }
            Token::Sign("-") => {
                self.next();
                let Token::Number(digits) = self.peek() else {
                    return Err(self.unexpected("a number"));
                };
                self.next();
                self.number(&format!("-{digits}"), from)
            }
            Token::Number(digits) => {
                self.next();
                self.number(digits, from)
            }
            Token::Quote => {
                self.next();
                let pieces = self.quoted()?;
                Ok(Node::new(Kind::Text(pieces), self.since(from)))
            }
            Token::Sign("{" | "[") => self.json(),
            Token::Sign("<") => self.html(),
            Token::Name(word @ ("new" | "old")) => {
                self.next();
                let inside = Box::new(self.factor()?);
                let kind = match word {
                    "new" => Kind::New(inside),
                    _ => Kind::Old(inside),
                };
                Ok(Node::new(kind, self.since(from)))
            }
            Token::Name(name) if !WORDS.contains(&name) => {
                self.next();
                self.named(name, from)
            }
            _ => Err(self.unexpected("a name or a value")),
        }
    }

    fn named(&mut self, name: &str, from: Span) -> Result<Node> {
        let mut named = Node::name(name, self.since(from));
        // `X(Y)` is written in one piece, and so is `Ticket 2`.
        if self.rest().starts_with('(') {
            self.at += 1;
            let args = match self.sees(")") {
                true => vec![],
                false => flat_and(self.group()?)
                    .into_iter()
                    .map(|n| self.as_called(n))
                    .collect(),
            };
            self.wants(")")?;
            let given = !args.is_empty();
            named = Node::new(Kind::Of(name.to_string(), args), self.since(from));
            if given && self.rest().starts_with("()") {
                self.at += 2;
                return Ok(Node::new(Kind::Empty(Box::new(named)), self.since(from)));
            }
        }
        let after = self.rest().strip_prefix(' ').unwrap_or("");
        let digits = after.len() - after.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if let Ok(which) = after[..digits].parse() {
            self.at += 1 + digits;
            named = Node::new(Kind::Nth(Box::new(named), which), self.since(from));
        }
        Ok(named)
    }

    fn number(&mut self, digits: &str, from: Span) -> Result<Node> {
        if let Some(unit) = self.unit() {
            self.at += 1 + unit.len();
            let kind = Kind::Measure(digits.to_string(), unit.to_string());
            return Ok(Node::new(kind, self.since(from)));
        }
        let span = self.since(from);
        let kind = match digits.contains(['.', 'e']) {
            true => digits.parse().map(Kind::Float).ok(),
            false => digits.parse().map(Kind::Int).ok(),
        };
        match kind {
            Some(kind) => Ok(Node::new(kind, span)),
            None => self.error(format!("`{digits}` does not fit a number"), span),
        }
    }

    /// The unit after a number: `kg` or `€`, one space away.
    fn unit(&self) -> Option<&'a str> {
        let after = self.rest().strip_prefix(' ')?;
        let is_sign = |c: char| matches!(c, '$' | '%') || !c.is_ascii();
        let is_part = |c: char| c.is_ascii_alphanumeric() || is_sign(c);
        let end = after.find(|c| !is_part(c)).unwrap_or(after.len());
        let unit = &after[..end];
        let is_one = unit.starts_with(|c: char| c.is_ascii_lowercase() || is_sign(c));
        (is_one && !WORDS.contains(&unit)).then_some(unit)
    }

    /// What stands between parentheses.
    fn group(&mut self) -> Result<Node> {
        let from = self.here();
        let margin = std::mem::replace(&mut self.margin, 0);
        let inside = self.link(Self::comparison)?;
        let group = match self.sees("->") {
            true => self.passage(inside, from),
            false => Ok(inside),
        };
        self.margin = margin;
        group
    }

    fn arrow(&mut self, left: Node) -> Result<Node> {
        if !self.takes("->") {
            return Ok(left);
        }
        let right = self.link(Self::sum)?;
        let span = Span {
            end: right.span.end,
            ..left.span
        };
        Ok(Node::new(
            Kind::Arrow(Box::new(left), Box::new(right)),
            span,
        ))
    }

    /// `(Entry -> Key = Key(Entry))`, or with its laws on lines of their
    /// own when they are several.
    fn passage(&mut self, left: Node, from: Span) -> Result<Node> {
        self.margin = usize::MAX;
        let mut passage = self.header(left.clone(), from)?;
        let span = passage.span;
        self.margin = 0;
        if self.takes("=") {
            let right = self.link(Self::comparison)?;
            passage.laws.push(Law {
                acts: false,
                left: passage.answers[0].clone(),
                right: Some(right),
                when: None,
                span,
            });
        }
        while !self.sees(")") {
            self.blanks();
            self.margin = self.column();
            passage.laws.push(self.law()?);
            self.margin = 0;
        }
        if passage.laws.is_empty() {
            let answer = match passage.answers.len() {
                1 => passage.answers.remove(0),
                _ => Node::new(Kind::Or(passage.answers), span),
            };
            return Ok(Node::new(
                Kind::Arrow(Box::new(left), Box::new(answer)),
                span,
            ));
        }
        Ok(Node::new(
            Kind::Passage(Box::new(passage)),
            self.since(from),
        ))
    }

    // Texts

    fn hole(&mut self) -> Result<Node> {
        let margin = std::mem::replace(&mut self.margin, 0);
        let inside = self.link(Self::comparison)?;
        self.margin = margin;
        self.wants("}")?;
        Ok(inside)
    }

    /// The next character, read as it is.
    fn char(&mut self) -> Option<char> {
        let c = self.rest().chars().next()?;
        self.at += c.len_utf8();
        if c == '\n' {
            self.line += 1;
            self.start = self.at;
        }
        Some(c)
    }

    fn unended<T>(&self, what: &str, from: Span) -> Result<T> {
        self.error(format!("this {what} has no end"), from)
    }

    /// A text, its first quote read: `{X}` is a hole, `{{` a brace.
    fn quoted(&mut self) -> Result<Vec<Piece>> {
        let from = self.span_from(self.at - 1, 1);
        let mut pieces = Vec::new();
        let mut raw = String::new();
        loop {
            let at = self.at;
            let Some(c) = self.char() else {
                return self.unended("text", from);
            };
            match c {
                '"' => break,
                '\n' => return self.unended("text", from),
                '{' | '}' if self.rest().starts_with(c) => {
                    self.char();
                    raw.push(c);
                }
                '{' => {
                    if !raw.is_empty() {
                        pieces.push(Piece::Raw(std::mem::take(&mut raw)));
                    }
                    pieces.push(Piece::Hole(self.hole()?));
                }
                '}' => {
                    let span = self.span_from(at, 1);
                    return self.error("a brace in a text is written twice, `}}`", span);
                }
                '\\' => raw.push(self.escape(at)?),
                c => raw.push(c),
            }
        }
        if !raw.is_empty() {
            pieces.push(Piece::Raw(raw));
        }
        Ok(pieces)
    }

    fn escape(&mut self, at: usize) -> Result<char> {
        let escaped = match self.char() {
            Some('n') => '\n',
            Some('r') => '\r',
            Some('t') => '\t',
            Some('0') => '\0',
            Some(c @ ('"' | '\\')) => c,
            Some('u') => {
                let digits = self.rest().get(..4).unwrap_or("");
                self.at += digits.len();
                let code = u32::from_str_radix(digits, 16).ok();
                match code.and_then(char::from_u32) {
                    Some(c) => c,
                    None => {
                        return self
                            .error("`\\u` takes four hexadecimal digits", self.span_from(at, 1))
                    }
                }
            }
            _ => {
                return self.error(
                    "this escape is none of `\\\"`, `\\\\`, `\\n`, `\\r`, `\\t` and `\\u`",
                    self.span_from(at, 1),
                )
            }
        };
        Ok(escaped)
    }

    /// JSON as it is written, a type or an expression standing for its
    /// value.
    fn json(&mut self) -> Result<Node> {
        let from = self.here();
        let margin = std::mem::replace(&mut self.margin, 0);
        let mut pieces = Vec::new();
        self.json_value(&mut pieces)?;
        self.margin = margin;
        Ok(Node::new(Kind::Json(pieces), self.since(from)))
    }

    fn json_value(&mut self, pieces: &mut Vec<Piece>) -> Result<()> {
        let from = self.here();
        match self.peek() {
            Token::Sign(open @ ("{" | "[")) => {
                self.next();
                let close = if open == "{" { "}" } else { "]" };
                raw(pieces, open);
                while !self.sees(close) {
                    if open == "{" {
                        if self.peek() != Token::Quote {
                            return Err(self.unexpected("a key"));
                        }
                        self.json_value(pieces)?;
                        self.wants(":")?;
                        raw(pieces, ":");
                    }
                    self.json_value(pieces)?;
                    if self.sees(close) {
                        break;
                    }
                    self.wants(",")?;
                    raw(pieces, ",");
                }
                self.next();
                raw(pieces, close);
            }
            Token::Quote => {
                self.next();
                let text = self.quoted()?;
                match &text[..] {
                    [] => raw(pieces, "\"\""),
                    [Piece::Raw(text)] => raw(pieces, &json_text(text)),
                    _ => pieces.push(Piece::Hole(Node::new(Kind::Text(text), self.since(from)))),
                }
            }
            Token::Name(word @ ("true" | "false" | "null")) => {
                self.next();
                raw(pieces, word);
            }
            Token::Number(_) | Token::Sign("-") => match self.sum()?.kind {
                Kind::Int(n) => raw(pieces, &n.to_string()),
                Kind::Float(n) => raw(pieces, &format!("{n:?}")),
                kind => pieces.push(Piece::Hole(Node::new(kind, self.since(from)))),
            },
            _ => {
                let value = self.link(Self::sum)?;
                pieces.push(Piece::Hole(value));
            }
        }
        Ok(())
    }

    /// HTML as it is written, from its first `<` to the tag that closes
    /// it.
    fn html(&mut self) -> Result<Node> {
        let from = self.here();
        self.blanks();
        let mut pieces = Vec::new();
        let mut text = String::new();
        let mut open = 0;
        loop {
            let rest = self.rest();
            if rest.is_empty() {
                return self.unended("element", from);
            }
            if let Some(brace) = brace(rest) {
                self.at += 2;
                text.push_str(brace);
            } else if rest.starts_with('{') {
                self.at += 1;
                if !text.is_empty() {
                    pieces.push(Piece::Raw(std::mem::take(&mut text)));
                }
                pieces.push(Piece::Hole(self.hole()?));
            } else if rest.starts_with("</") {
                open -= 1;
                while let Some(c) = self.char() {
                    text.push(c);
                    if c == '>' {
                        break;
                    }
                }
                if open == 0 {
                    break;
                }
            } else if rest.starts_with('<') && rest[1..].starts_with(|c: char| c.is_alphabetic()) {
                let tag: String = rest[1..]
                    .chars()
                    .take_while(|c| c.is_alphanumeric())
                    .collect();
                let closes = self.html_tag(&mut text, &mut pieces, from)?;
                if !closes && !VOID.contains(&&tag[..]) {
                    open += 1;
                }
                if open == 0 {
                    break;
                }
            } else if let Some(c) = self.char() {
                text.push(c);
            }
        }
        if !text.is_empty() {
            pieces.push(Piece::Raw(text));
        }
        Ok(Node::new(Kind::Html(pieces), self.since(from)))
    }

    /// An opening tag, and whether it closes itself.
    fn html_tag(&mut self, text: &mut String, pieces: &mut Vec<Piece>, from: Span) -> Result<bool> {
        let mut quoted = false;
        loop {
            let rest = self.rest();
            if let Some(brace) = brace(rest) {
                self.at += 2;
                text.push_str(brace);
                continue;
            }
            if rest.starts_with('{') {
                self.at += 1;
                pieces.push(Piece::Raw(std::mem::take(text)));
                pieces.push(Piece::Hole(self.hole()?));
                continue;
            }
            let Some(c) = self.char() else {
                return self.unended("tag", from);
            };
            text.push(c);
            match c {
                '"' => quoted = !quoted,
                '>' if !quoted => return Ok(text.ends_with("/>")),
                _ => {}
            }
        }
    }
}

/// The elements that hold nothing, and that nothing closes.
const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// The brace that `{{` or `}}` stands for, at the start of `rest`.
fn brace(rest: &str) -> Option<&str> {
    ["{{", "}}"]
        .iter()
        .any(|two| rest.starts_with(two))
        .then(|| &rest[..1])
}

fn raw(pieces: &mut Vec<Piece>, text: &str) {
    match pieces.last_mut() {
        Some(Piece::Raw(last)) => last.push_str(text),
        _ => pieces.push(Piece::Raw(text.to_string())),
    }
}

/// `text` as JSON writes it.
pub fn json_text(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `X >= 0 & X <= 9` as the one way to write it, `0 <= X <= 9`.
fn ranged(items: Vec<Node>) -> Vec<Node> {
    let mut out: Vec<Node> = Vec::new();
    for item in items {
        match out.iter_mut().find_map(|o| Some((range(o, &item)?, o))) {
            Some((range, first)) => first.kind = range,
            None => out.push(item),
        }
    }
    out
}

/// What lies between the bounds two comparisons set, if they share it
/// and nothing else: `A <= B & B <= A` says that they are equal.
fn range(a: &Node, b: &Node) -> Option<Kind> {
    let (low, over, a_high) = rising(a)?;
    let (b_low, under, high) = rising(b)?;
    let chain = |low: &Node, signs, mid: &Node, high: &Node| {
        let sides = vec![low.clone(), mid.clone(), high.clone()];
        Kind::Compare(sides, signs)
    };
    if a_high == b_low && low != high {
        Some(chain(low, vec![over, under], a_high, high))
    } else if low == high && a_high != b_low {
        Some(chain(b_low, vec![under, over], low, a_high))
    } else {
        None
    }
}

/// `A < B` or `B > A`, from the lower side.
fn rising(node: &Node) -> Option<(&Node, Sign, &Node)> {
    match &node.kind {
        Kind::Compare(sides, signs) => match (&sides[..], &signs[..]) {
            ([a, b], [sign @ (Sign::Less | Sign::LessOrEqual)]) => Some((a, *sign, b)),
            ([a, b], [sign @ (Sign::Greater | Sign::GreaterOrEqual)]) => {
                Some((b, sign.turned(), a))
            }
            _ => None,
        },
        _ => None,
    }
}

/// `Run -> 0 | 1`, by exit codes, is said by what the program answers:
/// `Run -> Nothing | Text`.
fn in_words(p: &mut Passage) {
    let is_run = matches!(&p.inputs[..], [one] if one.head() == Some("Run"));
    if !is_run || p.answers[0].kind != Kind::Int(0) {
        return;
    }
    let laws = p.laws.iter_mut().map(|law| &mut law.left);
    for node in p.answers.iter_mut().chain(laws) {
        match node.kind {
            Kind::Int(0) => node.kind = Kind::Name("Nothing".to_string()),
            Kind::Int(1) => node.kind = Kind::Name("Text".to_string()),
            _ => {}
        }
    }
}

/// The parts of `A & B`, or `A` alone.
pub fn flat_and(node: Node) -> Vec<Node> {
    match node.kind {
        Kind::And(parts) => parts,
        kind => vec![Node { kind, ..node }],
    }
}

/// `(A = 1 & B > 2)` where it holds or not: `A = 1` compares there.
pub fn asserted(node: Node) -> Node {
    let each = |all: Vec<Node>| all.into_iter().map(asserted).collect();
    let kind = match node.kind {
        Kind::And(all) => Kind::And(each(all)),
        Kind::Or(all) => Kind::Or(each(all)),
        Kind::Called(name, value) => {
            let name = Node::name(&name, node.span);
            Kind::Compare(vec![name, *value], vec![Sign::Equal])
        }
        kind => kind,
    };
    Node { kind, ..node }
}

/// `Name = value` as the value under that name.
fn called(node: Node) -> Node {
    match &node.kind {
        Kind::Compare(sides, signs) => match (&sides[..], &signs[..]) {
            (
                [Node {
                    kind: Kind::Name(name),
                    ..
                }, value],
                [Sign::Equal],
            ) => {
                let called = Kind::Called(name.clone(), Box::new(value.clone()));
                Node::new(called, node.span)
            }
            _ => node,
        },
        _ => node,
    }
}
