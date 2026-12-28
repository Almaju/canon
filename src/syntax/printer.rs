//! The one way to write a tree.

use super::parser::json_text;
use super::tree::*;

const MAX_WIDTH: usize = 100;

/// How tightly the place a node stands in holds it: what binds less
/// takes parentheses.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Bound {
    Link,
    Compare,
    Sum,
    Product,
    Factor,
}

pub fn print(file: &File) -> String {
    let mut out = String::new();
    let mut imports: Vec<String> = file.imports.iter().map(import).collect();
    imports.sort();
    for line in &imports {
        out.push_str(line);
        out.push('\n');
    }
    let mut items: Vec<(Key, String)> = file.items.iter().map(|i| (key(i), item(i))).collect();
    items.sort();
    items.dedup();
    let mut last: Option<(u8, bool)> = None;
    for ((group, ..), text) in items {
        let long =
            text.contains('\n') || text.contains(" -> ") && group == 0 && passage_line(&text);
        let apart = match last {
            None => !imports.is_empty(),
            Some((before, was_long)) => long || was_long || before != group,
        };
        if apart {
            out.push('\n');
        }
        out.push_str(&text);
        out.push('\n');
        last = Some((group, long));
    }
    out
}

/// A type before the passages from it, the examples after all.
type Key = (u8, String, u8, String);

fn key(item: &Item) -> Key {
    match item {
        Item::Type(t) => (0, t.name.clone(), 0, String::new()),
        Item::Passage(p) => {
            let inputs = in_order(&p.inputs);
            let of = inputs.first().and_then(Node::head).unwrap_or_default();
            (0, of.to_string(), 1, header(p))
        }
        Item::Example(l, _) => (1, node(l, Bound::Link), 0, String::new()),
    }
}

fn passage_line(text: &str) -> bool {
    text.split(" = ").next().is_some_and(|l| l.contains(" -> "))
}

fn import(i: &Import) -> String {
    let mut names: Vec<&str> = i.names.iter().map(|(n, _)| &n[..]).collect();
    names.sort_unstable();
    names.dedup();
    format!("{} from {}", names.join(" & "), i.path)
}

pub fn item(item: &Item) -> String {
    match item {
        Item::Type(t) => {
            let params = match t.params.is_empty() {
                true => String::new(),
                false => format!("({})", t.params.join(" & ")),
            };
            let mut out = format!("{}{params}", t.name);
            let body = sorted(&t.body);
            let bound = match t.cond {
                Some(_) => Bound::Sum,
                None => Bound::Link,
            };
            let line = node(&body, bound);
            match out.len() + line.len() + 3 <= MAX_WIDTH {
                true => out.push_str(&format!(" = {line}")),
                false => out.push_str(&format!("\n  = {}", at(&body, bound, 4))),
            }
            if let Some(cond) = &t.cond {
                let line = node(cond, Bound::Link);
                match last_width(&out) + line.len() + 7 <= MAX_WIDTH {
                    true => out.push_str(&format!(" where {line}")),
                    false => out.push_str(&format!("\n  where {}", at(cond, Bound::Link, 2))),
                }
            }
            out
        }
        Item::Passage(p) => {
            let mut out = header(p);
            if out.len() > MAX_WIDTH {
                out = broken_header(p);
            }
            for law in laws(p, 2) {
                out.push_str("\n  ");
                out.push_str(&law);
            }
            out
        }
        Item::Example(l, r) => {
            let compares = matches!(&l.kind, Kind::Compare(_, signs) if signs[0] != Sign::Equal);
            if compares && r.head() == Some("True") {
                return at(l, Bound::Link, 0);
            }
            let left = subject(l);
            let line = format!("{} = {}", node(l, left), node(r, answer(r)));
            match line.len() <= MAX_WIDTH {
                true => line,
                false => format!("{}\n  = {}", at(l, left, 0), at(r, answer(r), 4)),
            }
        }
    }
}

fn last_width(text: &str) -> usize {
    text.len() - text.rfind('\n').map_or(0, |i| i + 1)
}

