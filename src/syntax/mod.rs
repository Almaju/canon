//! The source a person writes, and the core the rest of the compiler
//! reads it as.

mod addresses;
mod cases;
mod core;
pub mod elaborate;
mod given;
mod layout;
pub mod parser;
pub mod printer;
mod shown;
mod spans;
mod tables;
pub mod tree;
pub mod types;
mod units;

#[allow(unused_imports)]
pub use self::core::{name as core_name, written};
#[allow(unused_imports)]
pub use layout::{format, format_error, format_with_imports};
#[allow(unused_imports)]
pub use shown::{aloud, quoted, shown};

use crate::ast;
use crate::error::{Result, Span, SOURCE};
use tree::{File, Item};

/// A source as the core writes it, and where each piece comes from.
#[derive(Clone)]
pub struct Core {
    pub text: String,
    spans: Vec<(usize, usize, Span)>,
}

/// The core of the source `text`, the declarations of a name being those
/// `find` gives.
pub fn core(text: &str, file: u32, find: &dyn Fn(&str) -> Vec<Item>) -> Result<Core> {
    let mut tree = parsed(text, file)?;
    let made = std::cell::RefCell::new(vec![]);
    let read = tree.clone();
    let find = |name: &str| {
        let mut own = declaring(&read, name);
        own.extend(made_of(&made.borrow(), name));
        own.extend(find(name));
        own
    };
    let env = types::Env::new(find);
    let plain = |error: crate::error::CanonError| error.reworded(addresses::plain);
    addresses::declare(&tree, &env, &made).map_err(plain)?;
    tree.made.extend(made.borrow().iter().cloned());
    let mut module = elaborate::elaborate(&tree, &env).map_err(plain)?;
    let text = crate::emit::emit_module(&module);
    let spans = spans::pairs(&text, &mut module);
    Ok(Core { text, spans })
}

impl Core {
    /// The source of the smallest piece around `span`, or of the one that
    /// starts nearest before it.
    pub fn at(&self, span: &Span) -> Span {
        let around = { self.spans.iter() }.filter(|(a, b, _)| *a <= span.start && span.end <= *b);
        let nearest = around.min_by_key(|(a, b, _)| b - a);
        let nearest = nearest.or_else(|| {
            let before = self.spans.iter().filter(|(a, ..)| *a <= span.start);
            before.max_by_key(|(a, ..)| *a)
        });
        nearest.map_or(Span::default(), |(_, _, span)| *span)
    }

    /// This core with the bodies the solver found: `text`, whose pieces come
    /// from where they came from.
    pub fn solved(&self, text: &str) -> Option<Core> {
        let tokens = crate::lexer::Scanner::new(&self.text).scan_tokens().ok()?;
        let mut module = crate::parser::Parser::surface(tokens).parse().ok()?;
        let pieces = spans::pairs(text, &mut module).into_iter();
        Some(Core {
            text: text.to_string(),
            spans: pieces.map(|(a, b, span)| (a, b, self.at(&span))).collect(),
        })
    }
}

/// `text`, a source or a package still written as the core is.
pub fn read(text: &str, file: u32, is_core: bool) -> Result<File> {
    if is_core {
        let tokens = crate::lexer::Scanner::in_file(text, file).scan_tokens()?;
        let module = crate::parser::Parser::new(tokens).parse()?;
        return Ok(given(&module.items));
    }
    parsed(text, file)
}

fn parsed(text: &str, file: u32) -> Result<File> {
    let mut tree = parser::parse(text, file | SOURCE)?;
    let operations = elaborate::operations(&tree);
    tree::operate(&mut tree.items, |p| {
        p.gives().is_some_and(|name| operations.contains(name))
    });
    tables::declare(&mut tree);
    Ok(tree)
}

