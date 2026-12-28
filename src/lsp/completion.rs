//! `textDocument/completion`: the names a file may write. Behind `Fee(`,
//! those a `Fee` is taken from come first: what holds one, what a passage
//! gives one for, and what one is made of.

use std::collections::BTreeMap;

use crate::written::{Declaration, Kind};

use super::handlers::BUILTINS;

/// One completion result. `label` is the text the editor inserts,
/// `detail` the line shown beside it.
#[derive(Debug)]
pub(super) struct CompletionItem {
    pub label: String,
    pub detail: String,
    /// The LSP `CompletionItemKind` numeric code.
    pub kind: u32,
}

const FUNCTION: u32 = 3;
const CLASS: u32 = 7;
const ENUM_MEMBER: u32 = 20;

/// The names to offer where `before` ends, the likeliest first; `sight`
/// gives what the file may name.
pub(super) fn completion_items(
    before: &str,
    sight: impl FnOnce() -> Vec<Declaration>,
) -> Vec<CompletionItem> {
    let Some(inside) = place(before) else {
        return Vec::new();
    };
    let items = sight();
    let mut offered: BTreeMap<&str, (String, u32)> = BTreeMap::new();
    for item in &items {
        if let Some(name) = item.defines() {
            offered.insert(name, (item.text.clone(), CLASS));
        }
    }
    for (name, says) in BUILTINS {
        let says = says.to_string();
        offered.entry(name).or_insert((says, CLASS));
    }
    for item in &items {
        let (says, kind) = match item.kind {
            Kind::Passage => (&item.header, FUNCTION),
            _ => (&item.text, ENUM_MEMBER),
        };
        for name in &item.gives {
            offered.entry(name).or_insert((says.clone(), kind));
        }
    }
    let fits: Vec<&str> = match inside {
        Some(name) => items.iter().flat_map(|item| sources(item, name)).collect(),
        None => vec![],
    };
    let items = offered.iter().map(|(name, (detail, kind))| CompletionItem {
        label: name.to_string(),
        detail: detail.split_whitespace().collect::<Vec<_>>().join(" "),
        kind: *kind,
    });
    let mut items: Vec<CompletionItem> = items.collect();
    items.sort_by_key(|item| !fits.contains(&&item.label[..]));
    items
}

/// Where `before` ends: nowhere a name goes, or, where it does, inside the
/// parentheses of which name.
fn place(before: &str) -> Option<Option<&str>> {
    let line = before.rsplit('\n').next().unwrap_or("");
    if line.contains(" from ") && !line.contains('"') {
        return None;
    }
    // What is open, and where: a text, a hole of one, a group.
    let mut open: Vec<(char, usize)> = Vec::new();
    let mut chars = before.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let in_text = open.last().is_some_and(|(c, _)| *c == '"');
        // A declaration starts at the margin, whatever the last one left open.
        if c == '\n' && chars.peek().is_some_and(|(_, c)| c.is_alphabetic()) {
            open.clear();
            continue;
        }
        match c {
            '\\' if in_text => drop(chars.next()),
            '{' if in_text && chars.peek().is_some_and(|(_, c)| *c == '{') => drop(chars.next()),
            '"' if in_text => drop(open.pop()),
            '}' | ')' if !in_text => drop(open.pop()),
            '"' | '{' => open.push((c, at)),
            '(' if !in_text => open.push((c, at)),
            _ => {}
        }
    }
    match open.last() {
        Some(('"', _)) => None,
        Some(('(', at)) => {
            let outside = &before[..*at];
            let name = outside.rfind(|c: char| !c.is_alphanumeric());
            let name = &outside[name.map_or(0, |i| i + 1)..];
            Some(Some(name).filter(|name| !name.is_empty()))
        }
        _ => Some(None),
    }
}

/// What `item` says a `name` is taken from.
fn sources<'a>(item: &'a Declaration, name: &str) -> Vec<&'a str> {
    let takes = || item.takes.iter().map(|name| &name[..]);
    match item.defines() {
        None if item.answer == name => takes().collect(),
        Some(own) if own == name => takes().collect(),
        Some(own) if takes().any(|part| part == name) => vec![own],
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::place;

    #[test]
    fn a_name_goes_anywhere_but_in_a_text_or_an_import() {
        let places = [
            ("Order -> Fee\n  Fee = ", Some(None)),
            ("Order -> Fee\n  Fee = Weight(", Some(Some("Weight"))),
            ("Order -> Fee\n  Fee = Weight(Order) + ", Some(None)),
            (
                "Order -> Fee\n  Fee = Sum(Weight(Order) & ",
                Some(Some("Sum")),
            ),
            ("Order -> Fee\n  Fee = (", Some(None)),
            ("Name -> Greeting\n  Greeting = \"hi ", None),
            ("Name -> Greeting\n  Greeting = \"\\\"{{ ", None),
            ("Name -> Greeting\n  Greeting = \"hi {", Some(None)),
            (
                "Name -> Greeting\n  Greeting = \"hi {Text(",
                Some(Some("Text")),
            ),
            ("Broken = Text(\nFee = ", Some(None)),
            ("Claude from ", None),
        ];
        for (before, expected) in places {
            assert_eq!(place(before), expected, "{before:?}");
        }
    }
}
