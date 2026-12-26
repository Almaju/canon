//! `10 $`, `20 kg`, `90 %`, `2 s`: a number and its unit, kept whole in
//! the smallest one its type counts in.

use super::core::{self, pipe};
use super::elaborate::{spelled, wrong, Elaborator};
use super::printer;
use super::tree::*;
use super::types::*;
use crate::ast::Expr;
use crate::error::{Result, Span};

/// Each unit, its type, and how many of what the type counts it holds:
/// cents, grams, nanoseconds, hundredths of a percent.
const UNITS: [(&str, &str, i64); 5] = [
    ("$", "Dollars", 100),
    ("%", "Share", 100),
    ("kg", "Mass", 1_000),
    ("min", "Duration", 60_000_000_000),
    ("s", "Duration", 1_000_000_000),
];

pub fn words() -> impl Iterator<Item = &'static str> {
    UNITS.iter().map(|(unit, ..)| *unit)
}

/// The type of what is measured in `unit`.
pub fn measured(unit: &str) -> Ty {
    let known = UNITS.iter().find(|(word, ..)| *word == unit);
    known.map_or(Ty::Unknown, |(_, of, _)| named(of))
}

/// What a `measure` is counted in, as the source says it.
fn unit(measure: &str) -> &'static str {
    let unit = UNITS.iter().rfind(|(_, of, _)| *of == measure);
    unit.map_or("", |(unit, ..)| unit)
}

/// The whole number that `node` says, in what its type counts.
pub fn counted(node: &Node) -> Option<i64> {
    let Kind::Measure(digits, unit) = &node.kind else {
        return match node.kind {
            Kind::Int(n) => Some(n),
            _ => None,
        };
    };
    let (_, _, holds) = UNITS.iter().find(|(word, ..)| word == unit)?;
    let (whole, part) = digits.split_once('.').unwrap_or((digits, ""));
    let scale = 10i64.checked_pow(part.len() as u32)?;
    let all: i64 = format!("{whole}{part}").parse().ok()?;
    let all = all.checked_mul(*holds)?;
    (all % scale == 0).then_some(all / scale)
}

/// `n`, a count of what `like` is measured in, as the source writes it.
pub fn written(n: i64, like: &Node) -> String {
    let Kind::Measure(_, unit) = &like.kind else {
        return n.to_string();
    };
    let holds = { UNITS.iter() }.find(|(word, ..)| word == unit);
    let holds = holds.map_or(1, |(.., holds)| *holds).unsigned_abs();
    let (sign, n) = (if n < 0 { "-" } else { "" }, n.unsigned_abs());
    let (whole, mut left) = (n / holds, n % holds);
    let mut part = String::new();
    while left > 0 && part.len() < 12 {
        part += &(left * 10 / holds).to_string();
        left = left * 10 % holds;
    }
    let point = if part.is_empty() { "" } else { "." };
    format!("{sign}{whole}{point}{part} {unit}")
}

impl Env<'_> {
    /// What `of` is measured as: `Dollars`, for a `Price`.
    pub fn measure(&self, of: &Ty) -> Option<&'static str> {
        let of = self.may(of).map_or(of.clone(), |a| a[0].clone());
        let chain = self.chain(&of);
        let mut heads = chain.iter().filter_map(Ty::head);
        heads.find_map(|head| {
            let known = UNITS.iter().find(|(_, of, _)| *of == head);
            known.map(|(_, of, _)| *of)
        })
    }

    /// What a value of the type is to an operation: its measure, or the
    /// number it is.
    pub fn number(&self, of: &Ty) -> Ty {
        match self.measure(of) {
            Some(measure) => named(measure),
            None => self.root(&self.may(of).map_or(of.clone(), |a| a[0].clone())),
        }
    }

    pub fn reckoned(&self, sign: Operation, a: &Ty, b: &Ty) -> Ty {
        match (sign, self.measure(a), self.measure(b)) {
            (Operation::Product, Some("Share") | None, Some(of)) => named(of),
            _ => self.number(a),
        }
    }
}

