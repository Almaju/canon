//! `Put("/todos/{Id(Todo)}/done") -> (200 & new Todo) | 404 ! Todos`: an
//! address a server answers at, told as the passages that read the request,
//! find what it names, hold the place that changes and reply. They are
//! written here in the source's own words.

use super::elaborate::{is_made, spelled, wrong, Elaborator};
use super::printer;
use super::tables::{all, contrary, key_of, table, written};
use super::tree::*;
use super::types::*;
use crate::error::{Result, Span};
use std::cell::RefCell;
use std::collections::HashMap;

const METHODS: [&str; 5] = ["Delete", "Get", "Patch", "Post", "Put"];

/// What the world gives to who holds a place.
const HOLDS: [&str; 2] = ["MonotonicClock", "Random"];

const MALFORMED: i64 = 400;
const UNKNOWN: i64 = 404;
const BROKEN: i64 = 500;

/// Where `p` is answered, for an address: its method, and its text.
pub fn route(p: &Passage) -> Option<(&str, &[Piece], &Node)> {
    p.inputs.iter().find_map(|input| match &input.kind {
        Kind::Of(method, at) if METHODS.contains(&&method[..]) => match &at[..] {
            [Node {
                kind: Kind::Text(pieces),
                ..
            }] => Some((&method[..], &pieces[..], input)),
            _ => None,
        },
        _ => None,
    })
}

/// Whether `p` stands for others: an address, or `Todos -> Place`, which
/// says where the todos are kept.
pub fn stands(p: &Passage, env: &Env) -> bool {
    let is_place = p.gives() == Some("Place") && p.inputs.len() == 1;
    route(p).is_some() || is_place && !env.is_type("Place")
}

/// The header of the server that the addresses of `file` make.
pub fn entry(file: &File) -> Option<Item> {
    let addressed = file.items.iter().find_map(|item| match item {
        Item::Passage(p) if route(p).is_some() => Some(p.span),
        _ => None,
    })?;
    written("Request -> Response\n", &[], addressed).pop()
}

/// A place the header names: what it holds, where, and its rows.
struct Place {
    name: String,
    path: String,
    /// The table, itself or a part of it, its key and its row.
    table: Option<(String, String, String)>,
}

/// A row that an address names, `Destination` being an `Account`.
struct Row {
    name: String,
    is: String,
}

/// Something read before the reply is known: its name, how it is read, and
/// the status when it cannot be.
struct Step {
    name: String,
    value: Node,
    fails: i64,
}

struct Address<'a> {
    this: &'a Elaborator<'a>,
    p: &'a Passage,
    at: usize,
    span: Span,
    places: Vec<Place>,
    rows: Vec<Row>,
    /// What the header names, and its type.
    names: HashMap<String, Ty>,
    made: &'a RefCell<Vec<Item>>,
}

