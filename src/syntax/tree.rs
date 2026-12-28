//! The tree of a source file, as it is written: a type, an expression
//! and a condition are all `Node`s, told apart by where they stand.

use super::types::Ty;
use crate::error::Span;

#[derive(Debug, Clone)]
pub struct Node {
    pub kind: Kind,
    pub span: Span,
}

/// Two nodes are the same wherever they are written.
impl PartialEq for Node {
    fn eq(&self, other: &Node) -> bool {
        self.kind == other.kind
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Name(String),
    /// `Ticket 2`, the second of two in one header.
    Nth(Box<Node>, u32),
    /// `X(Y)`, the X of Y.
    Of(String, Vec<Node>),
    /// `Map(Text & Int)()`, the empty one of a type given in full.
    Empty(Box<Node>),
    Int(i64),
    Float(f64),
    /// `10 $`, the number as it is written and its unit.
    Measure(String, String),
    Text(Vec<Piece>),
    Json(Vec<Piece>),
    Html(Vec<Piece>),
    /// `Name = X` among the values given to a passage: X as a Name.
    Called(String, Box<Node>),
    /// `A & B`.
    And(Vec<Node>),
    /// `A | B`.
    Or(Vec<Node>),
    /// `A then B`.
    Then(Vec<Node>),
    With(Box<Node>, Box<Node>),
    Without(Box<Node>, Box<Node>),
    /// `A = B`, `1 <= A <= 100`: the sides and the signs between them.
    Compare(Vec<Node>, Vec<Sign>),
    Math(Operation, Box<Node>, Box<Node>),
    Old(Box<Node>),
    New(Box<Node>),
    /// `A -> B`, a table or a passage taken as a value.
    Arrow(Box<Node>, Box<Node>),
    /// `(Entry -> Bool = …)`, a passage written where it is used.
    Passage(Box<Passage>),
}

/// Text as it is written, or what stands between braces in it.
#[derive(Debug, Clone, PartialEq)]
pub enum Piece {
    Raw(String),
    Hole(Node),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    Equal,
    Greater,
    GreaterOrEqual,
    Less,
    LessOrEqual,
    NotEqual,
}

impl Sign {
    /// The sign between the same two, the other way round.
    pub fn turned(self) -> Sign {
        match self {
            Sign::Greater => Sign::Less,
            Sign::GreaterOrEqual => Sign::LessOrEqual,
            Sign::Less => Sign::Greater,
            Sign::LessOrEqual => Sign::GreaterOrEqual,
            same => same,
        }
    }

    /// What holds where this one does not.
    pub fn contrary(self) -> Sign {
        match self {
            Sign::Equal => Sign::NotEqual,
            Sign::Greater => Sign::LessOrEqual,
            Sign::GreaterOrEqual => Sign::Less,
            Sign::Less => Sign::GreaterOrEqual,
            Sign::LessOrEqual => Sign::Greater,
            Sign::NotEqual => Sign::Equal,
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Sign::Equal => "=",
            Sign::Greater => ">",
            Sign::GreaterOrEqual => ">=",
            Sign::Less => "<",
            Sign::LessOrEqual => "<=",
            Sign::NotEqual => "!=",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Difference,
    Product,
    Sum,
}

impl Operation {
    pub fn text(self) -> &'static str {
        match self {
            Operation::Difference => "-",
            Operation::Product => "*",
            Operation::Sum => "+",
        }
    }
}

/// One law: `Fee = 0 $ when Total >= 100 $`. `right` is missing where
/// the line is an answer that carries nothing (`TooHeavy when …`) or a
/// fact without a `=` (`Percent <= 100`).
#[derive(Debug, Clone)]
pub struct Law {
    pub acts: bool,
    pub left: Node,
    pub right: Option<Node>,
    pub when: Option<Node>,
    pub span: Span,
}

/// `Order -> Fee | TooHeavy ! Clock`, and its laws.
#[derive(Debug, Clone)]
pub struct Passage {
    pub inputs: Vec<Node>,
    pub answers: Vec<Node>,
    pub world: Vec<Node>,
    pub bounds: Vec<Node>,
    pub laws: Vec<Law>,
    /// What its answer is a name for, where it does something to a type of
    /// its own, as `Sorted` does.
    pub operation: Option<Ty>,
    pub span: Span,
}

impl Passage {
    /// `Run -> Nothing`: the program itself.
    pub fn is_entry(&self) -> bool {
        matches!(&self.inputs[..], [one] if one.head() == Some("Run"))
            && self.answers[0].head() == Some("Nothing")
    }

