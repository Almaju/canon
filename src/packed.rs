//! A program as a line of bytes, for who reads one without parsing: the
//! prelude in the binary, and `canonc`. Each piece starts with the byte
//! that says what it is, a text with its length, and a list ends with `;`:
//! `Fee = Int` is `t3:Fee;f1:3:Int;;`. A `d` leads the type of an operation.

use crate::ast::*;
use crate::error::Span;

pub const NOWHERE: Span = Span {
    file: 0,
    piece: 0,
    start: 0,
    end: 0,
    line: 0,
    column: 0,
};

/// `module` packed, or nothing when it holds a shape no source writes.
pub fn packed(module: &Module) -> Option<String> {
    let mut out = Packer(String::new());
    for import in &module.imports {
        out.tag('i').text(&import.name.name).text(&import.path);
    }
    out.each(&module.items, Packer::item)?;
    Some(out.0)
}

/// `expr` as `packed` writes it.
pub fn packed_expr(expr: &Expr) -> Option<String> {
    let mut out = Packer(String::new());
    out.expr(expr)?;
    Some(out.0)
}

/// `ty` as `packed` writes it.
pub fn packed_type(ty: &TypeExpr) -> Option<String> {
    let mut out = Packer(String::new());
    out.ty(ty)?;
    Some(out.0)
}

struct Packer(String);

impl Packer {
    fn tag(&mut self, tag: char) -> &mut Self {
        self.0.push(tag);
        self
    }

    fn text(&mut self, text: &str) -> &mut Self {
        self.0 += &format!("{}:{text}", text.len());
        self
    }

