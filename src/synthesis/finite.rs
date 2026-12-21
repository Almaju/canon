//! A relation over a finite partition. Each equation specifies exactly
//! the rows on which a particular output is chosen. First solve for a
//! unique label per row, then synthesize a small decision tree. The
//! operation's spelling never participates in either step.
use std::collections::{BTreeMap, BTreeSet};

type Mask = u64;

struct Domain {
    rows: Vec<String>,
    // Primitive tests and the rows on which each is true.
    tests: Vec<(String, Mask)>,
    // An observation in a law can cover several rows.
    observations: BTreeMap<String, Mask>,
}

impl Domain {
    fn new(input: &str, atoms: &BTreeSet<&str>) -> Result<Self, String> {
        let mut d = Self {
            rows: vec![],
            tests: vec![],
            observations: BTreeMap::new(),
        };
        match input {
            "Bool" | "Bool^2" => {
                let (names, tests) = if input == "Bool" {
                    (vec!["False", "True"], vec![("Bool", 2)])
                } else {
                    (
                        vec![
                            "False * False",
                            "False * True",
                            "True * False",
                            "True * True",
                        ],
                        vec![("Bool.1", 12), ("Bool.2", 10)],
                    )
                };
                for (i, name) in names.into_iter().enumerate() {
                    d.rows.push(name.into());
                    d.observations.insert(name.into(), 1 << i);
                }
                d.tests
                    .extend(tests.into_iter().map(|(s, m)| (s.to_string(), m)));
            }
            "Int^2" | "String^2" | "Float^2" => {
                let t = input.trim_end_matches("^2");
                d.rows = vec!["Equal".into(), "Less".into(), "Greater".into()];
                if t == "Float" {
                    d.rows.push("Unordered".into());
                }
                d.tests = vec![
                    (format!("{t}.1 -> Lt({t}.2)"), 2),
                    (format!("{t}.2 -> Lt({t}.1)"), 4),
                    (format!("{t}.1 -> Eq({t}.2)"), 1),
                ];
                d.observations.extend(d.tests.iter().cloned());
            }
            "Int" => {
                // Integer membership is constant between successive
                // endpoints. Include both tails, even for byte classifiers.
                let mut cuts = BTreeSet::from([i64::MIN]);
                let mut ranges = Vec::new();
                for &atom in atoms {
                    let (a, b) = atom.split_once("..").unwrap_or((atom, atom));
                    let number =
                        |s: &str| s.parse::<i64>().map_err(|_| format!("invalid integer {s}"));
                    let lo = if a.is_empty() { i64::MIN } else { number(a)? };
                    let hi = if b.is_empty() { i64::MAX } else { number(b)? };
                    if lo > hi {
                        return Err(format!("empty range {atom}"));
                    }
                    cuts.insert(lo);
                    if let Some(end) = hi.checked_add(1) {
                        cuts.insert(end);
                    }
                    ranges.push((atom, lo..=hi));
                }
                if cuts.len() > 63 {
                    return Err("more than 63 integer cells".into());
                }
                for (i, cut) in cuts.into_iter().enumerate() {
                    d.rows.push(cut.to_string());
                    if i != 0 {
                        d.tests.push((format!("Int -> Lt({cut})"), (1 << i) - 1));
                    }
                    for (atom, range) in &ranges {
                        if range.contains(&cut) {
                            *d.observations.entry(atom.to_string()).or_default() |= 1 << i;
                        }
                    }
                }
            }
            _ => return Err(format!("no finite observations for {input}")),
        }
        Ok(d)
    }

    fn solve<'a>(&self, labels: &[&'a str], laws: &[(&str, &str)]) -> Result<Vec<&'a str>, String> {
        let mut constraints = BTreeMap::new();
        let mut otherwise = None;
        for &(label, rhs) in laws {
            if rhs == "_" {
                if otherwise.replace(label).is_some() || !labels.contains(&label) {
                    return Err("invalid complement".into());
                }
                continue;
            }
            if !labels.contains(&label) {
                return Err(format!("unknown output {label}"));
            }
            let mut mask = 0;
            for test in rhs.split(" + ") {
                let part = self
                    .observations
                    .get(test)
                    .ok_or_else(|| format!("unknown observation {test}"))?;
                if mask & part != 0 {
                    return Err(format!("overlapping observation {test}"));
                }
                mask |= part;
            }
            if constraints.insert(label, mask).is_some() {
                return Err(format!("duplicate equation for {label}"));
            }
        }
        if let Some(label) = otherwise {
            let covered = constraints.values().fold(0, |mask, part| mask | part);
            if constraints.insert(label, !covered).is_some() {
                return Err(format!("duplicate equation for {label}"));
            }
        }
        self.rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let mut choices = labels.iter().copied().filter(|candidate| {
                    constraints
                        .iter()
                        .all(|(label, mask)| (candidate == label) == (mask & (1 << i) != 0))
                });
                match (choices.next(), choices.next()) {
                    (Some(one), None) => Ok(one),
                    (None, _) => Err(format!("contradictory equations at {row}")),
                    _ => Err(format!("ambiguous equations at {row}")),
                }
            })
            .collect()
    }
}

#[derive(Clone)]
enum Plan {
    Value(String),
    Branch(usize, Box<Plan>, Box<Plan>),
}

