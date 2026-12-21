//! A row assigns one expression to a product of observation outcomes.
//! A wildcard means that this path must not evaluate that observation.
//! Partitioning never duplicates a row, even with effectful observations.

struct Column<'a> {
    expr: &'a str,
    outcomes: Vec<&'a str>,
}

type Row<'a> = (Vec<&'a str>, &'a str);

pub fn derive(laws: &[(&str, &str)]) -> Result<String, String> {
    let mut columns = Vec::new();
    let mut rows = Vec::new();
    for &(lhs, rhs) in laws {
        if let Some(tags) = lhs.strip_prefix("Observe ") {
            if !rows.is_empty() {
                return Err("observations must precede cases".into());
            }
            let outcomes: Vec<_> = tags.split(" + ").collect();
            for (i, tag) in outcomes.iter().enumerate() {
                if tag.is_empty() || *tag == "_" || outcomes[..i].contains(tag) {
                    return Err(format!("invalid or repeated outcome {tag}"));
                }
            }
            check_domain(&outcomes)?;
            columns.push(Column {
                expr: rhs,
                outcomes,
            });
        } else {
            let pattern: Vec<_> = lhs.split_whitespace().collect();
            if pattern.len() != columns.len() || columns.is_empty() {
                return Err("expected one pattern per observation".into());
            }
            for (tag, column) in pattern.iter().zip(&columns) {
                if *tag != "_" && !column.outcomes.contains(tag) {
                    return Err(format!("unknown outcome {tag}"));
                }
            }
            rows.push((pattern, rhs));
        }
    }
    if columns.is_empty() {
        return Err("missing observations".into());
    }
    let mut used = vec![false; columns.len()];
    let body = partition(&columns, &rows, &mut used)?;
    if used.contains(&false) {
        return Err("unused observation".into());
    }
    Ok(body)
}

fn partition(cols: &[Column<'_>], rows: &[Row<'_>], used: &mut [bool]) -> Result<String, String> {
    let Some((col, rest)) = cols.split_first() else {
        return match rows {
            [(_, expr)] => Ok(expr.to_string()),
            [] => Err("uncovered input".into()),
            _ => Err("overlapping equations".into()),
        };
    };
    if rows.is_empty() {
        return Err("uncovered input".into());
    }
    let i = used.len() - cols.len();
    let skips = rows.iter().filter(|(p, _)| p[i] == "_").count();
    if skips == rows.len() {
        return partition(rest, rows, used);
    }
    if skips != 0 {
        return Err(format!("partial observation of {}", col.expr));
    }
    used[i] = true;
    let mut out = format!("{} -> (\n", col.expr);
    for tag in &col.outcomes {
        let branch: Vec<_> = rows.iter().filter(|(p, _)| p[i] == *tag).cloned().collect();
        let value = partition(rest, &branch, used).map_err(|e| format!("{tag}: {e}"))?;
        out.push_str(&format!("* {tag} {{ {value} }}\n"));
    }
    out.push(')');
    Ok(out)
}

// For built-in sums, omitting an outcome *and* its rows must not
// masquerade as an exhaustive table. Payload types are checked by Canon.
fn check_domain(outcomes: &[&str]) -> Result<(), String> {
    let tags: Vec<_> = outcomes
        .iter()
        .map(|tag| tag.split('<').next().unwrap())
        .collect();
    for domain in [
        &["False", "True"][..],
        &["Equal", "Greater", "Less"],
        &["None", "Some"],
        &["Err", "Ok"],
    ] {
        if tags.iter().any(|t| domain.contains(t))
            && (tags.len() != domain.len() || !domain.iter().all(|t| tags.contains(t)))
        {
            return Err(format!("expected outcomes {domain:?}"));
        }
    }
    Ok(())
}
