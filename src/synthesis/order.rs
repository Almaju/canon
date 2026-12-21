//! Synthesize a three-way comparison from observations of its tags.
//! The primitive `Lt` is the trust boundary. Three ranks realize every
//! weak ordering of three arguments. IEEE adds one unordered class.

use std::cmp::Ordering::{self, Equal, Greater, Less};

pub fn derive(source: &str) -> Result<String, String> {
    let mut code = String::from("Ord = Equal\n  + Greater\n  + Less\n");
    for block in source.trim().split("\n\n") {
        let mut lines = block.lines();
        let ty = lines
            .next()
            .and_then(|s| s.strip_suffix("^2 => Ord {"))
            .filter(|s| matches!(*s, "Int" | "String" | "Float"))
            .ok_or("expected a primitive pair producing Ord")?;
        // A row is the answer when the two primitive observations are
        // respectively (false,false), (true,false) or (false,true).
        let mut constraints = Vec::new();
        for line in lines.by_ref().take_while(|line| *line != "}") {
            let (tag, test) = line
                .trim()
                .split_once(" = ")
                .ok_or("expected tag = observation")?;
            let tag = match tag {
                "Greater" => Greater,
                "Less" => Less,
                "Equal" => Equal,
                _ => return Err(format!("unknown Ord tag {tag}")),
            };
            let index = if test == format!("{ty}.1 -> Lt({ty}.2)") {
                1
            } else if test == format!("{ty}.2 -> Lt({ty}.1)") {
                2
            } else {
                return Err(format!("unsupported observation {test}"));
            };
            constraints.push((tag, index));
        }
        if !block.ends_with("\n}") || lines.next().is_some() {
            return Err("expected closing brace".into());
        }
        let mut table = [Equal; 3];
        for (i, answer) in table.iter_mut().enumerate() {
            let choices: Vec<_> = [Equal, Greater, Less]
                .into_iter()
                .filter(|candidate| {
                    constraints
                        .iter()
                        .all(|(tag, index)| (candidate == tag) == (i == *index))
                })
                .collect();
            *answer = match choices.as_slice() {
                [only] => *only,
                [] => return Err(format!("{ty}: contradictory Ord equations for row {i}")),
                _ => {
                    return Err(format!(
                        "{ty}: ambiguous Ord equations for row {i}: {choices:?}"
                    ))
                }
            };
        }
        verify(ty, table)?;
        let [tie, lt, gt] = table;
        code.push_str(&format!(
            "
{ty}^2 => Ord {{
    {ty}.1 -> Lt({ty}.2) -> (
        * False {{
            {ty}.2 -> Lt({ty}.1) -> (
                * False {{ {tie:?}() }}
                * True {{ {gt:?}() }}
            )
        }}
        * True {{ {lt:?}() }}
    )
}}
"
        ));
    }
    Ok(code)
}

fn verify(ty: &str, table: [Ordering; 3]) -> Result<(), String> {
    let mut ranks = vec![0., 1., 2.];
    if ty == "Float" {
        ranks.push(f64::NAN);
    }
    let cmp = |x: f64, y: f64| {
        table[if x < y {
            1
        } else if y < x {
            2
        } else {
            0
        }]
    };
    for &x in &ranks {
        for &y in &ranks {
            if cmp(x, y) != cmp(y, x).reverse() {
                return Err(format!("{ty}: swapping {x} and {y} does not reverse Ord"));
            }
            for &z in &ranks {
                if cmp(x, y) != Greater && cmp(y, z) != Greater && cmp(x, z) == Greater {
                    return Err(format!("{ty}: transitivity fails at {x}, {y}, {z}"));
                }
            }
        }
    }
    Ok(())
}
