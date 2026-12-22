//! Additional obligation for a comparison used as a total preorder.
//! Three ranks realize every weak ordering of three arguments. IEEE
//! adds three unordered observations.
use std::cmp::Ordering::{self, Equal, Greater, Less};

pub fn verify(ty: &str, answers: &[&str]) -> Result<(), String> {
    let table = answers
        .iter()
        .map(|answer| match *answer {
            "Equal" => Ok(Equal),
            "Less" => Ok(Less),
            "Greater" => Ok(Greater),
            _ => Err("expected three comparison tags"),
        })
        .collect::<Result<Vec<Ordering>, _>>()?;
    if table.len() != 3 + 3 * usize::from(ty == "Float") {
        return Err("expected pair observations".into());
    }
    let mut ranks = vec![0., 1., 2.];
    if ty == "Float" {
        ranks.push(f64::NAN);
    }
    let cmp = |x: f64, y: f64| {
        table[if x < y {
            1
        } else if y < x {
            2
        } else if x == y {
            0
        } else if !x.is_nan() {
            4
        } else if !y.is_nan() {
            3
        } else {
            5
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
