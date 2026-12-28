//! `10 $`, `20 kg`, `90 %`, `2 s`: a number and its unit, kept whole in
//! the smallest one its type counts in.

use super::core::{self, pipe};
use super::elaborate::{spelled, wrong, Elaborator};
use super::printer;
use super::tables::{all, written as written_out};
use super::tree::*;
use super::types::*;
use crate::ast::Expr;
use crate::error::{Result, Span};

/// `n`, a count of what is measured in `unit`, as the source writes it.
pub fn written(n: i64, unit: Option<&Scale>) -> String {
    let Some((unit, holds)) = unit else {
        return n.to_string();
    };
    let holds = holds.unsigned_abs();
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

/// `digits` of a unit that holds `holds` of what is counted, if whole.
fn count(digits: &str, holds: i64) -> Option<i64> {
    let (whole, part) = digits.split_once('.').unwrap_or((digits, ""));
    let scale = 10i64.checked_pow(part.len() as u32)?;
    let all: i64 = format!("{whole}{part}").parse().ok()?;
    let all = all.checked_mul(holds)?;
    (all % scale == 0).then_some(all / scale)
}

/// Takes the units that the types of `file` declare out of their
/// conditions: `1 € = 100`, how many of what it counts one holds. Written
/// `1.00 € = 100`, its values are shown with every decimal.
pub fn declare(file: &mut File) {
    let mut made = vec![];
    for item in &mut file.items {
        let Item::Type(t) = item else { continue };
        let mut facts = match t.cond.take() {
            None => continue,
            Some(cond) => match cond.kind {
                Kind::And(facts) => facts,
                kind => vec![Node::new(kind, cond.span)],
            },
        };
        let mut padded = vec![];
        // One may hold another: `1 min = 60 s & 1 s = 1000000000`.
        while let Some((at, (unit, is_padded))) = { facts.iter().enumerate() }
            .find_map(|(at, fact)| Some((at, declared(fact, &t.units)?)))
        {
            facts.remove(at);
            padded.extend(is_padded.then(|| unit.0.clone()));
            t.units.push(unit);
        }
        t.cond = all(facts);
        made.extend(shown(t, &padded));
    }
    let gives = |item: &Item| match item {
        Item::Passage(p) => Some((p.inputs.clone(), p.answers[0].clone())),
        _ => None,
    };
    let written: Vec<_> = file.items.iter().filter_map(gives).collect();
    made.retain(|item| gives(item).is_none_or(|header| !written.contains(&header)));
    file.made.extend(made);
}

/// The unit that `fact` declares, held in `units` or in a plain number, and
/// whether its decimals are written out.
fn declared(fact: &Node, units: &[Scale]) -> Option<(Scale, bool)> {
    let Kind::Compare(sides, signs) = &fact.kind else {
        return None;
    };
    let (Kind::Measure(one, unit), [Sign::Equal]) = (&sides[0].kind, &signs[..]) else {
        return None;
    };
    let holds = match &sides[1].kind {
        Kind::Int(n) => *n,
        Kind::Measure(digits, of) => count(digits, units.iter().find(|(unit, _)| unit == of)?.1)?,
        _ => return None,
    };
    let is_padded = one != "1";
    let is_one = !is_padded
        || tenths(holds).is_some_and(|places| *one == format!("1.{}", "0".repeat(places)));
    (is_one && holds > 0).then(|| ((unit.clone(), holds), is_padded))
}

/// How many decimals count what `holds` counts, if tenths do.
fn tenths(holds: i64) -> Option<usize> {
    (0..=18).find(|places| 10i64.pow(*places as u32) == holds)
}

/// How a value of `t` is written and read, in its largest unit that
/// counts in tenths.
fn shown(t: &Type, padded: &[String]) -> Vec<Item> {
    let each = t
        .units
        .iter()
        .filter_map(|(unit, holds)| Some((tenths(*holds)?, unit)));
    let Some((places, unit)) = each.max_by_key(|(places, _)| *places) else {
        return vec![];
    };
    let of = &t.name;
    let one = written(1, Some(&(unit.clone(), 10i64.pow(places as u32))));
    let count = format!("(UnitCount = Quotient({of} & {one}) & UnitPlaces = {places})");
    let digits = match padded.contains(unit) {
        true => "UnitDecimal",
        false => "UnitDigits",
    };
    let text = format!(
        "Json -> {of} | MalformedJson
  {of} = UnitsRead(Json & UnitPlaces = {places}) * {one}

{of} -> Encoded
  Encoded = \"{{UnitDigits{count}}}\"

{of} -> Text
  Text = \"{{{digits}{count}}} {unit}\"
"
    );
    written_out(&text, &[], t.span)
}

impl Env<'_> {
    /// What the word `unit` measures, and how much it holds.
    fn unit(&self, unit: &str) -> Option<Scale> {
        let known = self.known(unit);
        let of = known.ty.as_ref()?;
        let (_, holds) = of.units.iter().find(|(word, _)| word == unit)?;
        Some((of.name.clone(), *holds))
    }

    /// The type of what is measured in `unit`.
    pub fn measured(&self, unit: &str) -> Ty {
        self.unit(unit).map_or(Ty::Unknown, |(of, _)| named(&of))
    }

    /// The unit of `node`, and how much it holds.
    pub fn scale(&self, node: &Node) -> Option<Scale> {
        let Kind::Measure(_, unit) = &node.kind else {
            return None;
        };
        Some((unit.clone(), self.unit(unit)?.1))
    }

    /// The whole number that `node` says, in what its type counts.
    pub fn counted(&self, node: &Node) -> Option<i64> {
        match &node.kind {
            Kind::Int(n) => Some(*n),
            Kind::Measure(digits, unit) => count(digits, self.unit(unit)?.1),
            _ => None,
        }
    }

    /// The finest unit of `measure`.
    fn finest(&self, measure: &str) -> String {
        let known = self.known(measure);
        let units = known.ty.iter().flat_map(|t| &t.units);
        let finest = units.min_by_key(|(_, holds)| *holds);
        finest.map_or(String::new(), |(unit, _)| unit.clone())
    }

    /// What `of` is measured as: `Dollars`, for a `Price`.
    pub fn measure(&self, of: &Ty) -> Option<String> {
        let of = self.may(of).map_or(of.clone(), |a| a[0].clone());
        let chain = self.chain(&of);
        let mut heads = chain.iter().filter_map(Ty::head);
        let is_one = |head: &&str| {
            let known = self.known(head);
            known.ty.as_ref().is_some_and(|t| !t.units.is_empty())
        };
        heads.find(is_one).map(str::to_string)
    }

    /// What a value of the type is to an operation: its measure, or the
    /// number it is.
    pub fn number(&self, of: &Ty) -> Ty {
        match self.measure(of) {
            Some(measure) => named(&measure),
            None => self.root(&self.may(of).map_or(of.clone(), |a| a[0].clone())),
        }
    }

    pub fn reckoned(&self, sign: Operation, a: &Ty, b: &Ty) -> Ty {
        match (sign, self.measure(a).as_deref(), self.measure(b).as_deref()) {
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
        let said = |n: &Node, is: Option<String>| match is {
            Some(is) => format!(
                "`{}` is counted in `{}`",
                printer::line(n),
                self.env.finest(&is)
            ),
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
        let is_number = |ty: &Ty| {
            let ty = self.env.may(ty).map_or(ty.clone(), |a| a[0].clone());
            self.env.root(&ty).head() == Some("Int")
        };
        // A `Duration` is still made from a count of nanoseconds.
        let counts = |of: &Option<String>| of.as_ref().is_none_or(|of| of == "Duration");
        if is == wanted || counts(&is) && counts(&wanted) {
            return Ok(());
        }
        if !is_number(from) || !is_number(want) {
            return Ok(());
        }
        let is = is.map_or("a number with no unit".to_string(), |is| {
            format!("a `{is}`")
        });
        let wanted = match wanted {
            Some(wanted) => format!("counted in `{}`", self.env.finest(&wanted)),
            None => "a number with no unit".to_string(),
        };
        wrong(
            format!("a `{}` is {wanted}, and this is {is}", spelled(want)),
            span,
        )
    }

    pub fn literal(&self, node: &Node) -> Result<Expr> {
        let span = node.span;
        let Kind::Measure(_, unit) = &node.kind else {
            return Ok(core::number(
                self.env.counted(node).unwrap_or_default(),
                span,
            ));
        };
        let Some((of, _)) = self.env.unit(unit) else {
            return wrong(
                format!("no type counts in `{unit}`: one says what it holds, `1 {unit} = 100`"),
                span,
            );
        };
        let Some(value) = self.env.counted(node) else {
            let said = printer::line(node);
            return wrong(format!("`{said}` is finer than what is counted"), span);
        };
        Ok(self.relabel(core::number(value, span), &of, span))
    }

    /// `a + b`, `a - b`, `a * b`.
    pub fn math(&self, node: &Node, st: &super::cases::State) -> Result<(Expr, Ty)> {
        let Kind::Math(sign, a, b) = &node.kind else {
            unreachable!("only a sum, a difference or a product is math");
        };
        let (scope, span) = (st.scope(), node.span);
        let of = [a, b].map(|n| self.env.infer(n, &scope));
        let is = self.env.reckoned(*sign, &of[0], &of[1]);
        let is_measured = of.each_ref().map(|of| self.env.measure(of));
        let [is_a, is_b] = is_measured.each_ref().map(Option::as_deref);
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
            Some(of) if is.head() == Some(&of) => self.relabel(value, &of, span),
            _ => value,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_measure_is_counted_whole_and_written_back() {
        for (digits, unit, holds, n) in [
            ("10", "$", 100, 1_000),
            ("12.5", "$", 100, 1_250),
            ("-0.05", "$", 100, -5),
            ("0.5", "kg", 1_000, 500),
            ("90", "%", 100, 9_000),
            ("2", "min", 60_000_000_000, 120_000_000_000),
            ("1.5", "s", 1_000_000_000, 1_500_000_000),
        ] {
            assert_eq!(count(digits, holds), Some(n));
            let unit = (unit.to_string(), holds);
            assert_eq!(written(n, Some(&unit)), format!("{digits} {}", unit.0));
        }
        assert_eq!(count("0.001", 100), None);
    }
}