    /// The name of what it answers: `Slept`, for `Future(Slept)` too.
    pub fn gives(&self) -> Option<&str> {
        match &self.answers[0].kind {
            _ if self.is_entry() => None,
            Kind::Of(name, of) if name == "Future" => match &of[0].kind {
                Kind::Or(answers) => answers[0].head(),
                _ => of[0].head(),
            },
            _ => self.answers[0].head(),
        }
    }

    /// The names it answers with, its refusals too.
    pub fn answered(&self) -> impl Iterator<Item = &str> {
        let refusals = self.answers[1..].iter().filter_map(Node::head);
        let all = self.gives().into_iter().chain(refusals);
        all.filter(|n| !is_any(n) && *n != "Nothing")
    }

    /// What it answers, `Sorted(T)` being a name for a `List(T)`.
    fn named_for(&self, of: &[Item]) -> Ty {
        let answer = super::types::ty(&self.answers[0]);
        let is = of.iter().find_map(|item| match item {
            Item::Type(t) if Some(&t.name[..]) == answer.head() => Some(t),
            _ => None,
        });
        match (is, &answer) {
            (Some(t), Ty::Named(_, args)) => {
                let vars = t.params.iter().cloned().zip(args.iter().cloned());
                t.is().filled(&vars.collect())
            }
            _ => answer,
        }
    }
}

impl Law {
    pub fn mapped(&self, node: &dyn Fn(&Node) -> Node, span: Span) -> Law {
        Law {
            acts: self.acts,
            left: node(&self.left),
            right: self.right.as_ref().map(node),
            when: self.when.as_ref().map(node),
            span,
        }
    }
}

/// As two nodes, wherever they stand.
impl PartialEq for Law {
    fn eq(&self, other: &Self) -> bool {
        (self.acts, &self.left, &self.right, &self.when)
            == (other.acts, &other.left, &other.right, &other.when)
    }
}

impl PartialEq for Passage {
    fn eq(&self, other: &Self) -> bool {
        (
            &self.inputs,
            &self.answers,
            &self.world,
            &self.bounds,
            &self.laws,
        ) == (
            &other.inputs,
            &other.answers,
            &other.world,
            &other.bounds,
            &other.laws,
        )
    }
}

/// A unit, and how many of what its type counts it holds.
pub type Scale = (String, i64);

#[derive(Debug, Clone, PartialEq)]
pub struct Type {
    pub name: String,
    pub params: Vec<String>,
    pub body: Node,
    pub cond: Option<Node>,
    /// The units its values are written in.
    pub units: Vec<Scale>,
    pub span: Span,
}

impl Type {
    /// What it is one of: `Empty` and `Node(K & V)`, for a `Map(K & V)`.
    pub fn cases(&self) -> impl Iterator<Item = &Node> {
        let of = match &self.body.kind {
            Kind::Or(of) => &of[..],
            _ => &[],
        };
        of.iter().filter(|case| !case.is_any())
    }
}

/// Say which of the passages of `items` are operations.
pub fn operate(items: &mut [Item], is_one: impl Fn(&Passage) -> bool) {
    let all = items.to_vec();
    for item in items {
        if let Item::Passage(p) = item {
            p.operation = is_one(p).then(|| p.named_for(&all));
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Type(Type),
    Passage(Passage),
    /// `Shout(Word = "hi") = "hi!"`, run by `canon test`.
    Example(Node, Node),
}

/// `Claude & Prompt from anthropic`.
#[derive(Debug, Clone, PartialEq)]
pub struct Import {
    pub names: Vec<(String, Span)>,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct File {
    pub imports: Vec<Import>,
    pub items: Vec<Item>,
    /// The declarations that others stand for: how a table is read.
    pub made: Vec<Item>,
}

impl Node {
    /// `see` this node and every one inside it.
    pub fn each(&self, see: &mut dyn FnMut(&Node)) {
        see(self);
        match &self.kind {
            Kind::Nth(of, _) | Kind::Empty(of) | Kind::Old(of) | Kind::New(of) => of.each(see),
            Kind::Called(_, of) => of.each(see),
            Kind::Of(_, of)
            | Kind::And(of)
            | Kind::Or(of)
            | Kind::Then(of)
            | Kind::Compare(of, _) => of.iter().for_each(|n| n.each(see)),
            Kind::With(a, b) | Kind::Without(a, b) | Kind::Math(_, a, b) | Kind::Arrow(a, b) => {
                a.each(see);
                b.each(see);
            }
            Kind::Text(pieces) | Kind::Json(pieces) | Kind::Html(pieces) => {
                for piece in pieces {
                    if let Piece::Hole(node) = piece {
                        node.each(see);
                    }
                }
            }
            Kind::Passage(p) => {
                for law in &p.laws {
                    let all = [Some(&law.left), law.right.as_ref(), law.when.as_ref()];
                    all.into_iter().flatten().for_each(|n| n.each(see));
                }
            }
            Kind::Name(_) | Kind::Int(_) | Kind::Float(_) | Kind::Measure(..) => {}
        }
    }

    /// This node, `with` applied to each of those right inside it.
    pub fn inside(&self, with: &dyn Fn(&Node) -> Node) -> Node {
        let all = |of: &[Node]| of.iter().map(with).collect::<Vec<_>>();
        let one = |of: &Node| Box::new(with(of));
        let pieces = |of: &[Piece]| {
            let each = of.iter().map(|piece| match piece {
                Piece::Raw(text) => Piece::Raw(text.clone()),
                Piece::Hole(node) => Piece::Hole(with(node)),
            });
            each.collect::<Vec<_>>()
        };
        let kind = match &self.kind {
            Kind::Nth(of, n) => Kind::Nth(one(of), *n),
            Kind::Of(name, of) => Kind::Of(name.clone(), all(of)),
            Kind::Empty(of) => Kind::Empty(one(of)),
            Kind::Text(of) => Kind::Text(pieces(of)),
            Kind::Json(of) => Kind::Json(pieces(of)),
            Kind::Html(of) => Kind::Html(pieces(of)),
            Kind::Called(name, of) => Kind::Called(name.clone(), one(of)),
            Kind::And(of) => Kind::And(all(of)),
            Kind::Or(of) => Kind::Or(all(of)),
            Kind::Then(of) => Kind::Then(all(of)),
            Kind::With(a, b) => Kind::With(one(a), one(b)),
            Kind::Without(a, b) => Kind::Without(one(a), one(b)),
            Kind::Compare(sides, signs) => Kind::Compare(all(sides), signs.clone()),
            Kind::Math(sign, a, b) => Kind::Math(*sign, one(a), one(b)),
            Kind::Old(of) => Kind::Old(one(of)),
            Kind::New(of) => Kind::New(one(of)),
            Kind::Arrow(a, b) => Kind::Arrow(one(a), one(b)),
            Kind::Passage(p) => Kind::Passage(Box::new(Passage {
                laws: { p.laws.iter() }
                    .map(|law| law.mapped(with, law.span))
                    .collect(),
                ..(**p).clone()
            })),
            kind => kind.clone(),
        };
        Node::new(kind, self.span)
    }

    /// This node, each one that `fill` knows replaced.
    pub fn mapped(&self, fill: &dyn Fn(&Node) -> Option<Node>) -> Node {
        fill(self).unwrap_or_else(|| self.inside(&|n| n.mapped(fill)))
    }

    /// This node as if it stood at `span`.
    pub fn placed(&self, span: Span) -> Node {
        Node {
            span,
            ..self.inside(&|n| n.placed(span))
        }
    }

    pub fn new(kind: Kind, span: Span) -> Self {
        Node { kind, span }
    }

    pub fn name(name: &str, span: Span) -> Self {
        Node::new(Kind::Name(name.to_string()), span)
    }

    /// The name a node is written with: `Order`, or `List` for `List(T)`.
    pub fn head(&self) -> Option<&str> {
        match &self.kind {
            Kind::Name(name) | Kind::Of(name, _) => Some(name),
            Kind::Nth(of, _) | Kind::Empty(of) => of.head(),
            _ => None,
        }
    }

    /// Whether the name stands for any type: `T` in `List(T)`.
    pub fn is_any(&self) -> bool {
        matches!(&self.kind, Kind::Name(name) if is_any(name))
    }
}

pub fn is_any(name: &str) -> bool {
    name.len() == 1
}