    fn each<'a, T: 'a>(
        &mut self,
        list: impl IntoIterator<Item = &'a T>,
        pack: impl Fn(&mut Self, &'a T) -> Option<()>,
    ) -> Option<()> {
        list.into_iter().try_for_each(|one| pack(self, one))?;
        self.tag(';');
        Some(())
    }

    fn item(&mut self, item: &Item) -> Option<()> {
        match item {
            Item::TypeDef(t) => {
                if t.function {
                    self.tag('d');
                }
                if let TypeExpr::Function {
                    generic_params,
                    params,
                    return_ty,
                    ..
                } = &t.body
                {
                    self.tag('s').text(&t.name.name);
                    self.each(&t.generic_params, Self::letter)?;
                    self.each(params.iter().flat_map(factors), Self::ty)?;
                    self.ty(return_ty)?;
                    self.tag(';');
                    return generic_params.is_empty().then_some(());
                }
                self.tag('t').text(&t.name.name);
                self.each(&t.generic_params, Self::letter)?;
                match &t.body {
                    TypeExpr::Union { variants, .. } => self.tag('v').each(variants, Self::ty),
                    body => self.tag('f').each(factors(body), Self::ty),
                }
            }
            Item::Function(f) => {
                if let Some((left, right)) = f.sides() {
                    self.tag('=').expr(left)?;
                    return self.expr(right);
                }
                f.anonymous.then(|| self.tag('a').text(""))?;
                self.each(&f.generic_params, Self::letter)?;
                match &f.params[..] {
                    [] => self.each(&[named("Unit")], Self::ty)?,
                    params => self.each(params.iter().flat_map(|p| factors(&p.ty)), Self::ty)?,
                }
                self.ty(&f.return_ty)?;
                self.each(&f.body.exprs, Self::expr)
            }
        }
    }

    fn letter(&mut self, letter: &GenericParam) -> Option<()> {
        self.text(&letter.name.name);
        self.perhaps(letter.bound.as_ref())
    }

    fn perhaps(&mut self, ty: Option<&TypeExpr>) -> Option<()> {
        match ty {
            Some(ty) => self.tag('+').ty(ty),
            None => {
                self.tag('-');
                Some(())
            }
        }
    }

    /// How many times a name is repeated, then the name.
    fn ty(&mut self, ty: &TypeExpr) -> Option<()> {
        let (count, ty) = match ty {
            TypeExpr::Repeat { ty, count, .. } => (*count, &**ty),
            ty => (1, ty),
        };
        let TypeExpr::Named { name, generics, .. } = ty else {
            return None;
        };
        self.0 += &format!("{count}:");
        self.applied(name, generics)
    }

    fn applied(&mut self, name: &str, generics: &[TypeExpr]) -> Option<()> {
        self.text(name).each(generics, Self::ty)
    }

    fn expr(&mut self, expr: &Expr) -> Option<()> {
        self.steps(expr)?;
        self.tag(';');
        Some(())
    }

    /// What `expr` starts from, then each step it takes.
    fn steps(&mut self, expr: &Expr) -> Option<()> {
        match expr {
            Expr::Ident(id) => {
                self.tag('w').text(&id.name);
            }
            Expr::StringLit { value, .. } => {
                self.tag('q').text(value);
            }
            Expr::IntLit { value, .. } => {
                let count = u64::try_from(*value).ok()?;
                self.0 += &format!("i{count}:");
            }
            Expr::FloatLit { value, .. } => {
                self.tag('x').text(&format_float(*value));
            }
            Expr::Constructor {
                name,
                type_args,
                args,
                ..
            } => {
                self.0 += "c1:";
                self.applied(&name.name, type_args)?;
                self.given(args)?;
            }
            Expr::Lambda {
                params,
                return_ty,
                body,
                ..
            } => {
                let params = params.iter().flat_map(|p| factors(&p.ty));
                self.tag('l').each(params, Self::ty)?;
                self.ty(return_ty)?;
                self.each(&body.exprs, Self::expr)?;
            }
            Expr::JsonLit { parts, .. } => self.tag('j').each(parts, Self::part)?,
            Expr::HtmlLit { parts, .. } => self.tag('h').each(parts, Self::part)?,
            Expr::FormatLit { parts, .. } => self.tag('b').each(parts, Self::part)?,
            Expr::ProductValue { .. } => return None,
            Expr::FieldAccess {
                receiver, field, ..
            } => {
                self.steps(receiver)?;
                self.tag('.').text(&field.name);
            }
            Expr::MethodCall {
                receiver,
                method,
                type_args,
                args,
                piped,
                ..
            } => {
                self.steps(receiver)?;
                match *piped
                    || is_type_name(&method.name)
                    || builtin_pipe_name(&method.name) != method.name
                {
                    true => {
                        self.0 += ">1:";
                        self.applied(&method.name, type_args)?;
                    }
                    false if type_args.is_empty() => {
                        self.tag('m').text(&method.name);
                    }
                    false => return None,
                }
                self.given(args)?;
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                self.steps(scrutinee)?;
                let mut arms: Vec<_> = arms.iter().collect();
                arms.sort_by_key(|arm| arm.rank());
                self.tag('|').each(arms, Self::arm)?;
            }
            Expr::Try { inner, .. } => {
                self.steps(inner)?;
                self.tag('?');
            }
        }
        Some(())
    }

    fn given(&mut self, args: &[Expr]) -> Option<()> {
        let args = args.iter().flat_map(|arg| match arg {
            Expr::ProductValue { fields, .. } => &fields[..],
            arg => std::slice::from_ref(arg),
        });
        self.each(args, Self::expr)
    }

    fn part(&mut self, part: &LitPart) -> Option<()> {
        match part {
            LitPart::Static(text) => {
                self.tag('s').text(text);
                Some(())
            }
            LitPart::Interp(hole) => self.tag('e').expr(hole),
        }
    }

    fn arm(&mut self, arm: &MatchArm) -> Option<()> {
        match arm.literals.is_empty() {
            true => {
                self.tag('t').ty(&arm.param_ty)?;
                self.tag(';');
            }
            false => self.each(&arm.literals, |out, literal| {
                match literal {
                    ArmLiteral::Str(text) => out.tag('q').text(text),
                    ArmLiteral::Int(value) => {
                        out.0 += &format!("i{}:", u64::try_from(*value).ok()?);
                        out
                    }
                };
                Some(())
            })?,
        }
        let is_told = !is_elided_return_ty(&arm.return_ty);
        self.perhaps(is_told.then_some(&arm.return_ty))?;
        self.each(&arm.body.exprs, Self::expr)
    }
}

fn factors(ty: &TypeExpr) -> &[TypeExpr] {
    match ty {
        TypeExpr::Product { fields, .. } => fields,
        ty => std::slice::from_ref(ty),
    }
}

fn named(name: &str) -> TypeExpr {
    TypeExpr::Named {
        name: name.to_string(),
        generics: Vec::new(),
        span: NOWHERE,
    }
}

/// The program `text` packs.
pub fn unpacked(text: &str) -> Module {
    let mut from = Unpacker { text, at: 0 };
    let mut imports = Vec::new();
    while from.has('i') {
        imports.push(Import {
            name: from.name(),
            path: from.string(),
        });
    }
    Module {
        imports,
        items: from.each(Unpacker::item),
        span: NOWHERE,
        wit: None,
    }
}

struct Unpacker<'a> {
    text: &'a str,
    at: usize,
}