/// Whether `text` is written as the core is. A file of types alone reads
/// either way: the names of the core tell.
pub fn is_core(text: &str) -> bool {
    let Ok(tokens) = crate::lexer::Scanner::new(text).scan_tokens() else {
        return false;
    };
    let of_core = tokens
        .iter()
        .any(|t| matches!(&t.lexeme[..], "String" | "Unit"));
    crate::parser::Parser::new(tokens).parse().is_ok() && (of_core || parsed(text, 0).is_err())
}

/// What `text` declares, as the core has it, the bodies left out.
pub fn signatures(text: &str, file: u32) -> Result<Vec<ast::Item>> {
    let tree = parsed(text, file)?;
    let env = types::Env::new(|name| declaring(&tree, name));
    let mut module = ast::Module {
        imports: vec![],
        items: elaborate::Elaborator::new(&env).signatures(&tree)?,
        span: Span::default(),
        wit: None,
    };
    ast::resolve_new_syntax(&mut module);
    Ok(module.items)
}

/// A package still written as the core is, without the names of its own
/// that the source gives to the prelude's.
pub fn unshadowed(text: String) -> String {
    let own = [("Below", "Drawn"), ("Input", "Stdin")];
    let Ok(tokens) = crate::lexer::Scanner::new(&text).scan_tokens() else {
        return text;
    };
    let mut out = text.clone();
    for token in tokens.iter().rev() {
        let is_name = token.kind == crate::lexer::TokenKind::Ident;
        if let Some((_, core)) = own.iter().find(|(n, _)| is_name && *n == token.lexeme) {
            out.replace_range(token.span.start..token.span.end, core);
        }
    }
    out
}

/// The declarations of `name` in `file`, its passages being those that
/// answer it.
pub fn declaring(file: &File, name: &str) -> Vec<Item> {
    [&file.items, &file.made]
        .into_iter()
        .flat_map(|items| made_of(items, name))
        .collect()
}

fn made_of(items: &[Item], name: &str) -> Vec<Item> {
    let mine = items.iter().filter(|item| match item {
        Item::Type(t) => t.name == name,
        Item::Passage(p) => p.gives() == Some(name),
        Item::Example(..) => false,
    });
    mine.cloned().collect()
}

/// The declarations of a file read as the core.
pub fn given(items: &[ast::Item]) -> File {
    File {
        imports: vec![],
        items: given::declared(items),
        made: vec![],
    }
}

/// Every name a source declares, as the core calls it.
pub fn names(file: &File) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in file.items.iter().chain(&file.made) {
        let name = match item {
            Item::Type(t) => Some(&t.name[..]),
            // How two things compare is the order's, not the type's.
            Item::Passage(p) if elaborate::is_ordered(p) => Some("Ord"),
            Item::Passage(p) => p.gives(),
            Item::Example(..) => None,
        };
        out.extend(name.map(core::name));
    }
    out
}

/// How `file` declares the type or the passages that the core calls
/// `name`: the bodies of its types, or `None` where it has neither.
pub fn bodies(file: &File, name: &str) -> Option<Vec<String>> {
    let mut found = declaring(file, written(name));
    let ordered = |item: &Item| matches!(item, Item::Passage(p) if elaborate::is_ordered(p));
    match name {
        "Ord" => {
            found = declaring(file, "Order")
                .into_iter()
                .filter(ordered)
                .collect()
        }
        _ => found.retain(|item| !ordered(item)),
    }
    let env = types::Env::new(|_| vec![]);
    let elaborator = elaborate::Elaborator::new(&env);
    let types = found.iter().filter_map(|item| match item {
        Item::Type(t) => elaborator.type_def(t).ok(),
        _ => None,
    });
    let bodies = types.map(|t| ast::type_def_canonical(&t)).collect();
    (!found.is_empty()).then_some(bodies)
}

/// Whether the file at `path` is in the folder that `module` spells, the
/// versions left out: `wasi/clocks@0.3.0/types/main.can` in `wasi.clocks.types`.
pub fn is_module(path: &str, module: &str) -> bool {
    let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
    let names = folder.split('/').map(|s| s.split('@').next().unwrap_or(s));
    names.collect::<Vec<_>>().join(".") == module
}