impl Elaborator<'_> {
    /// `a` and `b` are counted alike: kilograms are not dollars.
    pub fn alike(&self, a: &Node, what: &str, b: &Node, scope: &Scope, span: Span) -> Result<()> {
        let of = [a, b].map(|n| self.env.infer(n, scope));
        let is_open = |ty: &Ty| *ty == Ty::Unknown || ty.head().is_some_and(is_any);
        let [is_a, is_b] = of.each_ref().map(|of| self.env.measure(of));
        if is_a == is_b || of.iter().any(is_open) {
            return Ok(());
        }
        let said = |n: &Node, is: Option<&str>| match is {
            Some(is) => format!("`{}` is counted in `{}`", printer::line(n), unit(is)),
            None => format!("`{}` has no unit", printer::line(n)),
        };
        let (one, other) = (said(a, is_a), said(b, is_b));
        wrong(
            format!("{one} and {other}: {what} takes two of one kind"),
            span,
        )
    }

    /// A number with no unit is no price, and a price no number: `Price = 5 $`.
    pub fn has_unit(&self, from: &Ty, want: &Ty, span: Span) -> Result<()> {
        let (is, wanted) = (self.env.measure(from), self.env.measure(want));
        let of_library = crate::error::file_path(span.file).is_none_or(|p| {
            let name = p.rsplit_once("packages/canon/src/").map(|(_, name)| name);
            let name = name.or(p.strip_prefix("canon/"));
            matches!(name, Some("json.can" | "json-units.can" | "units.can"))
        });
        let is_number = |ty: &Ty| {
            let ty = self.env.may(ty).map_or(ty.clone(), |a| a[0].clone());
            self.env.root(&ty).head() == Some("Int")
        };
        // A `Duration` is still made from a count of nanoseconds.
        let counts = |of: Option<&str>| of.is_none_or(|of| of == "Duration");
        if is == wanted || of_library || counts(is) && counts(wanted) {
            return Ok(());
        }
        if !is_number(from) || !is_number(want) {
            return Ok(());
        }
        let is = is.map_or("a number with no unit".to_string(), |is| {
            format!("a `{is}`")
        });
        let wanted = match wanted {
            Some(wanted) => format!("counted in `{}`", unit(wanted)),
            None => "a number with no unit".to_string(),
        };
        wrong(
            format!("a `{}` is {wanted}, and this is {is}", spelled(want)),
            span,
        )
    }

    pub fn literal(&self, node: &Node) -> Result<Expr> {
        let Some(value) = counted(node) else {
            let said = printer::line(node);
            return wrong(format!("`{said}` is finer than what is counted"), node.span);
        };
        let span = node.span;
        let Kind::Measure(_, unit) = &node.kind else {
            return Ok(core::number(value, span));
        };
        let of = measured(unit);
        let value = core::number(value, span);
        Ok(self.relabel(value, of.head().unwrap_or_default(), span))
    }

    /// `a + b`, `a - b`, `a * b`.
    pub fn math(&self, node: &Node, st: &super::cases::State) -> Result<(Expr, Ty)> {
        let Kind::Math(sign, a, b) = &node.kind else {
            unreachable!("only a sum, a difference or a product is math");
        };
        let (scope, span) = (st.scope(), node.span);
        let of = [a, b].map(|n| self.env.infer(n, &scope));
        let is = self.env.reckoned(*sign, &of[0], &of[1]);
        let [is_a, is_b] = of.each_ref().map(|of| self.env.measure(of));
        match sign {
            Operation::Product => match (is_a, is_b) {
                (Some("Share"), Some("Share")) => {
                    return wrong("a share of a share is not counted".to_string(), span)
                }
                (Some("Share"), Some(_)) | (Some(_), Some("Share")) => {
                    let (of, share) = if is_a == Some("Share") {
                        (b, a)
                    } else {
                        (a, b)
                    };
                    let of = self.relabel(self.main(of, st)?.0, "Int", span);
                    let value = pipe(of, "Portion", vec![self.main(share, st)?.0], span);
                    return Ok((self.relabel(value, is.head().unwrap_or_default(), span), is));
                }
                (Some(one), Some(other)) => {
                    let message = format!("a `{one}` times a `{other}` is not counted");
                    return wrong(message, span);
                }
                _ => {}
            },
            _ => self.alike(a, &format!("`{}`", sign.text()), b, &scope, span)?,
        }
        let name = match sign {
            Operation::Difference => "difference",
            Operation::Product => "product",
            Operation::Sum => "sum",
        };
        let value = pipe(self.main(a, st)?.0, name, vec![self.main(b, st)?.0], span);
        Ok((self.as_measure(value, &is, span), is))
    }

    /// What an operation gives, by the name of its measure.
    pub fn as_measure(&self, value: Expr, is: &Ty, span: Span) -> Expr {
        match self.env.measure(is) {
            Some(of) if is.head() == Some(of) => self.relabel(value, of, span),
            _ => value,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measure(digits: &str, unit: &str) -> Node {
        let kind = Kind::Measure(digits.to_string(), unit.to_string());
        Node::new(kind, Span::default())
    }

    #[test]
    fn a_measure_is_counted_whole_and_written_back() {
        for (digits, unit, n) in [
            ("10", "$", 1_000),
            ("12.5", "$", 1_250),
            ("-0.05", "$", -5),
            ("0.5", "kg", 500),
            ("90", "%", 9_000),
            ("2", "min", 120_000_000_000),
            ("1.5", "s", 1_500_000_000),
        ] {
            let node = measure(digits, unit);
            assert_eq!(counted(&node), Some(n));
            assert_eq!(written(n, &node), format!("{digits} {unit}"));
        }
        assert_eq!(counted(&measure("0.001", "$")), None);
    }
}
