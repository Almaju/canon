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
    use super::shown;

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
            ("in a `*_test.can` file", "in a `*_test.can` file"),
            ("run `canon check --fix`", "run `canon check --fix`"),
        ];
        for (core, source) in said {
            assert_eq!(shown(core), source);
        }
    }
}
