//! Interpret a collection by its ordered word. Less and Greater stand
//! for arbitrary blocks, including empty ones. Equal is at most one
//! entry. For a total preorder, cutting this word at a node gives
//! a finite set of symbolic rows. The same contract applies to a child
//! by induction. Equality-only scans instead split at the first match.
//! Their suffix need not be ordered and may contain another match.
use super::decompose::{solve, Plan, Problem};
use std::cmp::Ordering::{self, Equal, Greater, Less};
use std::collections::BTreeMap;

const MISS: &str = "F(Less ++ Greater)";
const HIT: &str = "F(Less ++ [Equal] ++ Greater)";
const ERASE: &str = "Less ++ Greater";
const KEEP: &str = "Less ++ [Equal] ++ Greater";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Carrier {
    Map,
    Set,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Image {
    Keep,
    Drop,
    Put,
    Value,
    Flag(bool),
}

struct Contract {
    carrier: Carrier,
    scan: bool,
    message: String,
    key: String,
    miss: Image,
    hit: Image,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Row {
    Unknown,
    Empty,
    // Order of the search key relative to this entry. The flag says
    // whether the sought equivalence class occurs in a recursive field.
    Full(Ordering, bool),
}

#[derive(Clone, Copy)]
enum Probe {
    Expose,
    Compare,
}

// Each block is an independent word variable. A block of rank Equal
// denotes exactly one entry. Pivot and Incoming remain distinguishable
// even for equivalent keys, so replacing a value cannot pass as keeping it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Left(Ordering),
    Pivot(Ordering),
    Right(Ordering),
    Incoming,
}
use Part::*;

impl Part {
    fn rank(&self) -> Ordering {
        match self {
            Left(o) | Pivot(o) | Right(o) => *o,
            Incoming => Equal,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Word(Vec<Part>),
    Found(Option<Part>),
    Flag(bool),
}
use Answer::*;

impl Contract {
    fn parse(
        input: &str,
        output: &str,
        laws: &[(&str, &str)],
        types: &BTreeMap<&str, &str>,
    ) -> Result<Self, String> {
        // Recover the command and its key from the input type. No
        // operation name determines whether an existing entry survives.
        let boolean = types.get(output) == Some(&"Bool");
        let scan = input.starts_with("<T>(");
        let (carrier, message, key, can_put) = match (input, output) {
            ("<K: Ord, V>(Map<K, V> * Key<K>)", _) if boolean => {
                (Carrier::Map, output, "Key".into(), false)
            }
            ("<T>(Set<T> * T)", _) if boolean => (Carrier::Set, output, "T".into(), false),
            ("<T>(Remove<T> * Set<T>)", "Set<T>") if types.get("Remove<T>") == Some(&"T") => {
                (Carrier::Set, "Remove", "Remove".into(), false)
            }
            ("<K: Ord, V>(Map<K, V> * Key<K>)", "Option<Value<V>>") => {
                (Carrier::Map, "Value", "Key".into(), false)
            }
            (_, "Map<K, V>") => {
                let ty = input
                    .strip_prefix("<K: Ord, V>(")
                    .and_then(|s| s.strip_suffix(')'))
                    .and_then(|s| {
                        s.strip_suffix(" * Map<K, V>")
                            .or_else(|| s.strip_prefix("Map<K, V> * "))
                    })
                    .ok_or("expected map and command")?;
                match types.get(ty).copied() {
                    Some("Key<K> * Value<V>") => {
                        let msg = ty.strip_suffix("<K, V>").ok_or("expected entry command")?;
                        (Carrier::Map, msg, format!("{msg}.Key"), true)
                    }
                    Some("K") => {
                        let msg = ty.strip_suffix("<K>").ok_or("expected key command")?;
                        (Carrier::Map, msg, msg.to_string(), false)
                    }
                    _ => return Err("expected entry or key payload".into()),
                }
            }
            (_, "Set<T>") => {
                let ty = input
                    .strip_prefix("<T: Ord>(")
                    .and_then(|s| s.strip_suffix(" * Set<T>)"))
                    .filter(|ty| types.get(ty) == Some(&"T"))
                    .ok_or("expected item and set")?;
                let msg = ty.strip_suffix("<T>").ok_or("expected item command")?;
                (Carrier::Set, msg, msg.to_string(), true)
            }
            _ => return Err("expected an ordered collection".into()),
        };
        if !super::identifier(message) {
            return Err("invalid command".into());
        }
        let lookup = output == "Option<Value<V>>";
        let put = format!("Less ++ [{message}] ++ Greater");
        let (absent, present) = if scan {
            ("F(A)", "F(A ++ [Equal] ++ B)")
        } else {
            (MISS, HIT)
        };
        let mut miss = None;
        let mut hit = None;
        for &(lhs, rhs) in laws {
            let slot = match lhs {
                s if s == absent && miss.is_none() => &mut miss,
                s if s == present && hit.is_none() => &mut hit,
                _ => return Err("expected one law per key multiplicity".into()),
            };
            *slot = Some(match rhs {
                "None()" if lookup && lhs == MISS => Image::Value,
                "Some(Equal.Value)" if lookup && lhs == HIT => Image::Value,
                "True()" if boolean => Image::Flag(true),
                "False()" if boolean => Image::Flag(false),
                "A" if scan && !boolean && lhs == absent => Image::Drop,
                "A ++ B" if scan && !boolean && lhs == present => Image::Drop,
                ERASE if !lookup && !scan && !boolean => Image::Drop,
                KEEP if !lookup && !scan && !boolean && lhs == HIT => Image::Keep,
                s if can_put && s == put => Image::Put,
                _ => return Err("invalid ordered image or unavailable entry".into()),
            });
        }
        Ok(Self {
            carrier,
            scan,
            message: message.to_string(),
            key,
            miss: miss.ok_or("missing absent key law")?,
            hit: hit.ok_or("missing present key law")?,
        })
    }

    fn apply(&self, input: &[Part]) -> Answer {
        let found = input.iter().copied().find(|p| p.rank() == Equal);
        let image = if found.is_some() { self.hit } else { self.miss };
        match image {
            Image::Keep => Word(input.to_vec()),
            Image::Value => Found(found),
            Image::Flag(flag) => Flag(flag),
            Image::Drop | Image::Put => {
                let mut result = input.to_vec();
                if let Some(i) = input.iter().position(|p| p.rank() == Equal) {
                    result.remove(i);
                }
                if image == Image::Put {
                    result.insert(result.partition_point(|p| p.rank() == Less), Incoming);
                }
                Word(result)
            }
        }
    }

    // Build the available expressions with their denotations. Calls on
    // proper fields carry the original message. Only one child can change
    // in a candidate, preserving the single-edit premise of Balanced.
    fn candidates(&self, row: Row) -> (Answer, Vec<(&'static str, Answer)>) {
        let mut choices = Vec::new();
        if row != Row::Unknown {
            choices.extend([("False()", Flag(false)), ("True()", Flag(true))]);
        }
        let Row::Full(ord, inside) = row else {
            if row == Row::Empty {
                choices.push(("None()", Found(None)));
                match self.carrier {
                    Carrier::Map => {
                        choices.push(("Empty()", Word(vec![])));
                        choices.push((
                            "Empty() -> Left -> Rooted(Empty() -> Right * @.Key * @.Value)",
                            Word(vec![Incoming]),
                        ));
                    }
                    Carrier::Set => {
                        choices.push(("Absent()", Word(vec![])));
                        choices.push(("Absent() -> Entry(@)", Word(vec![Incoming])));
                    }
                }
            }
            return (self.apply(&[]), choices);
        };
        let mut left = Vec::new();
        let mut right = Vec::new();
        if self.carrier == Carrier::Map {
            left.push(Left(Less));
            if ord == Less {
                if inside {
                    left.push(Left(Equal));
                }
                left.push(Left(Greater));
            }
        }
        if ord == Greater || self.scan {
            right.push(Right(Less));
            if inside {
                right.push(Right(Equal));
            }
        }
        right.push(Right(Greater));
        let pivot = Pivot(ord.reverse());
        let join = |l: &[Part], x: Part, r: &[Part]| [l, &[x], r].concat();
        let whole = join(&left, pivot, &right);
        let goal = self.apply(&whole);
        match self.carrier {
            Carrier::Map => {
                choices.push(("Map", Word(whole)));
                choices.push((
                    "Node.Left -> Merged(Node.Right)",
                    Word([&left[..], &right[..]].concat()),
                ));
                if self.hit == Image::Put || self.miss == Image::Put {
                    choices.push((
                        "@.Key -> Rooted(@.Value * Node.Left * Node.Right)",
                        Word(join(&left, Incoming, &right)),
                    ));
                }
                choices.push(("None()", Found(None)));
                choices.push(("Node.Value -> Some", Found(Some(pivot))));
                if !matches!(goal, Word(_)) {
                    choices.push(("Node.Left -> @(Key)", self.apply(&left)));
                    choices.push(("Node.Right -> @(Key)", self.apply(&right)));
                }
                if let Word(l) = self.apply(&left) {
                    choices.push((
                        "Node.Key -> Balanced(Node.Left -> @(@) -> Left * Node.Right * Node.Value)",
                        Word(join(&l, pivot, &right)),
                    ));
                }
                if let Word(r) = self.apply(&right) {
                    choices.push((
                        "Node.Key -> Balanced(Node.Left * Node.Right -> @(@) -> Right * Node.Value)",
                        Word(join(&left, pivot, &r)),
                    ));
                }
            }
            Carrier::Set => {
                if matches!(goal, Flag(_)) {
                    choices.push(("Entry.Remaining -> @(T)", self.apply(&right)));
                }
                choices.push(("Set", Word(whole.clone())));
                choices.push(("Entry.Remaining", Word(right.clone())));
                choices.push(("Set -> Entry(@)", Word(join(&[], Incoming, &whole))));
                choices.push((
                    "@ -> Entry(Entry.Remaining)",
                    Word(join(&[], Incoming, &right)),
                ));
                if let Word(r) = self.apply(&right) {
                    choices.push((
                        "Entry.Item -> Entry(Entry.Remaining -> @(@))",
                        Word(join(&[], pivot, &r)),
                    ));
                }
            }
        }
        (goal, choices)
    }

    fn emit(&self, plan: &Plan<Probe, String>) -> String {
        match plan {
            Plan::Done(s) => s.clone(),
            Plan::Inspect(probe, arms) => {
                let (subject, tags): (String, &[&str]) = match (probe, self.carrier) {
                    (Probe::Expose, Carrier::Map) => ("Map".into(), &["Empty", "Node"]),
                    (Probe::Expose, Carrier::Set) => ("Set".into(), &["Absent", "Entry"]),
                    (Probe::Compare, _) if self.scan => (
                        format!("Entry.Item -> Eq({})", self.key),
                        &["False", "True"],
                    ),
                    (Probe::Compare, c) => {
                        let pivot = if c == Carrier::Map {
                            "Node.Key"
                        } else {
                            "Entry.Item"
                        };
                        (
                            format!("{} -> Ord({pivot})", self.key),
                            &["Equal", "Greater", "Less"],
                        )
                    }
                };
                let mut code = format!("{subject} -> (\n");
                for (tag, child) in tags.iter().zip(arms) {
                    code.push_str(&format!("* {tag} {{ {} }}\n", self.emit(child)));
                }
                code.push(')');
                code
            }
        }
    }
}

impl Problem for Contract {
    type Row = Row;
    type Probe = Probe;
    type Action = String;

    fn finish(&self, rows: &[Row]) -> Option<String> {
        let cases = rows.iter().map(|&r| self.candidates(r)).collect::<Vec<_>>();
        cases[0]
            .1
            .iter()
            .map(|(expr, _)| expr)
            .find(|expr| {
                cases.iter().all(|(goal, options)| {
                    options.iter().any(|(e, value)| e == *expr && value == goal)
                })
            })
            .map(|s| s.replace('@', &self.message))
    }

    fn probes(&self, _: &[Row]) -> Vec<Probe> {
        vec![Probe::Expose, Probe::Compare]
    }

    fn refine(&self, rows: &[Row], probe: &Probe) -> Option<Vec<Vec<Row>>> {
        match probe {
            Probe::Expose if rows == [Row::Unknown] => {
                let mut full = vec![
                    Row::Full(Equal, false),
                    Row::Full(Greater, false),
                    Row::Full(Greater, true),
                    if self.scan {
                        Row::Full(Equal, true)
                    } else {
                        Row::Full(Less, false)
                    },
                ];
                if self.carrier == Carrier::Map {
                    full.push(Row::Full(Less, true));
                }
                Some(vec![vec![Row::Empty], full])
            }
            Probe::Compare => {
                let mut parts = vec![vec![], vec![], vec![]];
                for &row in rows {
                    let Row::Full(ord, _) = row else {
                        return None;
                    };
                    parts[match ord {
                        Equal => 0,
                        Greater => 1,
                        Less => 2,
                    }]
                    .push(row);
                }
                if self.scan {
                    parts.pop();
                    parts.reverse();
                }
                Some(parts)
            }
            _ => None,
        }
    }
}

pub fn derive(
    input: &str,
    output: &str,
    laws: &[(&str, &str)],
    types: &BTreeMap<&str, &str>,
) -> Result<String, String> {
    let contract = Contract::parse(input, output, laws, types)?;
    let plan = solve(&contract, vec![Row::Unknown], 2)?;
    Ok(contract.emit(&plan))
}
