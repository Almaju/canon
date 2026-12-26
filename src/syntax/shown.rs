//! What the compiler says of the core, in the words of the source.

use super::core::written;
use crate::lexer::{Scanner, Token, TokenKind};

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
    let Ok(mut tokens) = Scanner::new(text).scan_tokens() else {
        return text.to_string();
    };
    tokens.retain(|t| t.span.start < t.span.end);
    piece(text, &tokens)
}

fn piece(text: &str, tokens: &[Token]) -> String {
    let mut out = String::new();
    let mut at = tokens.first().map_or(0, |t| t.span.start);
    let mut rest = tokens;
    while let [token, next @ ..] = rest {
        out += &text[at..token.span.start];
        at = token.span.end;
        rest = next;
        let apart = text[..token.span.start].ends_with(' ') && text[at..].starts_with(' ');
        match (&token.kind, next) {
            (TokenKind::Ident, [open, inner @ ..])
                if open.kind == TokenKind::Lt && open.span.start == at =>
            {
                let end = closing(inner);
                out += &applied(&token.lexeme, &arguments(text, &inner[..end]));
                at = inner.get(end).map_or(text.len(), |t| t.span.end);
                rest = inner.get(end + 1..).unwrap_or(&[]);
            }
            (TokenKind::Ident, [caret, count, after @ ..]) if caret.kind == TokenKind::Caret => {
                let name = written(&token.lexeme);
                let times = 1..=count.lexeme.parse().unwrap_or(1);
                let each = times.map(|n: usize| format!("{name} {n}"));
                out += &each.collect::<Vec<_>>().join(" & ");
                at = count.span.end;
                rest = after;
            }
            // One of several, `Column.1`.
            (TokenKind::Ident, [dot, nth, after @ ..])
                if dot.kind == TokenKind::Dot && nth.kind == TokenKind::IntLit =>
            {
                out += &format!("{} {}", written(&token.lexeme), nth.lexeme);
                at = nth.span.end;
                rest = after;
            }
            // `canon.time.Now`, and `User.Name`, a part.
            (TokenKind::Ident, [dot, ..]) if dot.kind == TokenKind::Dot => {
                let dotted = |two: &&[Token]| matches!(two, [dot, name] if dot.kind == TokenKind::Dot && name.kind == TokenKind::Ident);
                let more = 2 * next.chunks(2).take_while(dotted).count();
                let last = next[..more].last();
                if !last.is_some_and(|name| name.lexeme.starts_with(char::is_uppercase)) {
                    out += written(&token.lexeme);
                    continue;
                };
                let applied = match &next[more..] {
                    [open, inner @ ..] if open.kind == TokenKind::Lt => closing(inner) + 2,
                    _ => 0,
                };
                let end = (more + applied).min(next.len());
                let name = piece(text, &next[more - 1..end]);
                let of = &text[token.span.start..next[more - 2].span.start];
                out += &match of.starts_with(char::is_lowercase) {
                    true => format!("{name} from {of}"),
                    false => format!("{name}({})", quoted(of)),
                };
                at = next[end - 1].span.end;
                rest = &next[end..];
            }
            (TokenKind::Ident, _) => out += written(&token.lexeme),
            (TokenKind::FatArrow, _) => out += "->",
            (TokenKind::Star, _) if apart => out += "&",
            (TokenKind::Plus, _) if apart => out += "|",
            _ => out += &text[token.span.start..at],
        }
    }
    out + &text[at..tokens.last().map_or(text.len(), |t| t.span.end.max(at))]
}

/// Where the `>` is that closes the arguments `tokens` starts with.
fn closing(tokens: &[Token]) -> usize {
    let mut depth = 0;
    let end = tokens.iter().position(|t| {
        match t.kind {
            TokenKind::Lt => depth += 1,
            TokenKind::Gt => depth -= 1,
            _ => {}
        }
        depth < 0
    });
    end.unwrap_or(tokens.len())
}

fn arguments(text: &str, tokens: &[Token]) -> Vec<String> {
    let mut depth = 0;
    let parts = tokens.split(|t| {
        match t.kind {
            TokenKind::Lt => depth += 1,
            TokenKind::Gt => depth -= 1,
            _ => {}
        }
        depth == 0 && t.kind == TokenKind::Comma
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
