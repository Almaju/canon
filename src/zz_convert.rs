use crate::{ast::*, formatter::*, lexer::Scanner, parser::Parser};
fn stem(s: &str) -> String {
    s.split('<').next().unwrap().to_string()
}
fn tail(e: &mut Expr, ty: &TypeExpr) {
    if let Expr::Match { arms, .. } = e {
        for a in arms {
            a.return_ty = ty.clone();
            if let Some(x) = a.body.exprs.last_mut() {
                tail(x, ty)
            }
        }
    }
}
fn split(
    args: Vec<String>,
    subj: &[String],
    e: &Expr,
    op: &str,
    units: &dyn Fn(&str) -> bool,
    held: &mut Vec<String>,
    out: &mut Vec<String>,
) {
    if let Expr::Match {
        scrutinee, arms, ..
    } = e
    {
        let at = subj.iter().position(|s| *s == emit_expr(scrutinee, 0));
        if let Some(at) = at {
            if args[at] == subj[at]
                && arms.iter().all(|a| {
                    let t = emit_type_expr(&a.param_ty);
                    let pay = t
                        .split_once('<')
                        .map(|x| stem(x.1).trim_end_matches('>').to_string());
                    let std = ["Some", "None", "Ok", "Err", "True", "False"].contains(&&*stem(&t));
                    a.literals.is_empty()
                        && a.body.exprs.len() == 1
                        && (std || t != subj[at])
                        && !(std && pay.is_some_and(|p| held.contains(&p) || subj.contains(&p)))
                })
            {
                for a in arms {
                    let t = emit_type_expr(&a.param_ty);
                    let std = ["Some", "None", "Ok", "Err", "True", "False"].contains(&&*stem(&t));
                    let mut n = args.clone();
                    let mut h = held.clone();
                    n[at] = if std {
                        match t.split_once('<') {
                            Some((v, p)) => {
                                let p = stem(p).trim_end_matches('>').to_string();
                                h.push(p.clone());
                                format!("{v}({p})")
                            }
                            None => format!("{t}()"),
                        }
                    } else if units(&t) {
                        format!("{t}()")
                    } else {
                        stem(&t)
                    };
                    split(n, subj, &a.body.exprs[0], op, units, &mut h, out);
                }
                return;
            }
        }
    }
    let l = match &args[..] {
        [] => format!("{op}()"),
        [a] => format!("{a} -> {op}"),
        [a, r @ ..] => format!("{a} -> {op}({})", r.join(" * ")),
    };
    out.push(format!("{l} = {}", emit_expr(e, 0)));
}
#[test]
fn convert() {
    for path in std::env::var("FILES").unwrap().split(' ') {
        let src = std::fs::read_to_string(path).unwrap();
        let m = Parser::new(Scanner::new(&src).scan_tokens().unwrap())
            .parse()
            .unwrap();
        let unit = |n: &str| {
            !m.items.iter().any(|i| matches!(i, Item::TypeDef(d) if d.name.name==stem(n) && emit_type_expr(&d.body)!="Unit"))
        };
        let mut out: Vec<String> = m
            .imports
            .iter()
            .map(|i| format!("{} <- {}", i.name.name, i.path))
            .collect();
        let mut eqs = vec![];
        for item in &m.items {
            match item {
                Item::Function(f)
                    if f.name.name != "="
                        && f.body.exprs.len() == 1
                        && f.extern_wasm.is_none()
                        && !src[f.body.span.start..].starts_with("{ \"") =>
                {
                    let mut subj = vec![];
                    let mut inputs = vec![];
                    for p in &f.params {
                        match &p.ty {
                            TypeExpr::Product { fields, .. } => inputs.extend(fields.clone()),
                            t => inputs.push(t.clone()),
                        }
                    }
                    let ret = emit_type_expr(&f.return_ty);
                    for t in &inputs {
                        let s = emit_type_expr(t);
                        match t {
                            TypeExpr::Repeat { ty, count, .. } => {
                                for i in 1..=*count {
                                    subj.push(format!("{}.{i}", stem(&emit_type_expr(ty))))
                                }
                            }
                            _ if s == "Unit" => {}
                            _ => subj.push(stem(&s)),
                        }
                    }
                    let all: Vec<String> = inputs.iter().map(emit_type_expr).collect();
                    let msg = all.iter().find(|i| all.contains(&ret) && **i != ret);
                    let peeled = match ret.split_once('<') {
                        Some(("Option", r)) => r.trim_end_matches('>').to_string(),
                        Some(("Result", r)) => r.split(", ").next().unwrap().to_string(),
                        _ => ret.clone(),
                    };
                    let op = stem(msg.unwrap_or(&peeled));
                    let mut e = f.body.exprs[0].clone();
                    tail(&mut e, &f.return_ty);
                    let text = emit_item(item);
                    let head = text.split(" {\n").next().unwrap().trim().to_string();
                    out.push(head);
                    split(subj.clone(), &subj, &e, &op, &unit, &mut vec![], &mut eqs);
                }
                Item::Function(f) if f.name.name == "=" => eqs.push(emit_item(item).trim().into()),
                i => out.push(emit_item(i).trim().into()),
            }
        }
        let text = format!("{}\n\n{}\n", out.join("\n\n"), eqs.join("\n"));
        match format(&text) {
            Ok(t) => std::fs::write(path, t).unwrap(),
            Err(e) => println!("{path}: {e:?}\n{text}"),
        }
    }
}