impl Unpacker<'_> {
    fn tag(&mut self) -> u8 {
        self.at += 1;
        self.text.as_bytes()[self.at - 1]
    }

    fn has(&mut self, tag: char) -> bool {
        let is_it = self.text[self.at..].starts_with(tag);
        self.at += usize::from(is_it);
        is_it
    }

    /// As wide on the web as elsewhere: a number written in the program is
    /// read here too.
    fn count(&mut self) -> u64 {
        let start = self.at;
        while !self.has(':') {
            self.at += 1;
        }
        self.text[start..self.at - 1].parse().expect("a count")
    }

    fn string(&mut self) -> String {
        let len = self.count() as usize;
        self.at += len;
        self.text[self.at - len..self.at].to_string()
    }

    fn name(&mut self) -> Ident {
        Ident {
            name: self.string(),
            span: NOWHERE,
        }
    }

    fn each<T>(&mut self, unpack: impl Fn(&mut Self) -> T) -> Vec<T> {
        let mut out = Vec::new();
        while !self.has(';') {
            out.push(unpack(self));
        }
        out
    }

    fn item(&mut self) -> Item {
        let tag = self.tag();
        if tag == b'=' {
            let (left, right) = (self.expr(), self.expr());
            return Item::Function(equation(left, right, NOWHERE, NOWHERE));
        }
        if tag == b'd' {
            let Item::TypeDef(own) = self.item() else {
                unreachable!("the type of a function");
            };
            return Item::TypeDef(TypeDef {
                function: true,
                ..own
            });
        }
        let mut name = self.name();
        let generic_params = self.each(|from| GenericParam {
            name: from.name(),
            bound: from.perhaps(),
            span: NOWHERE,
        });
        let body = match tag {
            b't' if self.has('v') => TypeExpr::Union {
                variants: self.each(Self::ty),
                span: NOWHERE,
            },
            b't' => {
                self.at += 1;
                self.product().expect("a type holds something")
            }
            _ => {
                let params: Vec<_> = self.product().into_iter().collect();
                let return_ty = self.ty();
                let body = self.block();
                if tag != b's' {
                    name.name = constructed_type_name(&return_ty).expect("a type it builds");
                    return Item::Function(FunctionDef {
                        receiver: None,
                        name,
                        generic_params,
                        params: params.into_iter().map(param).collect(),
                        return_ty,
                        body,
                        extern_wasm: None,
                        anonymous: true,
                        span: NOWHERE,
                    });
                }
                TypeExpr::Function {
                    generic_params: Vec::new(),
                    params,
                    return_ty: Box::new(return_ty),
                    span: NOWHERE,
                }
            }
        };
        Item::TypeDef(TypeDef {
            name,
            generic_params,
            body,
            function: false,
            span: NOWHERE,
        })
    }

    fn product(&mut self) -> Option<TypeExpr> {
        let mut fields = self.each(Self::ty);
        match fields.len() {
            0 | 1 => fields.pop(),
            _ => Some(TypeExpr::Product {
                fields,
                span: NOWHERE,
            }),
        }
    }

    fn perhaps(&mut self) -> Option<TypeExpr> {
        (self.tag() == b'+').then(|| self.ty())
    }

    fn ty(&mut self) -> TypeExpr {
        let count = self.count();
        let ty = TypeExpr::Named {
            name: self.string(),
            generics: self.each(Self::ty),
            span: NOWHERE,
        };
        match count {
            1 => ty,
            _ => TypeExpr::Repeat {
                ty: Box::new(ty),
                count,
                span: NOWHERE,
            },
        }
    }

    fn block(&mut self) -> Block {
        Block {
            exprs: self.each(Self::expr),
            span: NOWHERE,
        }
    }

    fn call(&mut self) -> (Ident, Vec<TypeExpr>, Vec<Expr>) {
        self.count();
        (self.name(), self.each(Self::ty), self.given())
    }

    fn given(&mut self) -> Vec<Expr> {
        let fields = self.each(Self::expr);
        match fields.len() {
            0 | 1 => fields,
            _ => vec![Expr::ProductValue {
                fields,
                span: NOWHERE,
            }],
        }
    }

    fn part(&mut self) -> LitPart {
        match self.tag() {
            b's' => LitPart::Static(self.string()),
            _ => LitPart::Interp(Box::new(self.expr())),
        }
    }

    fn expr(&mut self) -> Expr {
        let span = NOWHERE;
        let mut expr = match self.tag() {
            b'w' => Expr::Ident(self.name()),
            b'q' => Expr::StringLit {
                value: self.string(),
                span,
            },
            b'i' => Expr::IntLit {
                value: self.count() as i64,
                span,
            },
            b'x' => Expr::FloatLit {
                value: self.string().parse().expect("a number"),
                span,
            },
            b'c' => {
                let (name, type_args, args) = self.call();
                Expr::Constructor {
                    name,
                    type_args,
                    args,
                    span,
                }
            }
            b'l' => Expr::Lambda {
                params: self.product().into_iter().map(param).collect(),
                return_ty: self.ty(),
                body: self.block(),
                span,
            },
            b'j' => Expr::JsonLit {
                parts: self.each(Self::part),
                span,
            },
            b'h' => Expr::HtmlLit {
                parts: self.each(Self::part),
                span,
            },
            _ => Expr::FormatLit {
                parts: self.each(Self::part),
                span,
            },
        };
        while !self.has(';') {
            let from = Box::new(expr);
            expr = match self.tag() {
                b'.' => Expr::FieldAccess {
                    receiver: from,
                    field: self.name(),
                    span,
                },
                b'>' => {
                    let (method, type_args, args) = self.call();
                    Expr::MethodCall {
                        receiver: from,
                        method,
                        type_args,
                        args,
                        piped: true,
                        span,
                    }
                }
                b'm' => Expr::MethodCall {
                    receiver: from,
                    method: self.name(),
                    type_args: Vec::new(),
                    args: self.given(),
                    piped: false,
                    span,
                },
                b'|' => Expr::Match {
                    scrutinee: from,
                    arms: self.each(Self::arm),
                    span,
                },
                _ => Expr::Try { inner: from, span },
            };
        }
        expr
    }

    fn arm(&mut self) -> MatchArm {
        let mut param_ty = None;
        let mut literals = Vec::new();
        while !self.has(';') {
            match self.tag() {
                b't' => param_ty = Some(self.ty()),
                b'q' => literals.push(ArmLiteral::Str(self.string())),
                _ => literals.push(ArmLiteral::Int(self.count() as i64)),
            }
        }
        let of = match literals.first() {
            Some(ArmLiteral::Int(_)) => "Int",
            _ => "String",
        };
        MatchArm {
            param_ty: param_ty.unwrap_or_else(|| named(of)),
            literals,
            return_ty: self.perhaps().unwrap_or_else(|| elided_return_ty(NOWHERE)),
            body: self.block(),
            span: NOWHERE,
        }
    }
}

fn param(ty: TypeExpr) -> Param {
    Param { ty, span: NOWHERE }
}

fn format_float(value: f64) -> String {
    let text = value.to_string();
    match text.contains('.') {
        true => text,
        false => format!("{text}.0"),
    }
}
