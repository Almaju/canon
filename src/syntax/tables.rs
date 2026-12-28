//! What a declaration says without a passage of its own: the rows of a
//! table (`Todos = (Id -> Todo)`), the names that sort a list. Each stands for passages written here in the source's
//! own words, under names no program can write.

use super::elaborate::Elaborator;
use super::parser;
use super::tree::*;
use super::types::*;
use crate::error::Span;
use std::collections::HashMap;

/// `text`, declarations whose holes are the names of `nodes`.
pub fn written(text: &str, nodes: &[(&str, Node)], span: Span) -> Vec<Item> {
    let file = parser::parse(text, span.file).unwrap_or_else(|e| panic!("{e}\n{text}"));
    let held: HashMap<&str, &Node> = nodes.iter().map(|(name, node)| (*name, node)).collect();
    let fill = |node: &Node| match &node.kind {
        Kind::Name(name) if held.contains_key(&name[..]) => Some(held[&name[..]].clone()),
        _ => None,
    };
    let node = |n: &Node| n.placed(span).mapped(&fill);
    let law = |law: &Law| law.mapped(&node, span);
    let each = file.items.iter().map(|item| match item {
        Item::Type(t) => Item::Type(Type {
            body: node(&t.body),
            span,
            ..t.clone()
        }),
        Item::Passage(p) => Item::Passage(Passage {
            inputs: p.inputs.iter().map(node).collect(),
            answers: p.answers.iter().map(node).collect(),
            world: p.world.iter().map(node).collect(),
            laws: p.laws.iter().map(law).collect(),
            span,
            ..p.clone()
        }),
        Item::Example(a, b) => Item::Example(node(a), node(b)),
    });
    each.collect()
}

/// `cond` where it does not hold.
pub fn contrary(cond: &Node) -> Node {
    let kind = match &cond.kind {
        Kind::And(all) => Kind::Or(all.iter().map(contrary).collect()),
        Kind::Or(any) => Kind::And(any.iter().map(contrary).collect()),
        Kind::Compare(sides, signs) => {
            let pairs = sides.windows(2).zip(signs);
            let pair = |(pair, sign): (&[Node], &Sign)| {
                Node::new(
                    Kind::Compare(pair.to_vec(), vec![sign.contrary()]),
                    cond.span,
                )
            };
            let mut pairs: Vec<Node> = pairs.map(pair).collect();
            match pairs.len() {
                1 => return pairs.remove(0),
                _ => Kind::Or(pairs),
            }
        }
        _ => {
            let no = Node::name("False", cond.span);
            Kind::Compare(vec![cond.clone(), no], vec![Sign::Equal])
        }
    };
    Node::new(kind, cond.span)
}

/// Every condition of `conds` at once.
pub fn all(mut conds: Vec<Node>) -> Option<Node> {
    match conds.len() {
        0 | 1 => conds.pop(),
        _ => {
            let span = conds[0].span;
            let flat = conds.into_iter().flat_map(|cond| match cond.kind {
                Kind::And(all) => all,
                kind => vec![Node::new(kind, cond.span)],
            });
            Some(Node::new(Kind::And(flat.collect()), span))
        }
    }
}

/// Add to `file` what its declarations stand for.
pub fn declare(file: &mut File) {
    let types: HashMap<String, Type> = { file.items.iter() }
        .filter_map(|item| match item {
            Item::Type(t) if t.params.is_empty() => Some((t.name.clone(), t.clone())),
            _ => None,
        })
        .collect();
    let mut made = Vec::new();
    for item in &mut file.items {
        match item {
            Item::Type(t) => {
                addresses(t, &types, &mut made);
                rows(t, &types, &mut made);
            }
            Item::Passage(p) => sorts(p, &types, &mut made),
            Item::Example(..) => {}
        }
    }
    file.made.extend(made);
}

/// `Id(Origin)` among the parts of `t`: which row, by its key.
fn addresses(t: &mut Type, types: &HashMap<String, Type>, made: &mut Vec<Item>) {
    let Kind::And(parts) = &mut t.body.kind else {
        return;
    };
    let mut keys: Vec<(Node, String)> = Vec::new();
    for part in parts {
        let Kind::Of(key, of) = &part.kind else {
            continue;
        };
        let ([one], true) = (&of[..], types.contains_key(key)) else {
            continue;
        };
        let Some(row) = one.head().filter(|row| types.contains_key(*row)) else {
            continue;
        };
        let name = key_of(key, row);
        let said = crate::derive::snake_case(row);
        let text = format!("{name} = {key}\n\n{name} -> JsonKey\n  \"{said}\"\n");
        made.extend(written(&text, &[], part.span));
        keys.push((part.clone(), name.clone()));
        *part = Node::name(&name, part.span);
    }
    let fill = |node: &Node| {
        let (_, name) = keys.iter().find(|(key, _)| key == node)?;
        Some(Node::name(name, node.span))
    };
    t.cond = t.cond.as_ref().map(|cond| cond.mapped(&fill));
}