/// The parts of a type in order, which nothing else decides.
fn sorted(body: &Node) -> Node {
    let kind = match &body.kind {
        Kind::And(parts) => Kind::And(in_order(parts)),
        Kind::Or(parts) => Kind::Or(in_order(parts)),
        kind => kind.clone(),
    };
    Node::new(kind, body.span)
}

fn in_order(parts: &[Node]) -> Vec<Node> {
    let mut parts = parts.to_vec();
    parts.sort_by_cached_key(|p| match &p.kind {
        Kind::Nth(of, n) => (node(of, Bound::Sum), *n),
        _ => (node(p, Bound::Sum), 0),
    });
    parts
}

fn header_parts(p: &Passage) -> [String; 4] {
    let join = |nodes: &[Node], sign: &str| {
        let bound = if nodes.len() > 1 {
            Bound::Sum
        } else {
            Bound::Link
        };
        let nodes: Vec<_> = nodes.iter().map(|n| node(n, bound)).collect();
        nodes.join(sign)
    };
    let mut answers = p.answers.clone();
    answers[1..].sort_by_cached_key(|a| node(a, Bound::Sum));
    [
        join(&in_order(&p.inputs), " & "),
        join(&answers, " | "),
        join(&in_order(&p.world), " & "),
        join(&in_order(&p.bounds), " & "),
    ]
}

pub fn header(p: &Passage) -> String {
    let [inputs, answers, world, bounds] = header_parts(p);
    let mut out = format!("{inputs} -> {answers}");
    if !world.is_empty() {
        out.push_str(&format!(" ! {world}"));
    }
    if !bounds.is_empty() {
        out.push_str(&format!(" where {bounds}"));
    }
    out
}

fn broken_header(p: &Passage) -> String {
    let [inputs, answers, world, bounds] = header_parts(p);
    let mut out = format!("{inputs}\n    -> {answers}");
    if !world.is_empty() {
        out.push_str(&format!("\n    ! {world}"));
    }
    if !bounds.is_empty() {
        out.push_str(&format!("\n    where {bounds}"));
    }
    out
}

/// The laws in order: those that act, then the others.
fn laws(p: &Passage, indent: usize) -> Vec<String> {
    let mut laws: Vec<(bool, String)> =
        (p.laws.iter()).map(|l| (!l.acts, law(l, indent))).collect();
    laws.sort();
    laws.dedup();
    laws.into_iter().map(|(_, text)| text).collect()
}

fn law(l: &Law, indent: usize) -> String {
    let mark = if l.acts { "! " } else { "" };
    let mut line = format!("{mark}{}", node(&l.left, fact(l)));
    if let Some(right) = &l.right {
        line.push_str(&format!(" = {}", node(right, answer(right))));
    }
    if let Some(when) = &l.when {
        line.push_str(&format!(" when {}", node(when, Bound::Link)));
    }
    if indent + line.len() <= MAX_WIDTH && !line.contains('\n') {
        return line;
    }
    let mut out = format!("{mark}{}", node(&l.left, fact(l)));
    let wide = indent + out.len() > MAX_WIDTH;
    if wide {
        out = format!("{mark}{}", at(&l.left, fact(l), indent));
    }
    if let Some(right) = &l.right {
        let line = node(right, answer(right));
        if indent + last_width(&out) + line.len() + 3 <= MAX_WIDTH && !line.contains('\n') {
            out.push_str(&format!(" = {line}"));
        } else if wide || matches!(right.kind, Kind::And(_) | Kind::Or(_) | Kind::Then(_)) {
            let pad = " ".repeat(indent + 2);
            out.push_str(&format!(
                "\n{pad}= {}",
                at(right, answer(right), indent + 4)
            ));
        } else {
            out.push_str(&format!(" = {}", at(right, answer(right), indent)));
        }
    }
    if let Some(when) = &l.when {
        let pad = " ".repeat(indent + 2);
        out.push_str(&format!(
            "\n{pad}when {}",
            at(when, Bound::Link, indent + 2)
        ));
    }
    out
}

