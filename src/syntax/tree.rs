//! The tree of a source file, as it is written: a type, an expression
//! and a condition are all `Node`s, told apart by where they stand.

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
#[derive(Debug, Clone, PartialEq)]
pub struct Law {
    pub acts: bool,
    pub left: Node,
    pub right: Option<Node>,
    pub when: Option<Node>,
    pub span: Span,
}

/// `Order -> Fee | TooHeavy ! Clock`, and its laws.
#[derive(Debug, Clone, PartialEq)]
pub struct Passage {
    pub inputs: Vec<Node>,
    pub answers: Vec<Node>,
    pub world: Vec<Node>,
    pub bounds: Vec<Node>,
    pub laws: Vec<Law>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Type {
    pub name: String,
    pub params: Vec<String>,
    pub body: Node,
    pub cond: Option<Node>,
    pub span: Span,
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
}

impl Node {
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