/// What the addresses of `file` stand for; `made` is where `env` finds it.
pub fn declare(file: &File, env: &Env, made: &RefCell<Vec<Item>>) -> Result<()> {
    let mut routes: Vec<(Vec<String>, String, &Passage)> = Vec::new();
    let mut world: Vec<String> = Vec::new();
    for item in &file.items {
        let Item::Passage(p) = item else { continue };
        let Some((method, pieces, input)) = route(p) else {
            continue;
        };
        let words = words(pieces, input.span)?;
        let mut route = vec![format!("{} ", method.to_uppercase())];
        route.extend(words.iter().map(|word| match word {
            Word::Said(text) => text.clone(),
            Word::Part(_) => "*".to_string(),
        }));
        if routes.iter().any(|(other, ..)| *other == route) {
            let at = printer::line(input);
            return wrong(format!("`{at}` is answered twice"), p.span);
        }
        let at = routes.len() + 1;
        let this = Elaborator::new(env);
        let (first, touched) = Address::new(&this, p, at, made)?.told(&words)?;
        for name in touched {
            if !world.contains(&name) {
                world.push(name);
            }
        }
        routes.push((route, first, p));
    }
    let Some(span) = routes.first().map(|(.., p)| p.span) else {
        return Ok(());
    };
    // A word that is said goes before one that may be any.
    routes.sort_by(|(a, ..), (b, ..)| {
        let any = |route: &[String]| route.iter().map(|w| w == "*").collect::<Vec<_>>();
        any(a).cmp(&any(b)).then(a.cmp(b))
    });
    world.sort();
    let touched = touching(&world);
    let mut text = format!(
        "Request -> Response{touched}
  Response = Response(HttpSent(HttpAnswer = HttpRefused(HttpStatus = 404))) when Path(Request) = Nothing
  Response = Response(HttpSent(HttpAnswer = Routed0At1(Request & RouteAsked = RouteAsked(Method(Request) & Path))))
    when Path(Request) = Path\n\n"
    );
    for (i, (route, first, _)) in routes.iter().enumerate() {
        let i = i + 1;
        let next = match i < routes.len() {
            true => format!("Routed0At{}(Request & RouteAsked)", i + 1),
            false => "HttpRefused(HttpStatus = 404)".to_string(),
        };
        let route = route.join("/");
        text += &format!(
            "Routed0At{i} = HttpAnswer\n
Request & RouteAsked -> Routed0At{i}{touched}
  Routed0At{i} = {first} when RouteFits(Route = \"{route}\" & RouteAsked) = True
  Routed0At{i} = {next} when RouteFits(Route = \"{route}\" & RouteAsked) = False\n\n"
        );
    }
    made.borrow_mut().extend(written(&text, &[], span));
    Ok(())
}

fn touching(world: &[String]) -> String {
    match world.is_empty() {
        true => String::new(),
        false => format!(" ! {}", world.join(" & ")),
    }
}

/// What stands between two `/` of an address.
enum Word {
    Said(String),
    Part(Node),
}

fn words(pieces: &[Piece], span: Span) -> Result<Vec<Word>> {
    let mut out: Vec<Word> = Vec::new();
    let mut open = false;
    for piece in pieces {
        match piece {
            Piece::Raw(text) => {
                let mut said = text.split('/');
                let first = said.next().unwrap_or_default();
                let starts = !out.is_empty() || first.is_empty() && text.starts_with('/');
                if !first.is_empty() || !starts {
                    return wrong(
                        "an address starts with `/`, and a part of it is all that stands between two"
                            .to_string(),
                        span,
                    );
                }
                out.extend(said.map(|word| Word::Said(word.to_string())));
                open = matches!(out.last(), Some(Word::Said(word)) if word.is_empty());
            }
            Piece::Hole(node) => {
                if !open {
                    return wrong(
                        "a part of an address is all that stands between two `/`".to_string(),
                        node.span,
                    );
                }
                out.pop();
                out.push(Word::Part(node.clone()));
                open = false;
            }
        }
    }
    Ok(out)
}

impl<'a> Address<'a> {
    fn new(
        this: &'a Elaborator<'a>,
        p: &'a Passage,
        at: usize,
        made: &'a RefCell<Vec<Item>>,
    ) -> Result<Self> {
        let mut address = Address {
            this,
            p,
            at,
            span: p.span,
            places: vec![],
            rows: vec![],
            names: HashMap::new(),
            made,
        };
        for node in &p.world {
            let name = node.head().unwrap_or_default().to_string();
            if let Some(place) = address.place(&name)? {
                address.places.push(place);
                address.names.insert(name.clone(), named(&name));
            }
        }
        Ok(address)
    }

    /// Whether something is asked of a value of the type `name`, itself or
    /// what it is made of: `Holds0Title` is then whether a title has it.
    fn holds(&self, name: &str, asked: &mut Vec<String>) -> bool {
        let env = self.this.env;
        let holds = |name: &str| format!("Holds0{name}");
        let gives =
            |item: &Item| matches!(item, Item::Passage(p) if p.gives() == Some(&holds(name)[..]));
        if self.made.borrow().iter().any(gives) {
            return true;
        }
        let known = env.known(name);
        let Some(t) = known.ty.as_ref().filter(|t| t.params.is_empty()) else {
            return false;
        };
        if asked.iter().any(|other| other == name) {
            return false;
        }
        asked.push(name.to_string());
        let fact = |is: String, one: &str| {
            let sides = vec![self.said(&is), self.said(one)];
            Node::new(Kind::Compare(sides, vec![Sign::Equal]), self.span)
        };
        let mut facts: Vec<Node> = Vec::new();
        // One with a passage of its own is asked there.
        facts.extend(t.cond.clone().filter(|_| known.passages.is_empty()));
        let mut cases: Vec<String> = Vec::new();
        match t.is() {
            Ty::And(parts) => {
                for part in parts.iter().filter_map(Ty::head) {
                    if self.holds(part, asked) {
                        facts.push(fact(format!("{}({part}({name}))", holds(part)), "True"));
                    }
                }
            }
            Ty::Choice(all) => {
                for case in all.iter().filter_map(Ty::head) {
                    if self.holds(case, asked) {
                        cases.push(case.to_string());
                    }
                }
            }
            is => {
                let item = env.item(&is);
                match (item.as_ref().and_then(Ty::head), is.head()) {
                    (Some(item), Some("List")) if self.holds(item, asked) => {
                        let of = holds(item);
                        let kept =
                            format!("Length(Filtered({name} & ({item} -> Bool = {of}({item}))))");
                        facts.push(fact(kept, &format!("Length({name})")));
                    }
                    (None, Some(of)) if self.holds(of, asked) => {
                        facts.push(fact(format!("{}({of}({name}))", holds(of)), "True"));
                    }
                    _ => {}
                }
            }
        }
        asked.pop();
        let mut text = format!("{0} = Bool\n\n{name} -> {0}\n", holds(name));
        let held = holds(name);
        match (all(facts), &cases[..]) {
            (Some(facts), []) => {
                text += &format!("  {held} = False when Contrary0\n  {held} = True when Facts0\n");
                self.made(&text, &[("Contrary0", contrary(&facts)), ("Facts0", facts)]);
            }
            (None, [_, ..]) => {
                for case in &cases {
                    text += &format!("  {held} = {}({case}) when {name} = {case}\n", holds(case));
                }
                if let Ty::Choice(all) = t.is() {
                    for case in all.iter().filter_map(Ty::head) {
                        if !cases.iter().any(|c| c == case) {
                            text += &format!("  {held} = True when {name} = {case}\n");
                        }
                    }
                }
                self.made(&text, &[]);
            }
            _ => return false,
        }
        true
    }

    /// The place that `name` is kept in, if it has one.
    fn place(&self, name: &str) -> Result<Option<Place>> {
        let env = self.this.env;
        let known = env.known("Place");
        let mut own = known.passages.iter().filter(|p| stands(p, env));
        let Some(p) = own.find(|p| p.inputs[0].head() == Some(name)) else {
            return Ok(None);
        };
        let path = match &p.laws[..] {
            [Law {
                right:
                    Some(Node {
                        kind: Kind::Text(pieces),
                        ..
                    }),
                when: None,
                ..
            }] => match &pieces[..] {
                [Piece::Raw(path)] => path.clone(),
                _ => {
                    return wrong(
                        "a place is one text: `Place = \"todos.json\"`".into(),
                        p.span,
                    )
                }
            },
            _ => {
                return wrong(
                    "a place is one text: `Place = \"todos.json\"`".into(),
                    p.span,
                )
            }
        };
        let own = |name: &str| table(env, name).map(|(key, row)| (name.to_string(), key, row));
        let mut parts = env.parts(&named(name)).into_iter();
        let table = own(name).or_else(|| parts.find_map(|part| own(part.head()?)));
        Ok(Some(Place {
            name: name.to_string(),
            path,
            table,
        }))
    }

    fn node(&self, name: &str) -> Node {
        Node::name(name, self.span)
    }

    fn of(&self, name: &str, args: Vec<Node>) -> Node {
        Node::new(Kind::Of(name.to_string(), args), self.span)
    }

    fn made(&self, text: &str, nodes: &[(&str, Node)]) {
        self.keep(written(text, nodes, self.span));
    }

    fn keep(&self, items: Vec<Item>) {
        for item in &items {
            match item {
                Item::Type(t) => self.this.env.forget(&t.name),
                Item::Passage(p) => self.this.env.forget(p.gives().unwrap_or_default()),
                Item::Example(..) => {}
            }
        }
        self.made.borrow_mut().extend(items);
    }

    /// The table that has the row `row`, by its key.
    fn table(&self, row: &str, key: &str) -> Option<(&Place, &(String, String, String))> {
        let chain = self.this.env.chain(&named(row));
        self.places.iter().find_map(|place| {
            let table = place.table.as_ref()?;
            let holds = table.1 == key && chain.iter().any(|t| t.head() == Some(&table.2));
            holds.then_some((place, table))
        })
    }

    /// Where the rows of a table are read.
    fn rows_of(&self, place: &Place, table: &str, of: Node) -> Node {
        match place.name == table {
            true => of,
            false => self.of(table, vec![of]),
        }
    }

    /// Every passage of the address; gives the first, and the world they
    /// touch.
    fn told(mut self, words: &[Word]) -> Result<(String, Vec<String>)> {
        let env = self.this.env;
        let mut asked: Vec<Step> = Vec::new();
        let mut finds: Vec<Step> = Vec::new();
        // The parts of the address itself.
        for (i, word) in words.iter().enumerate() {
            let Word::Part(node) = word else { continue };
            let part = format!("RoutePart(RouteAsked & WordAt = {})", i + 2);
            let name = match &node.kind {
                Kind::Name(name) if env.is_type(name) => name.clone(),
                Kind::Of(key, row) if row.len() == 1 && row[0].head().is_some() => {
                    let row = row[0].head().unwrap_or_default();
                    let name = key_of(key, row);
                    self.made(&format!("{name} = {key}\n"), &[]);
                    self.find(key, row, self.node(&name), &mut finds, node.span)?;
                    name
                }
                _ => {
                    let part = printer::line(node);
                    return wrong(
                        format!("`{part}` is no part of an address: it is a type, or `Id(Todo)`"),
                        node.span,
                    );
                }
            };
            let as_key = match &node.kind {
                Kind::Of(key, _) => key.clone(),
                _ => name.clone(),
            };
            let is = named(&as_key);
            let value = match (env.root(&is).head(), env.measure(&is)) {
                (_, Some(read)) => format!("{as_key}({read}(Json(Text = {part})))"),
                (Some("Bool"), _) => format!("{as_key}(Bool(Json(Text = {part})))"),
                (Some("Int"), _) => format!("{as_key}(Int(Text = {part}))"),
                _ => format!("{as_key}(Text = {part})"),
            };
            asked.push(Step {
                value: self.said(&value),
                name: name.clone(),
                fails: UNKNOWN,
            });
            self.names.insert(name.clone(), named(&name));
            asked.extend(self.checked(&name, UNKNOWN));
        }
        // What the request carries.
        for node in self.p.inputs.iter() {
            if route(self.p).is_some_and(|(.., input)| input == node) {
                continue;
            }
            let Kind::Name(name) = &node.kind else {
                return wrong("a request carries things by their names".into(), node.span);
            };
            if !env.is_type(name) {
                return wrong(format!("`{name}` is not known here"), node.span);
            }
            let parts = env.parts(&named(name));
            let text = "Json(RouteBody)";
            if !asked.iter().any(|step| step.name == "RouteBody") {
                asked.push(Step {
                    name: "RouteBody".to_string(),
                    value: self.said("Text(Chunks(Request))"),
                    fails: MALFORMED,
                });
            }
            let field = crate::derive::snake_case(name);
            let field = format!("Field({text} & \"{field}\")");
            let value = match parts.is_empty() {
                true => self.read_as(name, &field),
                false => self.read_as(name, text),
            };
            asked.push(Step {
                name: name.clone(),
                value: self.said(&value),
                fails: MALFORMED,
            });
            self.names.insert(name.clone(), named(name));
            asked.extend(self.checked(name, MALFORMED));
            for part in &parts {
                let known = part
                    .head()
                    .and_then(|part| Some((part, part.split_once('0')?)));
                if let Some((part, (key, row))) = known {
                    let of = self.of(part, vec![self.node(name)]);
                    self.find(key, row, of, &mut finds, node.span)?;
                }
            }
        }
        let mut world: Vec<String> = { self.p.world.iter() }
            .filter_map(|w| w.head().map(str::to_string))
            .filter(|name| !self.names.contains_key(name))
            .collect();
        for row in &self.rows {
            self.names.insert(row.name.clone(), named(&row.name));
        }
        let changed = self.changed()?;
        let read = self.places.iter().map(|place| {
            let first = match &place.table {
                Some((table, ..)) if *table == place.name => "[]",
                _ => "",
            };
            let text = format!(
                "Json(PlaceRead(PlacePath = \"{}\" & PlaceText = \"{first}\"))",
                place.path
            );
            Step {
                name: place.name.clone(),
                value: self.said(&self.read_as(&place.name, &text)),
                fails: BROKEN,
            }
        });
        let kept = read.flat_map(|step| {
            let held = self.checked(&step.name, BROKEN);
            [Some(step), held].into_iter().flatten()
        });
        let read: Vec<Step> = kept.collect();
        let refused = self.settled(changed.as_deref(), &world)?;
        if !self.places.is_empty() {
            world.push("Disk".to_string());
        }
        world.sort();
        world.dedup();
        let looks = |status| -> Result<bool> {
            for step in asked.iter().filter(|step| step.fails == status) {
                if step.name.is_empty() || self.reads(&step.name, step)?.answers.len() > 1 {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        let may = [
            (MALFORMED, looks(MALFORMED)?),
            (UNKNOWN, looks(UNKNOWN)? || !finds.is_empty()),
            (BROKEN, !read.is_empty() || refused),
        ];
        self.announced(&may)?;
        let first = self.steps(asked, read, finds, changed.as_deref(), &world)?;
        if changed.is_some() {
            world.extend(HOLDS.map(str::to_string));
        }
        Ok((first, world))
    }

    /// The `name` that `text`, some JSON, says.
    fn read_as(&self, name: &str, text: &str) -> String {
        let (env, is) = (self.this.env, named(name));
        let measure = env.measure(&is);
        let read = match (env.root(&is).head(), measure.as_deref()) {
            (_, Some(measure)) => measure,
            (Some("Bool"), _) => "Bool",
            (Some("Int"), _) => "Number",
            (Some("Text"), _) => "Decoded",
            _ => return format!("{name}({text})"),
        };
        format!("{name}({read}({text}))")
    }

    /// An expression in the source's words.
    fn said(&self, text: &str) -> Node {
        let text = format!("X -> X0\n  X0 = {text}\n");
        match written(&text, &[], self.span).pop() {
            Some(Item::Passage(mut p)) => p.laws.remove(0).right.expect("a value is said"),
            _ => unreachable!("a passage is written"),
        }
    }

    fn scope(&self) -> Scope {
        let mut names = self.names.clone();
        for name in ["Request", "RouteAsked", "RouteBody"] {
            names.insert(name.to_string(), named(name));
        }
        Scope {
            names,
            ..Scope::default()
        }
    }

    /// Whether what was read as a `name` is one, where that is a question.
    fn checked(&self, name: &str, fails: i64) -> Option<Step> {
        self.holds(name, &mut vec![]).then(|| Step {
            name: String::new(),
            value: self.said(&format!("Holds0{name}({name})")),
            fails,
        })
    }

    /// Look `row` up by its `key`, a value.
    fn find(
        &mut self,
        key: &str,
        row: &str,
        value: Node,
        finds: &mut Vec<Step>,
        span: Span,
    ) -> Result<()> {
        let Some((place, (table, _, is))) = self.table(row, key) else {
            return wrong(
                format!(
                    "`{key}({row})` is looked for in a table, and the header names none after `!`"
                ),
                span,
            );
        };
        let (found, is) = (format!("Found0{table}"), is.clone());
        let rows = self.rows_of(place, table, self.node(&place.name));
        finds.push(Step {
            name: row.to_string(),
            value: self.of(&found, vec![value, rows]),
            fails: UNKNOWN,
        });
        self.rows.push(Row {
            name: row.to_string(),
            is,
        });
        Ok(())
    }

    /// The statuses the header names, and what each sends.
    fn statuses(&self) -> Result<Vec<(i64, Option<&Node>)>> {
        let each = self.p.answers.iter().map(|answer| {
            let of = match &answer.kind {
                Kind::And(parts) => &parts[..],
                _ => std::slice::from_ref(answer),
            };
            match of {
                [Node {
                    kind: Kind::Int(status),
                    ..
                }] => Ok((*status, None)),
                [Node {
                    kind: Kind::Int(status),
                    ..
                }, sent] => Ok((*status, Some(sent))),
                _ => wrong(
                    "an address answers a status, and what goes with it: `200 & Todos`".into(),
                    answer.span,
                ),
            }
        });
        each.collect()
    }

    /// The header names each status the address may answer, and no other.
    fn announced(&self, may: &[(i64, bool)]) -> Result<()> {
        let statuses = self.statuses()?;
        for (status, may) in may {
            let is_said = self.laws_of(*status).next().is_some();
            match statuses.iter().any(|(said, _)| said == status) {
                false if *may => {
                    let why = match *status {
                        MALFORMED => "what it is sent may be malformed",
                        UNKNOWN => "what it names may not exist",
                        _ => "something may fail",
                    };
                    return wrong(
                        format!("this may answer `{status}`, as {why}: the header names it"),
                        self.span,
                    );
                }
                true if !*may && !is_said => {
                    return wrong(format!("nothing here answers `{status}`"), self.span)
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn laws_of(&self, status: i64) -> impl Iterator<Item = &Law> {
        let is_status = move |law: &&Law| law.left.kind == Kind::Int(status);
        self.p.laws.iter().filter(is_status)
    }

    /// The place this address changes.
    fn changed(&self) -> Result<Option<String>> {
        let mut changed: Option<String> = None;
        for law in &self.p.laws {
            let Kind::New(of) = &law.left.kind else {
                continue;
            };
            if matches!(of.head(), Some("Errors" | "Output")) {
                continue;
            }
            let owner = self.owner(of)?;
            let place = match self.places.iter().find(|place| place.name == owner) {
                Some(place) => place,
                None => {
                    let of = self.rows.iter().find(|row| row.name == owner);
                    let is = of.map_or(&owner, |row| &row.is);
                    let mut holds = self.places.iter();
                    let holds =
                        holds.find(|place| matches!(&place.table, Some((_, _, row)) if row == is));
                    match holds {
                        Some(place) => place,
                        None => {
                            return wrong(
                                format!("`{owner}` changes here, and the header names no place that holds it after `!`"),
                                law.span,
                            )
                        }
                    }
                }
            };
            if changed.as_ref().is_some_and(|other| *other != place.name) {
                let other = changed.unwrap_or_default();
                return wrong(
                    format!(
                        "`{other}` and `{}` change together, and only one place changes in one go: put them in one",
                        place.name
                    ),
                    law.span,
                );
            }
            if !law.acts {
                return wrong(
                    "this line changes the world: it starts with `!`".into(),
                    law.span,
                );
            }
            changed = Some(place.name.clone());
        }
        Ok(changed)
    }

    /// Whose value `node` is: `State` is that of the todo.
    fn owner(&self, node: &Node) -> Result<String> {
        match &node.kind {
            Kind::Of(_, of) if of.len() == 1 => self.owner(&of[0]),
            Kind::Old(of) | Kind::New(of) => self.owner(of),
            Kind::Name(name) => {
                let env = self.this.env;
                let is_row =
                    |place: &Place| matches!(&place.table, Some((_, _, row)) if row == name);
                if self.names.contains_key(name) || self.places.iter().any(is_row) {
                    return Ok(name.clone());
                }
                let mut owners: Vec<&String> = { self.names.iter() }
                    .filter(|(_, is)| env.part(is, name).is_some())
                    .map(|(owner, _)| owner)
                    .collect();
                owners.sort();
                match owners[..] {
                    [one] => Ok(one.clone()),
                    [] => wrong(format!("nothing here has a `{name}`"), node.span),
                    [one, other, ..] => wrong(
                        format!("whose `{name}` is not said: `{name}({one})` or `{name}({other})`"),
                        node.span,
                    ),
                }
            }
            _ => wrong("this has no before and after".into(), node.span),
        }
    }

    /// `old State` as `State(Todo)`, `new State` as that of the new one.
    fn then(&self, node: &Node) -> Result<Node> {
        let failed = RefCell::new(None);
        let side = |of: &Node, is_new: bool| -> Result<Node> {
            let owner = self.owner(of)?;
            let after = match is_new {
                true => format!("New0{owner}"),
                false => owner.clone(),
            };
            let bare = matches!(&of.kind, Kind::Name(name) if *name != owner);
            let value = of.mapped(&|n| match &n.kind {
                Kind::Name(name) if *name == owner => Some(self.node(&after)),
                _ => None,
            });
            Ok(match (&of.kind, bare) {
                (Kind::Name(name), true) => self.of(name, vec![self.node(&after)]),
                _ => value,
            })
        };
        let out = node.mapped(&|n| {
            let told = match &n.kind {
                Kind::Old(of) if !matches!(of.head(), Some("Errors" | "Output")) => side(of, false),
                Kind::New(of) if !matches!(of.head(), Some("Errors" | "Output")) => side(of, true),
                _ => return None,
            };
            match told {
                Ok(told) => Some(Node {
                    span: n.span,
                    ..told
                }),
                Err(error) => {
                    failed.borrow_mut().get_or_insert(error);
                    None
                }
            }
        });
        match failed.into_inner() {
            Some(error) => Err(error),
            None => Ok(out),
        }
    }

    /// The passage that settles the reply once all is read; whether a line of
    /// it may be refused.
    fn settled(&mut self, changed: Option<&str>, world: &[String]) -> Result<bool> {
        let statuses = self.statuses()?;
        let mut names: Vec<(String, Node, Option<Node>)> = Vec::new();
        let mut checks: Vec<Node> = Vec::new();
        let mut acting: Vec<Option<Node>> = Vec::new();
        let mut effects: Vec<Law> = Vec::new();
        // What each line changes, by whose it is.
        let mut wholes: Vec<(String, Node, Option<Node>, Span)> = Vec::new();
        let mut parts: Vec<(String, String, Node, Option<Node>, Span)> = Vec::new();
        for law in &self.p.laws {
            let when = law.when.as_ref().map(|when| self.then(when)).transpose()?;
            let right = law.right.as_ref().map(|r| self.then(r)).transpose()?;
            match (&law.left.kind, right) {
                (Kind::Int(status), None) => {
                    if !statuses.iter().any(|(said, _)| said == status) {
                        return wrong(
                            format!("`{status}` is answered here: the header names it"),
                            law.span,
                        );
                    }
                }
                (Kind::New(of), Some(right)) => {
                    if matches!(of.head(), Some("Errors" | "Output")) {
                        effects.push(Law {
                            right: Some(right),
                            when,
                            ..law.clone()
                        });
                        continue;
                    }
                    acting.push(when.clone());
                    let owner = self.owner(of)?;
                    let part = match &of.kind {
                        Kind::Name(name) if *name == owner => None,
                        Kind::Name(part) => Some(part.clone()),
                        Kind::Of(part, _) => Some(part.clone()),
                        _ => None,
                    };
                    match part {
                        None => wholes.push((owner, right, when, law.span)),
                        Some(part) => parts.push((owner, part, right, when, law.span)),
                    }
                }
                (Kind::Name(name), Some(right)) if self.this.env.is_type(name) => {
                    names.push((name.clone(), right, when));
                }
                (_, right) if law.acts && right.is_none() => effects.push(law.clone()),
                (_, right) => {
                    let left = self.then(&law.left)?;
                    let fact = match right {
                        Some(right) => Node::new(
                            Kind::Compare(vec![left, right], vec![Sign::Equal]),
                            law.span,
                        ),
                        None => left,
                    };
                    checks.push(match when {
                        Some(when) => Node::new(Kind::Or(vec![contrary(&when), fact]), law.span),
                        None => fact,
                    });
                }
            }
        }
        // Lines that change something in the same cases need no other.
        let same = acting.windows(2).all(|two| two[0] == two[1]);
        let holds = |when: Option<Node>| if same { None } else { when };
        let mut owners: Vec<String> = Vec::new();
        for owner in wholes
            .iter()
            .map(|w| &w.0)
            .chain(parts.iter().map(|p| &p.0))
        {
            if !owners.contains(owner) {
                owners.push(owner.clone());
            }
        }
        let mut news: Vec<(String, Node, Option<Node>)> = Vec::new();
        for owner in &owners {
            let new = format!("New0{owner}");
            let is = self.is_of(owner);
            let mut said = wholes.iter().filter(|w| w.0 == *owner);
            if let Some((_, right, when, span)) = said.next() {
                let mut cases = vec![when.clone()];
                self.changes(owner, &new, right, when, &is, same, &mut news, *span)?;
                for (_, right, when, span) in said {
                    if same {
                        return wrong(format!("`{owner}` changes twice here"), *span);
                    }
                    cases.push(when.clone());
                    self.changes(owner, &new, right, when, &is, same, &mut news, *span)?;
                }
                if let Some(other) = parts.iter().find(|p| p.0 == *owner) {
                    return wrong(format!("`{owner}` changes twice here"), other.4);
                }
                let stays = cases.into_iter().map(|when| when.map(|w| contrary(&w)));
                if let (false, Some(stays), true) = (
                    same,
                    stays.collect::<Option<Vec<_>>>(),
                    self.names.contains_key(owner),
                ) {
                    news.push((new, self.node(owner), all(stays)));
                }
                continue;
            }
            let mut values: Vec<Node> = Vec::new();
            let mut said: Vec<&str> = Vec::new();
            for (of, part, right, when, span) in &parts {
                if of != owner {
                    continue;
                }
                let value = format!("New0{part}0{owner}");
                if said.contains(&&part[..]) && same {
                    return wrong(
                        format!("the `{part}` of `{owner}` changes twice here"),
                        *span,
                    );
                }
                let right = Node::new(Kind::Called(part.clone(), Box::new(right.clone())), *span);
                news.push((value.clone(), right, holds(when.clone())));
                if said.contains(&&part[..]) {
                    continue;
                }
                said.push(part);
                let mut cases = parts.iter().filter(|p| p.0 == *owner && p.1 == *part);
                let stays = cases.try_fold(vec![], |mut all, p| {
                    all.push(contrary(p.3.as_ref()?));
                    Some(all)
                });
                if let (false, Some(stays)) = (same, stays) {
                    let old = self.of(part, vec![self.node(owner)]);
                    news.push((value.clone(), old, all(stays)));
                }
                let called = Kind::Called(part.clone(), Box::new(self.node(&value)));
                values.push(Node::new(called, *span));
            }
            let whole = self.node(owner);
            let parts = { self.this }.changed(&whole, &named(&is), &values, &self.scope());
            news.push((new, self.of(&is, parts), None));
        }
        if let Some(place) = changed {
            self.kept(place, &owners, &wholes, same, &mut news)?;
            if self.holds(place, &mut vec![]) {
                let held = format!("Holds0{place}");
                checks.push(self.of(&held, vec![self.node(&format!("New0{place}"))]));
            }
        }
        self.replies(
            statuses, names, news, checks, acting, effects, changed, world,
        )
    }

    /// What the thing called `name` is made as.
    fn is_of(&self, name: &str) -> String {
        let row = self.rows.iter().find(|row| row.name == name);
        row.map_or(name.to_string(), |row| row.is.clone())
    }

    /// `new Todo = …`, given all its parts or changed from another.
    #[allow(clippy::too_many_arguments)]
    fn changes(
        &self,
        owner: &str,
        new: &str,
        right: &Node,
        when: &Option<Node>,
        is: &str,
        same: bool,
        news: &mut Vec<(String, Node, Option<Node>)>,
        span: Span,
    ) -> Result<()> {
        let value = match &right.kind {
            Kind::And(parts) => self.of(is, parts.clone()),
            Kind::Compare(sides, signs) if signs.iter().all(|sign| *sign == Sign::Equal) => {
                self.of(is, called(sides))
            }
            Kind::With(..) | Kind::Without(..) => right.clone(),
            _ if self.names.contains_key(owner) => right.clone(),
            _ => return wrong(format!("a `{is}` is made of its parts"), span),
        };
        let when = if same { None } else { when.clone() };
        news.push((new.to_string(), value, when));
        Ok(())
    }

    /// The place after the lines that change what it holds.
    fn kept(
        &self,
        place: &str,
        owners: &[String],
        wholes: &[(String, Node, Option<Node>, Span)],
        same: bool,
        news: &mut Vec<(String, Node, Option<Node>)>,
    ) -> Result<()> {
        let mut rows = owners.iter().filter(|owner| *owner != place).peekable();
        if rows.peek().is_none() {
            return Ok(());
        }
        let known = self.places.iter().find(|p| p.name == place);
        let known = known.expect("the place that changes is one of the header's");
        let (table, key, _) = known.table.as_ref().expect("a row is in a table");
        let own = if table == place { "" } else { "Rows0" };
        let new = format!("New0{own}{table}");
        if owners.iter().any(|owner| owner == place) {
            return wrong(
                format!("`{place}` and what it holds both change here: say one of them"),
                self.span,
            );
        }
        let old = self.rows_of(known, table, self.node(place));
        let put = |row: &str, of: Node| {
            let after = self.node(&format!("New0{row}"));
            let key = self.of(key, vec![after.clone()]);
            self.of(&format!("Put0{table}"), vec![key, after, of])
        };
        // One made in some cases only is put there in those.
        let row = rows.next().expect("a row changes");
        let alone = wholes.iter().filter(|w| w.0 == *row);
        let cases: Option<Vec<Node>> = alone.map(|w| w.2.clone()).collect();
        let made_in =
            cases.filter(|cases| !same && !cases.is_empty() && !self.names.contains_key(row));
        match made_in {
            Some(cases) if rows.peek().is_none() => {
                let stays = all(cases.iter().map(contrary).collect());
                for case in cases {
                    news.push((new.clone(), put(row, old.clone()), Some(case)));
                }
                news.push((new.clone(), old, stays));
            }
            Some(_) => {
                return wrong(
                    format!("a new `{row}` is made in some cases, and others change beside it: say them apart"),
                    self.span,
                )
            }
            None => {
                let first = put(row, old);
                let whole = rows.fold(first, |of, row| put(row, of));
                news.push((new.clone(), whole, None));
            }
        }
        if table != place {
            let rows = Kind::Called(table.clone(), Box::new(self.node(&new)));
            let rows = [Node::new(rows, self.span)];
            let old = self.node(place);
            let parts = { self.this }.changed(&old, &named(place), &rows, &self.scope());
            news.push((format!("New0{place}"), self.of(place, parts), None));
        }
        Ok(())
    }

    /// The laws of the reply, a status each.
    #[allow(clippy::too_many_arguments)]
    fn replies(
        &self,
        statuses: Vec<(i64, Option<&Node>)>,
        names: Vec<(String, Node, Option<Node>)>,
        news: Vec<(String, Node, Option<Node>)>,
        checks: Vec<Node>,
        acting: Vec<Option<Node>>,
        effects: Vec<Law>,
        changed: Option<&str>,
        world: &[String],
    ) -> Result<bool> {
        let settled = format!("Settled0At{}", self.at);
        let mut scope = self.scope();
        let mut laws: Vec<Law> = effects;
        let law = |left: &str, right: Node, when: Option<Node>| Law {
            acts: false,
            left: self.node(left),
            span: right.span,
            right: Some(right),
            when,
        };
        for (name, right, when) in names.into_iter().chain(news) {
            if !self.this.env.is_type(&name) {
                let told = self.this.told_by(&right, &scope);
                let is = self.this.env.infer(&told, &scope);
                self.made(&format!("{name} = {}\n", spelled(is.asked())), &[]);
            }
            scope.names.entry(name.clone()).or_insert(named(&name));
            laws.push(law(&name, right, when));
        }
        let mut unsaid = Vec::new();
        let mut said = Vec::new();
        for (status, sent) in &statuses {
            let mut own = self.laws_of(*status).peekable();
            if own.peek().is_none() && ![MALFORMED, UNKNOWN, BROKEN].contains(status) {
                unsaid.push((*status, *sent));
            }
            for own in own {
                let when = own.when.as_ref().map(|when| self.then(when)).transpose()?;
                said.push((*status, *sent, when, own.span));
            }
        }
        let holds = all(checks.clone());
        // Each reply, when, and whether it is one only where `holds`.
        let mut replies: Vec<(Law, bool)> = Vec::new();
        let mut add = |status: i64, sent: Option<&Node>, conds: Vec<Node>, done: bool, span| {
            let answer = self.answer(status, sent, changed, &scope)?;
            let reply = law(&settled, answer, all(conds));
            replies.push((Law { span, ..reply }, done));
            Ok(())
        };
        let mut others = Vec::new();
        for (status, sent, when, span) in said {
            if let Some(when) = &when {
                others.push(contrary(when));
            }
            add(status, sent, when.into_iter().collect(), status < 300, span)?;
        }
        if let [(_, _), (status, _), ..] = unsaid[..] {
            return wrong(
                format!("nothing says when this answers `{status}`"),
                self.span,
            );
        }
        // What is done is answered where a line does it, or where no other
        // status is.
        let done: Option<Vec<Node>> = match acting.is_empty() {
            true => None,
            false => acting.into_iter().collect(),
        };
        let done = match done {
            Some(mut cases) => {
                cases.dedup();
                match cases.len() {
                    1 => cases.pop(),
                    _ => Some(Node::new(Kind::Or(cases), self.span)),
                }
            }
            None => all(others),
        };
        if let Some((status, sent)) = unsaid.pop() {
            add(
                status,
                sent,
                done.clone().into_iter().collect(),
                true,
                self.span,
            )?;
        }
        let passage = |laws: Vec<Law>| {
            let mut spoken: Vec<String> = Vec::new();
            for law in &laws {
                let sides = [law.right.as_ref(), law.when.as_ref()];
                for side in sides.into_iter().flatten() {
                    super::cases::each_name(side, &mut |name| spoken.push(name.to_string()));
                }
            }
            // `new Todos` is made though nothing sends it: the place keeps it.
            let is_spoken = |law: &Law| match &law.left.kind {
                Kind::Name(name) if name.starts_with("New0") => spoken.contains(name),
                _ => true,
            };
            let mut inputs: Vec<Node> = self.names.keys().map(|name| self.node(name)).collect();
            inputs.sort_by_key(|n| n.head().map(str::to_string));
            if inputs.is_empty() {
                inputs.push(self.node("Nothing"));
            }
            Passage {
                inputs,
                answers: vec![self.node(&settled)],
                world: world.iter().map(|w| self.node(w)).collect(),
                bounds: vec![],
                laws: laws.into_iter().filter(is_spoken).collect(),
                operation: None,
                span: self.span,
            }
        };
        self.made(&format!("{settled} = HttpAnswer\n"), &[]);
        if let Some(holds) = holds {
            // What the lines say by themselves is looked at first.
            let said = replies.iter().map(|(reply, _)| reply.clone());
            self.this
                .refusals(&passage(laws.iter().cloned().chain(said).collect()))?;
            let conds = done.into_iter().chain([contrary(&holds)]).collect();
            for (reply, is_done) in &mut replies {
                if *is_done {
                    reply.when = all({ reply.when.take().into_iter() }
                        .chain([holds.clone()])
                        .collect());
                }
            }
            let broken = self.answer(BROKEN, None, changed, &scope)?;
            replies.push((law(&settled, broken, all(conds)), false));
        }
        laws.extend(replies.into_iter().map(|(reply, _)| reply));
        let mut p = passage(laws);
        let refusals = self.this.refusals(&p)?;
        let may = !checks.is_empty() || !refusals.is_empty();
        if !refusals.is_empty() {
            // What is refused is no reply: this goes wrong.
            let (told, given) = (format!("Told0At{}", self.at), &p.inputs);
            let given: Vec<&str> = given.iter().filter_map(Node::head).collect();
            let given = given.join(" & ");
            let gone: Vec<String> = refusals.iter().map(spelled).collect();
            let (touched, gone) = (touching(world), gone.join(" | "));
            let of = if given == "Nothing" { "" } else { &given };
            self.made(
                &format!(
                    "{told} = HttpAnswer

{given} -> {settled}{touched}
  {settled} = HttpRefused(HttpStatus = {BROKEN}) when {told}({of}) = ({gone})
  {settled} = {told} when {told}({of}) = {told}
"
                ),
                &[],
            );
            p.answers = vec![self.node(&told)];
            p.answers
                .extend(refusals.iter().map(|gone| self.node(&spelled(gone))));
            for law in &mut p.laws {
                if law.left.head() == Some(&settled) {
                    law.left = self.node(&told);
                }
            }
        }
        self.keep(vec![Item::Passage(p)]);
        Ok(may)
    }

    /// The answer `status`, and what it sends in the words of its type.
    fn answer(
        &self,
        status: i64,
        sent: Option<&Node>,
        changed: Option<&str>,
        scope: &Scope,
    ) -> Result<Node> {
        let env = self.this.env;
        let text = |of: &str, node: Node| self.of(of, vec![node]);
        let raw = |said: &str| {
            let pieces = match said {
                "" => vec![],
                said => vec![Piece::Raw(said.to_string())],
            };
            Node::new(Kind::Text(pieces), self.span)
        };
        let (body, mime) = match sent {
            None => (raw(""), ""),
            Some(sent) => {
                let sent = self.this.told_by(&self.then(sent)?, scope);
                let is = env.infer(&sent, scope);
                let chain = env.chain(is.asked());
                let mut heads = chain.iter().filter_map(Ty::head);
                match heads.find(|head| matches!(*head, "Html" | "Json" | "Text")) {
                    Some("Html") => (text("Text", sent), "text/html; charset=utf-8"),
                    Some("Json") => (text("Text", sent), "application/json"),
                    Some("Text") => (text("Text", sent), "text/plain; charset=utf-8"),
                    // A list is written by the name of its type.
                    _ if is.asked().head() == Some("List") => {
                        let name = format!("Sent0At{}In{status}", self.at);
                        self.made(&format!("{name} = {}\n", spelled(is.asked())), &[]);
                        let sent = self.of(&name, vec![sent]);
                        (text("Text", text("Encoded", sent)), "application/json")
                    }
                    _ => (text("Text", text("Encoded", sent)), "application/json"),
                }
            }
        };
        let kept = match changed.filter(|_| status < 300) {
            Some(place) => text("Text", text("Encoded", self.node(&format!("New0{place}")))),
            None => raw(""),
        };
        let called = |name: &str, of: Node| {
            Node::new(Kind::Called(name.to_string(), Box::new(of)), self.span)
        };
        Ok(self.of(
            "HttpAnswer",
            vec![
                called("HttpBody", body),
                called("HttpMime", raw(mime)),
                called("HttpStatus", Node::new(Kind::Int(status), self.span)),
                called("PlaceText", kept),
            ],
        ))
    }

    /// The passage to what `step` reads, called `name`.
    fn reads(&self, name: &str, step: &Step) -> Result<Passage> {
        let known = self.scope().names;
        let mut given: Vec<String> = Vec::new();
        step.value.each(&mut |n| match &n.kind {
            Kind::Name(n) if known.contains_key(n) && !given.contains(n) => given.push(n.clone()),
            _ => {}
        });
        given.sort();
        if given.is_empty() {
            given.push("Nothing".to_string());
        }
        let mut p = Passage {
            inputs: given.iter().map(|name| self.node(name)).collect(),
            answers: vec![self.node(name)],
            world: match step.fails {
                BROKEN => vec![self.node("Disk")],
                _ => vec![],
            },
            bounds: vec![],
            laws: vec![Law {
                acts: false,
                left: self.node(name),
                right: Some(step.value.clone()),
                when: None,
                span: self.span,
            }],
            operation: None,
            span: self.span,
        };
        let refusals = self.this.refusals(&p)?;
        let refusals = refusals.iter().map(|gone| self.node(&spelled(gone)));
        p.answers.extend(refusals);
        Ok(p)
    }

    /// One passage for each thing read, each going on to the next; gives the
    /// first.
    fn steps(
        &self,
        asked: Vec<Step>,
        read: Vec<Step>,
        finds: Vec<Step>,
        changed: Option<&str>,
        world: &[String],
    ) -> Result<String> {
        let mut whole: Vec<String> = world.to_vec();
        if changed.is_some() {
            whole.extend(HOLDS.map(str::to_string));
            whole.sort();
            whole.dedup();
        }
        let (whole, touched) = (touching(&whole), touching(world));
        let list = |names: &[String]| {
            let mut names = names.to_vec();
            names.sort();
            names.join(" & ")
        };
        let mut names = vec!["Request".to_string(), "RouteAsked".to_string()];
        let count = asked.len() + usize::from(changed.is_some()) + read.len() + finds.len();
        // The step `at`, given what is known by then, one of it as said here.
        let step = |at: usize, names: &[String], said: Option<(&str, &str)>| {
            let given = { names.iter() }
                .filter(|name| at <= count || self.names.contains_key(*name))
                .map(|name| match said {
                    Some((of, value)) if of == name => value.to_string(),
                    _ => name.clone(),
                });
            let given = list(&given.collect::<Vec<_>>());
            match at <= count {
                true => format!("Step0At{}From{at}({given})", self.at),
                false => format!("Settled0At{}({given})", self.at),
            }
        };
        let first = step(1, &names, None);
        let before = asked.len();
        let mut at = 1;
        let mut held = changed;
        let mut steps = asked.into_iter().chain(read).chain(finds);
        while at <= count {
            let now = format!("Step0At{}From{at}", self.at);
            let given = list(&names);
            let is_before = at <= before + 1 && held.is_some();
            let world = if is_before { &whole } else { &touched };
            let head = format!("{now} = HttpAnswer\n\n{given} -> {now}{world}\n");
            if at == before + 1 {
                if let Some(place) = held.take() {
                    let place = self.places.iter().find(|p| p.name == place);
                    let path = &place.expect("it is one of the header's").path;
                    let lock = format!("PlaceLock(PlacePath = \"{path}\")");
                    let (next, held) = (step(at + 1, &names, None), format!("Held0At{}", self.at));
                    let refused = format!("HttpRefused(HttpStatus = {BROKEN})");
                    let done = "PlaceDone(PlaceLock & PlaceText(HttpAnswer))";
                    let text = format!(
                        "{head}  {now} = {refused} when {lock} = IoError
  {now} = {held}({given} & PlaceLock) when {lock} = PlaceLock

{held} = HttpAnswer

{} -> {held}{touched}
  HttpAnswer = {next}
  {held} = {refused} when {done} = False
  {held} = HttpAnswer when {done} = True
",
                        list(&[&names[..], &["PlaceLock".to_string()]].concat())
                    );
                    self.made(&text, &[]);
                    at += 1;
                    continue;
                }
            }
            let one = steps.next().expect("each step is one of the three");
            let refused = format!("HttpRefused(HttpStatus = {})", one.fails);
            let name = &one.name;
            let text = if name.is_empty() {
                let next = step(at + 1, &names, None);
                format!("{head}  {now} = {refused} when Value0 = False\n  {now} = {next} when Value0 = True\n")
            } else {
                let got = format!("Got0At{}From{at}", self.at);
                self.made(&format!("{got} = {name}\n"), &[]);
                let read = self.reads(&got, &one)?;
                names.push(name.clone());
                let given: Vec<&str> = read.inputs.iter().filter_map(Node::head).collect();
                let given = match given[..] {
                    ["Nothing"] => String::new(),
                    _ => given.join(" & "),
                };
                let gone: Vec<&str> = read.answers[1..].iter().filter_map(Node::head).collect();
                let gone = gone.join(" | ");
                let text = if gone.is_empty() {
                    let value = format!("{name} = {got}({given})");
                    let next = step(at + 1, &names, Some((name, &value)));
                    format!("{head}  {now} = {next}\n")
                } else {
                    let value = format!("{name} = {got}");
                    let next = step(at + 1, &names, Some((name, &value)));
                    format!(
                        "{head}  {now} = {refused} when {got}({given}) = ({gone})
  {now} = {next} when {got}({given}) = {got}
"
                    )
                };
                self.keep(vec![Item::Passage(read)]);
                text
            };
            self.made(&text, &[("Value0", one.value)]);
            at += 1;
        }
        Ok(first)
    }
}

/// `Label & Count = Step & Size`, the sides of its `=`: a Label, the Step as
/// a Count, a Size.
fn called(sides: &[Node]) -> Vec<Node> {
    let mut out: Vec<Node> = Vec::new();
    for side in sides {
        let mut parts = match &side.kind {
            Kind::And(parts) => parts.clone(),
            _ => vec![side.clone()],
        };
        if let Some(name) = out.pop() {
            let value = Box::new(parts.remove(0));
            let called = Kind::Called(name.head().unwrap_or_default().to_string(), value);
            out.push(Node::new(called, name.span));
        }
        out.append(&mut parts);
    }
    out
}

/// `message`, the names made here told as the source writes them:
/// `new Todo`, `409`.
pub fn plain(message: &str) -> String {
    let pieces = message.split('`').map(|piece| {
        let reply = piece.contains("0At") && piece.contains(" = HttpAnswer(");
        if let (true, Some((_, status))) = (reply, piece.split_once("HttpStatus = ")) {
            return status.chars().take_while(char::is_ascii_digit).collect();
        }
        let mut out = String::new();
        let mut rest = piece;
        while let Some(at) = rest.find(|c: char| c.is_ascii_uppercase()) {
            let (before, name) = rest.split_at(at);
            let end = name.find(|c: char| !c.is_ascii_alphanumeric());
            let (name, after) = name.split_at(end.unwrap_or(name.len()));
            out += before;
            out += &match name.split('0').collect::<Vec<_>>()[..] {
                _ if !is_made(name) => name.to_string(),
                ["New", "Rows", of] | ["New", of] => format!("new {of}"),
                ["New", part, of] => format!("new {part}({of})"),
                [key, row] => format!("{key}({row})"),
                _ => name.to_string(),
            };
            rest = after;
        }
        out + rest
    });
    pieces.collect::<Vec<String>>().join("`")
}