/// How tightly the right side of a law is held: `Same = (A = B)`, and
/// `Pair = (Left = "a" & Right = "b")`, whose `=` would end the answer.
fn answer(right: &Node) -> Bound {
    let compares = |n: &Node| matches!(n.kind, Kind::Compare(..) | Kind::Called(..));
    match &right.kind {
        Kind::Compare(..) => Bound::Sum,
        Kind::And(all) | Kind::Or(all) if all.iter().any(compares) => Bound::Sum,
        _ => Bound::Link,
    }
}

/// How tightly what stands before `=` is held: `(A & B) = False`.
fn subject(left: &Node) -> Bound {
    match left.kind {
        Kind::And(_) | Kind::Or(_) | Kind::Compare(..) => Bound::Sum,
        _ => Bound::Link,
    }
}

fn fact(l: &Law) -> Bound {
    // A left side is read before its `=`: a comparison there is a group.
    match l.right {
        Some(_) => subject(&l.left),
        None if matches!(l.left.kind, Kind::And(_) | Kind::Or(_)) => Bound::Sum,
        _ => Bound::Link,
    }
}

fn bound_of(n: &Node) -> Bound {
    match &n.kind {
        Kind::And(_) | Kind::Or(_) | Kind::Then(_) | Kind::With(..) | Kind::Without(..) => {
            Bound::Link
        }
        Kind::Compare(..) | Kind::Called(..) => Bound::Compare,
        Kind::Math(Operation::Product, ..) => Bound::Product,
        Kind::Math(..) => Bound::Sum,
        _ => Bound::Factor,
    }
}

/// `n` on one line, where `bound` holds it.
pub fn line(n: &Node) -> String {
    node(n, Bound::Link)
}

fn node(n: &Node, bound: Bound) -> String {
    let text = bare(n);
    match bound_of(n) < bound {
        true => format!("({text})"),
        false => text,
    }
}

fn joined(items: &[Node], sign: &str, bound: Bound) -> String {
    let items: Vec<String> = items.iter().map(|i| node(i, bound)).collect();
    items.join(sign)
}

fn bare(n: &Node) -> String {
    match &n.kind {
        Kind::Name(name) => name.clone(),
        Kind::Nth(of, which) => format!("{} {which}", bare(of)),
        Kind::Of(name, args) => {
            let args: Vec<String> = args.iter().map(|a| node(a, given(a, args.len()))).collect();
            format!("{name}({})", args.join(" & "))
        }
        Kind::Empty(of) => format!("{}()", bare(of)),
        Kind::Int(n) => n.to_string(),
        Kind::Measure(digits, unit) => format!("{digits} {unit}"),
        Kind::Float(n) => format!("{n:?}"),
        Kind::Text(pieces) => {
            let mut out = String::from("\"");
            for piece in pieces {
                match piece {
                    Piece::Raw(text) => out.push_str(&escaped(text)),
                    Piece::Hole(hole) => out.push_str(&format!("{{{}}}", line(hole))),
                }
            }
            out.push('"');
            out
        }
        Kind::Json(pieces) => pieces
            .iter()
            .map(|piece| match piece {
                Piece::Raw(text) => json_raw(text),
                Piece::Hole(hole) => json_hole(hole, line(hole)),
            })
            .collect(),
        Kind::Html(pieces) => pieces
            .iter()
            .map(|piece| match piece {
                Piece::Raw(text) => text.replace('{', "{{").replace('}', "}}"),
                Piece::Hole(hole) => format!("{{{}}}", line(hole)),
            })
            .collect(),
        Kind::Called(name, value) => format!("{name} = {}", node(value, Bound::Sum)),
        Kind::And(items) => joined(items, " & ", Bound::Compare),
        Kind::Or(items) => joined(items, " | ", Bound::Compare),
        Kind::Then(items) => joined(items, " then ", Bound::Sum),
        Kind::With(a, b) => format!("{} with {}", left_of(a), node(b, Bound::Sum)),
        Kind::Without(a, b) => format!("{} without {}", left_of(a), node(b, Bound::Sum)),
        Kind::Compare(sides, signs) => {
            let mut out = node(&sides[0], Bound::Sum);
            for (sign, side) in signs.iter().zip(&sides[1..]) {
                out.push_str(&format!(" {} {}", sign.text(), node(side, Bound::Sum)));
            }
            out
        }
        Kind::Math(operation, a, b) => {
            let (left, right) = match operation {
                Operation::Product => (Bound::Product, Bound::Factor),
                _ => (Bound::Sum, Bound::Product),
            };
            format!("{} {} {}", node(a, left), operation.text(), node(b, right))
        }
        Kind::Old(inside) => format!("old {}", node(inside, Bound::Factor)),
        Kind::New(inside) => format!("new {}", node(inside, Bound::Factor)),
        Kind::Arrow(a, b) => format!("({} -> {})", line(a), line(b)),
        Kind::Passage(p) => match one_law(p) {
            Some(right) => format!("({} = {})", header(p), node(right, Bound::Link)),
            None => at(n, Bound::Factor, 0),
        },
    }
}