/// The name of the key that says which `row` is meant.
pub fn key_of(key: &str, row: &str) -> String {
    format!("{key}0{row}")
}

/// `Todos = (Id -> Todo)`: the todos in the order of their Ids, and how one
/// is found, put or taken out.
fn rows(t: &mut Type, types: &HashMap<String, Type>, made: &mut Vec<Item>) {
    let Kind::Arrow(key, row) = &t.body.kind else {
        return;
    };
    let (Kind::Name(key), Kind::Name(row)) = (&key.kind, &row.kind) else {
        return;
    };
    let holds = types.get(row).is_some_and(|row| match &row.body.kind {
        Kind::And(parts) => parts.iter().any(|part| part.head() == Some(key)),
        _ => false,
    });
    if !holds {
        return;
    }
    let table = &t.name;
    let text = format!(
        "Cut0{table} = {table}

Found0{table} = {row}

{key} & {row} & {table} -> Put0{table}
  Put0{table} = Filtered({table} & ({row} -> Bool = {key}({row}) < {key}))
    then {row}
    then Filtered({table} & ({row} -> Bool = {key}({row}) > {key}))

{key} & {table} -> Cut0{table}
  Cut0{table} = Filtered({table} & ({row} -> Bool = {key}({row}) != {key}))

{key} & {table} -> Found0{table} | Nothing
  Found0{table} = First(Filtered({table} & ({row} -> Bool = {key}({row}) = {key})))

Put0{table} = {table}
"
    );
    made.extend(written(&text, &[], t.span));
    t.body.kind = Kind::Of(
        "List".to_string(),
        vec![Node::name(&row.clone(), t.body.span)],
    );
}

/// `Todo -> Hidden | Visible`, each a name for a Todo: `Visible(Todos)` is
/// those that are.
fn sorts(p: &Passage, types: &HashMap<String, Type>, made: &mut Vec<Item>) {
    let ([input], [first, _, ..]) = (&p.inputs[..], &p.answers[..]) else {
        return;
    };
    let Kind::Name(of) = &input.kind else { return };
    let is_name = |answer: &Node| {
        let declared = answer.head().and_then(|name| types.get(name));
        declared.is_some_and(|t| t.body.head() == Some(of))
    };
    // One that says something else of it is a refusal: `Unnamed = "nobody"`.
    let is_itself = |law: &Law| law.right.as_ref().is_some_and(|right| right == input);
    if !p.answers.iter().all(is_name) || !p.laws.iter().all(is_itself) {
        return;
    }
    let names: Vec<&str> = p.answers.iter().filter_map(Node::head).collect();
    let first = first.head().unwrap_or_default();
    for name in &names {
        let mut text = format!("{of} -> Is0{name}\n");
        for other in &names {
            let is = if other == name { "True" } else { "False" };
            text += &format!("  Is0{name} = {is} when {first}({of}) = {other}\n");
        }
        made.extend(written(&format!("{text}\nIs0{name} = Bool\n"), &[], p.span));
    }
}

/// A table: its key, and what each of its rows is.
pub fn table(env: &Env, name: &str) -> Option<(String, String)> {
    let known = env.known(&format!("Put0{name}"));
    let [key, row, _] = &known.passages.first()?.inputs[..] else {
        return None;
    };
    Some((key.head()?.to_string(), row.head()?.to_string()))
}

