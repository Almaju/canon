//! The source a person writes, and the core the rest of the compiler
//! reads it as.

mod addresses;
mod cases;
pub mod core;
pub mod elaborate;
mod layout;
pub mod parser;
pub mod printer;
mod shown;
pub mod spans;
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
use tree::{File, Import, Item};

/// The mark on a passage that gives a value a name, and no more.
pub const NAMELESS: &str = "Nameless";

/// The program the source `text` declares, the declarations of a name
/// being those `find` gives.
pub fn module(text: &str, file: u32, find: &dyn Fn(&str) -> Vec<Item>) -> Result<ast::Module> {
    let mut tree = read(text, file)?;
    let made = std::cell::RefCell::new(vec![]);
    let read = tree.clone();
    let find = |name: &str| {
        let mut own: Vec<Item> = declaring(&read, name).cloned().collect();
        own.extend(made_of(&made.borrow(), name).cloned());
        own.extend(find(name));
        own
    };
    let mut env = types::Env::new(find);
    let imports = read.imports.iter().flat_map(|import| &import.names);
    env.imported = imports.map(|(name, _)| name.clone()).collect();
    let plain = |error: crate::error::CanonError| error.reworded(addresses::plain);
    addresses::declare(&tree, &env, &made).map_err(plain)?;
    tree.made.extend(made.borrow().iter().cloned());
    elaborate::elaborate(&tree, &env).map_err(plain)
}

/// What the source `text` declares.
pub fn read(text: &str, file: u32) -> Result<File> {
    let mut tree = parser::parse(text, file | SOURCE)?;
    let operations = elaborate::operations(&tree);
    tree::operate(&mut tree.items, |p| {
        p.gives().is_some_and(|name| operations.contains(name))
    });
    tables::declare(&mut tree);
    units::declare(&mut tree);
    Ok(tree)
}

/// What `text` declares, as the core has it, the bodies left out.
pub fn signatures(text: &str, file: u32) -> Result<Vec<ast::Item>> {
    let tree = read(text, file)?;
    let env = types::Env::new(|name| declaring(&tree, name).cloned().collect());
    let mut module = ast::Module {
        imports: vec![],
        items: elaborate::Elaborator::new(&env).signatures(&tree)?,
        span: Span::default(),
        wit: None,
    };
    ast::resolve_new_syntax(&mut module);
    Ok(module.items)
}

/// The declarations of `name` in `file`, its passages being those that
/// answer it.
pub fn declaring<'a>(file: &'a File, name: &'a str) -> impl Iterator<Item = &'a Item> {
    [&file.items, &file.made]
        .into_iter()
        .flat_map(move |items| made_of(items, name))
}

/// What the type `name` of `file` is made of, and what the headers that give
/// it say, as the core calls them.
pub fn leads_to(file: &File, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut say = |name: &str| out.push(core_name(name));
    for item in declaring(file, written(name)) {
        match item {
            Item::Type(t) => cases::each_name(&t.body, &mut say),
            Item::Passage(p) => {
                { p.inputs.iter().chain(&p.answers) }.for_each(|n| cases::each_name(n, &mut say))
            }
            Item::Example(..) => {}
        }
    }
    out
}

/// The module that `file` imports `name` from.
pub fn module_of<'a>(file: &'a File, name: &str) -> Option<&'a str> {
    let is_named = |i: &&Import| i.names.iter().any(|(n, _)| core_name(n) == name);
    file.imports.iter().find(is_named).map(|i| &i.path[..])
}

fn made_of<'a>(items: &'a [Item], name: &'a str) -> impl Iterator<Item = &'a Item> {
    items.iter().filter(move |item| match item {
        Item::Type(t) => t.name == name || t.units.iter().any(|(unit, _)| unit == name),
        Item::Passage(p) => p.gives() == Some(name),
        Item::Example(..) => false,
    })
}

/// Every name a source declares, as the core calls it.
pub fn names(file: &File) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in file.items.iter().chain(&file.made) {
        let name = match item {
            Item::Type(t) => {
                out.extend(t.units.iter().map(|(unit, _)| unit.clone()));
                Some(&t.name[..])
            }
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
    let ordered = |item: &Item| matches!(item, Item::Passage(p) if elaborate::is_ordered(p));
    let is_order = name == "Ord";
    let name = if is_order { "Order" } else { written(name) };
    let found = declaring(file, name).filter(|item| ordered(item) == is_order);
    let found: Vec<&Item> = found.collect();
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