impl Plan {
    // Replay the selected tree independently of search and its cost cache.
    fn at<'a>(&'a self, d: &Domain, row: usize) -> &'a str {
        match self {
            Self::Value(value) => value,
            Self::Branch(i, no, yes) => {
                if d.tests[*i].1 & (1 << row) == 0 {
                    no.at(d, row)
                } else {
                    yes.at(d, row)
                }
            }
        }
    }

    fn emit(&self, domain: &Domain) -> String {
        match self {
            Self::Value(value) if super::identifier(value) => format!("{value}()"),
            Self::Value(value) => value.clone(),
            Self::Branch(i, no, yes) => {
                let test = &domain.tests[*i].0;
                let (a, b) = (no.emit(domain), yes.emit(domain));
                if a == "False()" && b == "True()" {
                    test.clone()
                } else {
                    format!("{test} -> (\n* False {{ {a} }}\n* True {{ {b} }}\n)")
                }
            }
        }
    }
}

// Split only on a test that strictly reduces both subproblems.
// For integers every reachable subset is contiguous, so the number
// of cached subproblems is quadratic in the number of endpoints.
fn search(domain: &Domain, answers: &[&str]) -> Plan {
    type Choice = ((usize, usize), Plan);
    fn best(
        d: &Domain,
        answers: &[&str],
        rows: Mask,
        cache: &mut BTreeMap<Mask, Choice>,
    ) -> Choice {
        if let Some(hit) = cache.get(&rows) {
            return hit.clone();
        }
        let label = answers[rows.trailing_zeros() as usize];
        if answers
            .iter()
            .enumerate()
            .all(|(i, s)| rows & (1 << i) == 0 || *s == label)
        {
            return ((0, 0), Plan::Value(label.to_string()));
        }
        let mut winner = None;
        for (i, (_, mask)) in d.tests.iter().enumerate() {
            let (left, right) = (rows & !mask, rows & mask);
            if left == 0 || right == 0 {
                continue;
            }
            let ((a, x), no) = best(d, answers, left, cache);
            let ((b, y), yes) = best(d, answers, right, cache);
            let cost = (1 + a + b, 1 + x.max(y));
            if winner.as_ref().is_none_or(|(old, _)| cost < *old) {
                winner = Some((cost, Plan::Branch(i, Box::new(no), Box::new(yes))));
            }
        }
        let result = winner.expect("primitive tests distinguish every row");
        cache.insert(rows, result.clone());
        result
    }
    best(
        domain,
        answers,
        (1 << answers.len()) - 1,
        &mut BTreeMap::new(),
    )
    .1
}

pub fn derive(source: &str) -> Result<String, String> {
    let mut types = BTreeMap::new();
    let mut code = String::new();
    let mut seen = BTreeSet::new();
    for block in source.trim().split("\n\n") {
        if !block.contains('\n') {
            let (name, ty) = block.split_once(" = ").ok_or("expected type definition")?;
            if types.insert(name, ty).is_some() {
                return Err(format!("duplicate type {name}"));
            }
            code.push_str(&format!("{block}\n\n"));
            continue;
        }
        let (head, body) = block.split_once(" {\n").ok_or("expected a constructor")?;
        let (input, output) = head.split_once(" => ").ok_or("expected an arrow")?;
        if !seen.insert(head) {
            return Err(format!("duplicate declaration {head}"));
        }
        let laws = body
            .strip_suffix("\n}")
            .ok_or("expected closing brace")?
            .lines()
            .map(|line| {
                line.trim()
                    .split_once(" = ")
                    .ok_or("expected label = observation")
            })
            .collect::<Result<Vec<_>, _>>()?;
        if laws.iter().any(|(lhs, _)| lhs.starts_with("F(")) {
            let body = super::words::derive(input, output, &laws)?;
            code.push_str(&format!("{head} {{\n{body}\n}}\n\n"));
            continue;
        }
        let atoms = laws
            .iter()
            .filter(|(_, rhs)| *rhs != "_")
            .flat_map(|(_, rhs)| rhs.split(" + "))
            .collect();
        let domain = Domain::new(input, &atoms)?;
        let labels = match types.get(output).copied().unwrap_or(output) {
            "Bool" => vec!["False", "True"],
            "Int" if input == "Int^2" => vec!["Int.1", "Int.2"],
            // Open outputs must specify the image of every row.
            // Leaf expressions are ordinary Canon, outside the proof.
            ty if matches!(ty, "String" | "Int") || ty.starts_with("Result<") => {
                laws.iter().map(|(l, _)| *l).collect()
            }
            union if union.contains(" + ") => union.split(" + ").collect(),
            _ => return Err(format!("unknown output domain {output}")),
        };
        let answers = domain
            .solve(&labels, &laws)
            .map_err(|e| format!("{head}: {e}"))?;
        if output == "Ord" {
            if !matches!(input, "Int^2" | "String^2" | "Float^2") {
                return Err("expected primitive pair".into());
            }
            super::order::verify(input.trim_end_matches("^2"), &answers)?;
        }
        let plan = search(&domain, &answers);
        for (row, &answer) in answers.iter().enumerate() {
            if plan.at(&domain, row) != answer {
                return Err(format!("{head}: wrong label on {}", domain.rows[row]));
            }
        }
        code.push_str(&format!("{head} {{\n{}\n}}\n\n", plan.emit(&domain)));
    }
    if seen.is_empty() {
        return Err("missing equations".into());
    }
    Ok(code)
}
