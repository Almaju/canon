//! What the compiler says of the core, in the words of the source.

use crate::names::written;

/// `message` with each piece of the core it quotes written as the source
/// writes it.
pub fn shown(message: &str) -> String {
    let pieces = message.split('`').enumerate();
    let pieces = pieces.map(|(n, piece)| match n % 2 {
        0 => piece.to_string(),
        _ => quoted(piece),
    });
    pieces.collect::<Vec<_>>().join("`")
}

/// `message` as it is read out: an `Int`.
pub fn aloud(message: &str) -> String {
    let mut out = String::new();
    let mut rest = message;
    while let Some((before, after)) = rest.split_once("a `") {
        let is_word = before.is_empty() || before.ends_with([' ', '(']);
        let is_vowel = after.starts_with(['A', 'E', 'I', 'O']);
        out += before;
        out += if is_word && is_vowel { "an `" } else { "a `" };
        rest = after;
    }
    out + rest
}

/// A piece of the core as the source writes it.
pub fn quoted(text: &str) -> String {
    match words(text) {
        Some(words) => piece(text, &words),
        None => text.to_string(),
    }
}

/// A name, a number, a text or a sign, and where it starts.
#[derive(Clone, Copy)]
struct Word<'a>(usize, &'a str);

impl Word<'_> {
    fn end(&self) -> usize {
        self.0 + self.1.len()
    }

    fn is_name(&self) -> bool {
        self.1
            .starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
    }
}

/// What `text` is made of; nothing where it is no piece of the core.
fn words(text: &str) -> Option<Vec<Word<'_>>> {
    let mut out = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        let run = |is_in: fn(char) -> bool| rest.find(|c| !is_in(c)).unwrap_or(rest.len());
        let long = match first {
            'a'..='z' | 'A'..='Z' | '_' => run(|c| c.is_ascii_alphanumeric() || c == '_'),
            '0'..='9' => run(|c| c.is_ascii_digit()),
            '"' => {
                let mut escaped = false;
                let end = rest[1..].find(|c| {
                    let is_end = c == '"' && !escaped;
                    escaped = c == '\\' && !escaped;
                    is_end
                });
                end? + 2
            }
            _ if rest.starts_with("=>") || rest.starts_with("->") => 2,
            _ if "(){}[]<>+,:?*^=.-".contains(first) => 1,
            _ => return None,
        };
        out.push(Word(text.len() - rest.len(), &rest[..long]));
        rest = rest[long..].trim_start();
    }
    Some(out)
}

fn piece(text: &str, words: &[Word]) -> String {
    let mut out = String::new();
    let mut at = words.first().map_or(0, |w| w.0);
    let mut rest = words;
    while let [word, next @ ..] = rest {
        out += &text[at..word.0];
        at = word.end();
        rest = next;
        let apart = text[..word.0].ends_with(' ') && text[at..].starts_with(' ');
        match (word.1, next) {
            (_, [Word(open, "<"), inner @ ..]) if word.is_name() && *open == at => {
                let end = closing(inner);
                out += &applied(word.1, &arguments(text, &inner[..end]));
                at = inner.get(end).map_or(text.len(), Word::end);
                rest = inner.get(end + 1..).unwrap_or(&[]);
            }
            (_, [Word(_, "^"), count, after @ ..]) if word.is_name() => {
                let name = written(word.1);
                let times = 1..=count.1.parse().unwrap_or(1);
                let each = times.map(|n: usize| format!("{name} {n}"));
                out += &each.collect::<Vec<_>>().join(" & ");
                at = count.end();
                rest = after;
            }
            // One of several, `Column.1`.
            (_, [Word(_, "."), nth, after @ ..])
                if word.is_name() && nth.1.starts_with(|c: char| c.is_ascii_digit()) =>
            {
                out += &format!("{} {}", written(word.1), nth.1);
                at = nth.end();
                rest = after;
            }
            // `canon.time.Now`, and `User.Name`, a part.
            (_, [Word(_, "."), ..]) if word.is_name() => {
                let dotted = |two: &&[Word]| matches!(two, [Word(_, "."), name] if name.is_name());
                let more = 2 * next.chunks(2).take_while(dotted).count();
                let last = next[..more].last();
                if !last.is_some_and(|name| name.1.starts_with(char::is_uppercase)) {
                    out += written(word.1);
                    continue;
                };
                let applied = match &next[more..] {
                    [Word(_, "<"), inner @ ..] => closing(inner) + 2,
                    _ => 0,
                };
                let end = (more + applied).min(next.len());
                let name = piece(text, &next[more - 1..end]);
                let of = &text[word.0..next[more - 2].0];
                out += &match of.starts_with(char::is_lowercase) {
                    true => format!("{name} from {of}"),
                    false => format!("{name}({})", quoted(of)),
                };
                at = next[end - 1].end();
                rest = &next[end..];
            }
            ("=>", _) => out += "->",
            ("*", _) if apart => out += "&",
            ("+", _) if apart => out += "|",
            (name, _) if word.is_name() => out += written(name),
            (other, _) => out += other,
        }
    }
    out + &text[at..words.last().map_or(text.len(), |w| w.end().max(at))]
}

/// Where the `>` is that closes the arguments `words` starts with.
fn closing(words: &[Word]) -> usize {
    let mut depth = 0;
    let end = words.iter().position(|w| {
        match w.1 {
            "<" => depth += 1,
            ">" => depth -= 1,
            _ => {}
        }
        depth < 0
    });
    end.unwrap_or(words.len())
}

fn arguments(text: &str, words: &[Word]) -> Vec<String> {
    let mut depth = 0;
    let parts = words.split(|w| {
        match w.1 {
            "<" => depth += 1,
            ">" => depth -= 1,
            _ => {}
        }
        depth == 0 && w.1 == ","
    });
    parts.map(|part| piece(text, part)).collect()
}

fn applied(name: &str, args: &[String]) -> String {
    match (name, args) {
        ("Option", [held]) => format!("{held} | Nothing"),
        ("Result", [held, refusal]) => format!("{held} | {refusal}"),
        _ => format!("{}({})", written(name), args.join(" & ")),
    }
}

#[cfg(test)]
mod tests {
    use super::{aloud, shown};

    #[test]
    fn a_message_speaks_the_words_of_the_source() {
        let said = [
            ("`Eq` takes `String`", "`Same` takes `Text`"),
            ("no `Int^2 => Ord`", "no `Int 1 & Int 2 -> Order`"),
            (
                "a `List<Option<Int>>`, not `Result<Int, String>`",
                "a `List(Int | Nothing)`, not `Int | Text`",
            ),
            ("write `Name * User => Tag`", "write `Name & User -> Tag`"),
            ("a `canon.time.Now`", "a `Now from canon.time`"),
            ("a `canon.Key<Int>`", "a `Key(Int) from canon`"),
            ("the `User.Eq`", "the `Same(User)`"),
            ("in a `*_test.can` file", "in a `*_test.can` file"),
            ("run `canon check --fix`", "run `canon check --fix`"),
        ];
        for (core, source) in said {
            assert_eq!(shown(core), source);
        }
        assert_eq!(aloud("a `Int`, not a `Text`"), "an `Int`, not a `Text`");
    }
}