/// How tightly a value given to a passage is held: `(A = B)`, whether
/// they are equal, would read as a B given as an A.
fn given(value: &Node, among: usize) -> Bound {
    match &value.kind {
        Kind::Compare(sides, signs)
            if signs[..] == [Sign::Equal] && matches!(sides[0].kind, Kind::Name(_)) =>
        {
            Bound::Sum
        }
        _ if among > 1 => Bound::Compare,
        _ => Bound::Link,
    }
}

/// `A with B with C` is read from the left.
fn left_of(n: &Node) -> String {
    match n.kind {
        Kind::With(..) | Kind::Without(..) => bare(n),
        _ => node(n, Bound::Sum),
    }
}

/// What a passage written in place answers, where it has one law.
fn one_law(p: &Passage) -> Option<&Node> {
    match &p.laws[..] {
        [law] if law.when.is_none() && !law.acts && law.left == p.answers[0] => law.right.as_ref(),
        _ => None,
    }
}

/// JSON as it is written: a brace is doubled in its texts, as in any.
fn json_raw(text: &str) -> String {
    let mut out = String::new();
    let (mut quoted, mut escaped) = (false, false);
    for c in text.chars() {
        out.push(c);
        if quoted && matches!(c, '{' | '}') {
            out.push(c);
        }
        quoted ^= c == '"' && !escaped;
        escaped = c == '\\' && !escaped;
    }
    out
}

fn json_hole(hole: &Node, text: String) -> String {
    match bound_of(hole) < Bound::Sum {
        true => format!("({text})"),
        false => text,
    }
}

fn escaped(text: &str) -> String {
    let quoted = json_text(text);
    let inside = &quoted[1..quoted.len() - 1];
    inside.replace('{', "{{").replace('}', "}}")
}