impl Elaborator<'_> {
    /// `p` with what it says of tables and of parts told by passages.
    pub fn tabled(&self, p: &Passage, scope: &Scope) -> Passage {
        let mut scope = scope.clone();
        for law in &p.laws {
            let (Kind::Name(name), Some(right)) = (&law.left.kind, &law.right) else {
                continue;
            };
            if p.answers.iter().any(|a| a.head() == Some(name)) {
                continue;
            }
            let is = match self.env.is_type(name) {
                true => named(name),
                false => self.env.infer(&self.told_by(right, &scope), &scope),
            };
            scope.names.insert(name.clone(), is);
        }
        let node = |node: &Node| self.told_by(node, &scope);
        let laws = p.laws.iter().map(|law| Law {
            // The answer named on the left is no value.
            left: match law.left.kind {
                Kind::Name(_) | Kind::Int(_) => law.left.clone(),
                _ => node(&law.left),
            },
            right: law.right.as_ref().map(node),
            when: law.when.as_ref().map(node),
            ..law.clone()
        });
        Passage {
            laws: laws.collect(),
            ..p.clone()
        }
    }

    /// The parts of `whole`, an `is`, those that `given` says being new.
    pub fn changed(&self, whole: &Node, is: &Ty, given: &[Node], scope: &Scope) -> Vec<Node> {
        let parts = self.env.parts(is);
        // Each goes to the part it is nearest to.
        let nearest = |node: &Node| {
            let is = self.env.infer(node, scope);
            let far = |part| Some((self.env.fit(&is, part, &mut HashMap::new())?.0, part));
            { parts.iter().filter_map(far) }.min_by_key(|(far, _)| *far)
        };
        let mut given: Vec<_> = { given.iter() }
            .map(|node| (nearest(node).map(|(_, part)| part), node.clone()))
            .collect();
        let made =
            parts.iter().map(
                |part| match given.iter().position(|(of, _)| *of == Some(part)) {
                    Some(at) => given.remove(at).1,
                    None => {
                        let name = part.head().unwrap_or_default().to_string();
                        Node::new(Kind::Of(name, vec![whole.clone()]), whole.span)
                    }
                },
            );
        let mut made: Vec<Node> = made.collect();
        // One that is no part is refused where the whole is made.
        made.extend(given.into_iter().map(|(_, node)| node));
        made
    }

    pub fn told_by(&self, node: &Node, scope: &Scope) -> Node {
        let of = |name: &str, args: Vec<Node>| Node::new(Kind::Of(name.into(), args), node.span);
        let inside = node.inside(&|n| self.told_by(n, scope));
        let table_of = |n: &Node| {
            let chain = self.env.chain(&self.env.infer(n, scope));
            chain
                .iter()
                .find_map(|t| Some((t.head()?.to_string(), table(self.env, t.head()?)?)))
        };
        match &inside.kind {
            Kind::With(whole, part) => match table_of(whole) {
                Some((table, (key, _))) => {
                    let row = (**part).clone();
                    let key = of(&key, vec![row.clone()]);
                    of(&format!("Put0{table}"), vec![key, row, (**whole).clone()])
                }
                None => {
                    let is = self.env.infer(whole, scope);
                    let mut chain = self.env.chain(&is).into_iter();
                    let named = chain.rfind(|t| t.head().is_some());
                    match &named.filter(|t| !self.env.parts(t).is_empty()) {
                        Some(is @ Ty::Named(name, _)) => {
                            let given = match &part.kind {
                                Kind::And(all) => &all[..],
                                _ => std::slice::from_ref(&**part),
                            };
                            of(name, self.changed(whole, is, given, scope))
                        }
                        _ => inside,
                    }
                }
            },
            Kind::Without(whole, part) => match table_of(whole) {
                Some((table, (key, _))) => {
                    let key = of(&key, vec![(**part).clone()]);
                    of(&format!("Cut0{table}"), vec![key, (**whole).clone()])
                }
                None => inside,
            },
            Kind::Of(name, args) => {
                let [arg] = &args[..] else { return inside };
                let is = self.env.infer(arg, scope);
                let sorted = format!("Is0{name}");
                if let (Some(item), [sort]) =
                    (self.env.item(&is), &self.env.known(&sorted).passages[..])
                {
                    let row = sort.inputs[0].clone();
                    if self.env.chain(&item).contains(&ty(&row)) {
                        let laws = vec![Law {
                            acts: false,
                            left: Node::name("Bool", node.span),
                            right: Some(of(&sorted, vec![row.clone()])),
                            when: None,
                            span: node.span,
                        }];
                        let each = Passage {
                            inputs: vec![row],
                            answers: vec![Node::name("Bool", node.span)],
                            world: vec![],
                            bounds: vec![],
                            laws,
                            operation: None,
                            span: node.span,
                        };
                        let each = Node::new(Kind::Passage(Box::new(each)), node.span);
                        return of("Filtered", vec![arg.clone(), each]);
                    }
                }
                // The row of that key, where the header has its table.
                let keys = self.env.chain(&is);
                let mut tables = scope.names.iter().filter_map(|(of, ty)| {
                    let (key, row) = table(self.env, ty.head()?)?;
                    let is_key = keys.iter().any(|t| t.head() == Some(&key[..]));
                    (row == *name && is_key).then(|| (of.clone(), ty.head().unwrap().to_string()))
                });
                match tables.next() {
                    Some((owner, table)) => {
                        let rows = Node::name(&owner, node.span);
                        of(&format!("Found0{table}"), vec![arg.clone(), rows])
                    }
                    None => inside,
                }
            }
            _ => inside,
        }
    }
}