/// `n` from the column `indent`, on several lines when one is too long.
fn at(n: &Node, bound: Bound, indent: usize) -> String {
    if !matches!(&n.kind, Kind::Passage(p) if one_law(p).is_none()) {
        let text = node(n, bound);
        if indent + text.len() <= MAX_WIDTH && !text.contains('\n') {
            return text;
        }
    }
    let grouped = bound_of(n) < bound;
    let (open, close, indent) = match grouped {
        true => ("(", ")", indent + 1),
        false => ("", "", indent),
    };
    let pad = " ".repeat(indent);
    let inner = " ".repeat(indent + 2);
    let list = |items: &[Node], sign: &str, bound: Bound| {
        let mut out = at(&items[0], bound, indent + 2);
        for item in &items[1..] {
            let text = at(item, bound, indent + 3 + sign.len());
            out.push_str(&format!("\n{inner}{sign} {text}"));
        }
        out
    };
    let text = match &n.kind {
        Kind::Of(name, args) if !args.is_empty() => {
            let bound = given(&args[0], args.len());
            let only = matches!(
                &args[..],
                [Node {
                    kind: Kind::Passage(_),
                    ..
                }]
            );
            match only {
                true => format!("{name}({})", at(&args[0], bound, indent)),
                false => {
                    let mut out = format!("{name}(\n{inner}{}", at(&args[0], bound, indent + 2));
                    for arg in &args[1..] {
                        let text = at(arg, given(arg, args.len()), indent + 4);
                        out.push_str(&format!("\n{inner}& {text}"));
                    }
                    format!("{out}\n{pad})")
                }
            }
        }
        Kind::And(items) => list(items, "&", Bound::Compare),
        Kind::Or(items) => list(items, "|", Bound::Compare),
        Kind::Then(items) => list(items, "then", Bound::Sum),
        Kind::Called(name, value) => {
            format!("{name} = {}", at(value, Bound::Sum, indent))
        }
        Kind::Compare(sides, signs) => {
            let mut out = at(&sides[0], Bound::Sum, indent);
            for (sign, side) in signs.iter().zip(&sides[1..]) {
                let line = node(side, Bound::Sum);
                let used = if out.contains('\n') { 0 } else { indent } + last_width(&out);
                if used + line.len() + 4 <= MAX_WIDTH && !line.contains('\n') {
                    out.push_str(&format!(" {} {line}", sign.text()));
                } else if *sign == Sign::Equal && matches!(side.kind, Kind::Of(..) | Kind::Text(_))
                {
                    out.push_str(&format!(" = {}", at(side, Bound::Sum, indent)));
                } else {
                    let side = at(side, Bound::Sum, indent + 5);
                    out.push_str(&format!("\n{inner}{} {side}", sign.text()));
                }
            }
            out
        }
        Kind::Math(operation, a, b) => {
            let (left, right) = match operation {
                Operation::Product => (Bound::Product, Bound::Factor),
                _ => (Bound::Sum, Bound::Product),
            };
            let a = at(a, left, indent);
            format!(
                "{a}\n{inner}{} {}",
                operation.text(),
                at(b, right, indent + 4)
            )
        }
        Kind::With(a, b) | Kind::Without(a, b) => {
            let word = if matches!(n.kind, Kind::With(..)) {
                "with"
            } else {
                "without"
            };
            let bound = match a.kind {
                Kind::With(..) | Kind::Without(..) => Bound::Link,
                _ => Bound::Sum,
            };
            let a = at(a, bound, indent);
            format!(
                "{a}\n{inner}{word} {}",
                at(b, Bound::Sum, indent + 3 + word.len())
            )
        }
        Kind::Text(pieces) => {
            let mut out = String::from("\"");
            for piece in pieces {
                match piece {
                    Piece::Raw(text) => out.push_str(&escaped(text)),
                    Piece::Hole(hole) => out.push_str(&hole_at(hole, indent, &out)),
                }
            }
            out.push('"');
            out
        }
        Kind::Html(pieces) => {
            let mut out = String::new();
            for piece in pieces {
                match piece {
                    Piece::Raw(text) => out.push_str(&text.replace('{', "{{").replace('}', "}}")),
                    Piece::Hole(hole) => out.push_str(&hole_at(hole, indent, &out)),
                }
            }
            out
        }
        Kind::Passage(p) => {
            let mut out = format!("({}", header(p));
            match one_law(p) {
                Some(right) => {
                    out.push_str(&format!(
                        "\n{inner}= {}",
                        at(right, answer(right), indent + 4)
                    ));
                }
                None => {
                    for law in laws(p, indent + 2) {
                        out.push_str(&format!("\n{inner}{law}"));
                    }
                }
            }
            out.push_str(&format!("\n{pad})"));
            out
        }
        _ => bare(n),
    };
    format!("{open}{text}{close}")
}

/// `{X}`, X on a line of its own where the text before leaves no room.
fn hole_at(hole: &Node, indent: usize, before: &str) -> String {
    let text = line(hole);
    let used = if before.contains('\n') { 0 } else { indent } + last_width(before);
    // A name has nothing to break.
    let is_name = matches!(hole.kind, Kind::Name(_));
    if is_name || used + text.len() + 3 <= MAX_WIDTH && !text.contains('\n') {
        return format!("{{{text}}}");
    }
    let inner = " ".repeat(indent + 2);
    let pad = " ".repeat(indent);
    format!("{{\n{inner}{}\n{pad}}}", at(hole, Bound::Link, indent + 2))
}
