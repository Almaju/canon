use crate::ast::extract_receiver_from_params;
use crate::ast::*;
use crate::error::{CanonError, Result, Span};
use crate::lexer::{Token, TokenKind};
use std::collections::{HashMap, HashSet};

/// Recursive-descent expressions and types both bottom out through
/// `parse_expr` / `parse_type_expr`, so a pathologically nested input
/// (`((((…))))` in type position, or a `-> Ctor` chain thousands deep)
/// would otherwise grow the call stack — or the `Expr`/`TypeExpr` tree a
/// later pass walks recursively — without bound and abort the process.
/// `nest_depth` turns that into a clean parse error instead.
const MAX_NEST_DEPTH: u32 = 256;

pub struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    /// Parse errors collected during error recovery. A single bad token
    /// no longer aborts the whole parse: `parse_recover` records the
    /// error, resynchronizes at the next item / block / arm boundary
    /// (`synchronize`), and keeps going, so one file can report many
    /// syntax errors at once.
    errors: Vec<CanonError>,
    /// Current expression/type nesting depth; see `MAX_NEST_DEPTH`.
    nest_depth: u32,
    /// The functions the source names, by the name the tree gives them
    /// (`take` is `Take`), each with where it is written.
    functions: Vec<Ident>,
    /// Those it declares.
    declared: HashSet<String>,
    /// Keep the names as written and a function's declaration in one
    /// piece, for the formatter.
    surface: bool,
}

impl Parser {
    pub fn new(tokens: Vec<Token>) -> Self {
        Self {
            tokens,
            pos: 0,
            errors: Vec::new(),
            nest_depth: 0,
            functions: Vec::new(),
            declared: HashSet::new(),
            surface: false,
        }
    }

    /// A parser whose tree keeps the names and declarations as written.
    pub fn surface(tokens: Vec<Token>) -> Self {
        Self {
            surface: true,
            ..Self::new(tokens)
        }
    }

    /// The functions the parsed source names, then those it declares.
    pub fn functions(&self) -> (&[Ident], &HashSet<String>) {
        (&self.functions, &self.declared)
    }

    /// The name the tree gives what `token` names. A function is written
    /// in lowercase and builds a type of its own that no source can
    /// write, so every later pass sees a constructor.
    fn named(&mut self, token: &Token) -> Ident {
        let written = token.lexeme.clone();
        let mut name = written.clone();
        if written.starts_with(char::is_lowercase) && written != "main" {
            name = crate::ast::capitalised(&written);
            self.functions.push(Ident {
                name: name.clone(),
                span: token.span,
            });
            if self.surface {
                name = written;
            }
        }
        Ident {
            name,
            span: token.span,
        }
    }

    /// Bumps the nesting depth and errors cleanly once it passes
    /// `MAX_NEST_DEPTH`, instead of letting the recursion (or a later
    /// recursive pass over the resulting tree) overflow the stack.
    /// Callers restore `self.nest_depth` to the value returned here once
    /// they're done, so depth is scoped to the call, not cumulative
    /// across sibling expressions.
    fn enter_nest(&mut self) -> Result<u32> {
        let saved = self.nest_depth;
        self.nest_depth += 1;
        if self.nest_depth > MAX_NEST_DEPTH {
            self.nest_depth = saved;
            return Err(CanonError::ParseError {
                message: format!(
                    "expression or type nested too deeply (limit: {MAX_NEST_DEPTH} levels)"
                ),
                span: self.current_span(),
            });
        }
        Ok(saved)
    }

    /// Parse the whole module, recovering from syntax errors to surface
    /// as many as possible in one pass. Returns the (possibly partial)
    /// module together with every parse error encountered; an empty
    /// error list means the parse is complete and faithful. This is the
    /// entry point multi-error consumers (the LSP, `canon check`) reach
    /// for; `parse` is the single-error wrapper over it.
    /// The tokens before `<-` when an import line starts here:
    /// `Name <- path`, or the names a module gives joined by `*`
    /// (`Claude * Prompt * Reply <- anthropic`).
    fn import_len(&self) -> Option<usize> {
        let kind = |i: usize| self.tokens.get(self.pos + i).map(|t| t.kind);
        let mut len = 0;
        loop {
            if kind(len) != Some(TokenKind::Ident) {
                return None;
            }
            len += 1;
            match kind(len) {
                Some(TokenKind::From) => return Some(len),
                Some(TokenKind::Star) => len += 1,
                _ => return None,
            }
        }
    }

    pub fn parse_recover(&mut self) -> (Module, Vec<CanonError>) {
        let start = self.current_span();
        let mut imports = Vec::new();
        let mut items = Vec::new();

        self.skip_newlines();
        while !self.is_at_end() {
            if let Some(len) = self.import_len() {
                let names: Vec<Token> = self.tokens[self.pos..self.pos + len]
                    .iter()
                    .step_by(2)
                    .cloned()
                    .collect();
                self.pos += len;
                let path = self.advance().clone();
                if !items.is_empty() {
                    self.errors.push(CanonError::ParseError {
                        message: format!(
                            "`{} <- {}`: a file's imports come before its declarations",
                            names[0].lexeme, path.lexeme
                        ),
                        span: names[0].span,
                    });
                }
                imports.extend(names.into_iter().map(|name| Import {
                    name: Ident {
                        name: name.lexeme,
                        span: name.span,
                    },
                    path: path.lexeme.clone(),
                }));
                self.skip_newlines();
                continue;
            }
            match self.parse_item() {
                Ok(item) => items.push(item),
                Err(err) => {
                    self.errors.push(err);
                    self.recover_to_item();
                }
            }
            self.skip_newlines();
        }

        if !self.surface {
            items = self.split_functions(items);
        }
        let end = self.previous_span();
        let module = Module {
            imports,
            items,
            span: span_join(start, end),
            wit: None,
        };
        (module, std::mem::take(&mut self.errors))
    }

    /// `take<T> = Int * List<T> => List<T>` as the type and the
    /// constructor it stands for: `Take<T> = List<T>` and
    /// `<T>(Int * List<T>) => Take<T>`. A function of any `T` that no
    /// equation of the file defines, or that the file also declares for
    /// one type, is a trait: the type alone, for each type to give its
    /// constructor. A function giving back one of its inputs changed is
    /// the message its other inputs make (`as_message`).
    fn split_functions(&self, mut items: Vec<Item>) -> Vec<Item> {
        for item in items.clone() {
            match item {
                Item::Function(f) if !f.anonymous && self.declared.contains(&f.name.name) => {
                    items = as_message(&f, &items).unwrap_or(items);
                }
                _ => {}
            }
        }
        let defined: HashSet<String> = items
            .iter()
            .filter_map(|item| match item {
                Item::Function(f) => f.sides(),
                Item::TypeDef(_) => None,
            })
            .flat_map(|(left, _)| calls(left))
            .collect();
        let given = |name: &str| {
            items
                .iter()
                .filter(
                    |item| matches!(item, Item::Function(f) if !f.anonymous && f.name.name == name),
                )
                .count()
        };
        let given: HashSet<String> = self
            .declared
            .iter()
            .filter(|name| given(name) > 1)
            .cloned()
            .collect();
        let mut out = Vec::new();
        for item in items {
            let func = match item {
                Item::Function(f) if !f.anonymous && self.declared.contains(&f.name.name) => f,
                other => {
                    out.push(other);
                    continue;
                }
            };
            let any = |ty: &TypeExpr| {
                let ty = match ty {
                    TypeExpr::Repeat { ty, .. } => ty,
                    ty => ty,
                };
                ty.simple_name()
                    .is_some_and(|n| func.generic_params.iter().any(|g| g.name.name == n))
            };
            let mut inputs = func.params.iter().flat_map(|p| match &p.ty {
                TypeExpr::Product { fields, .. } => &fields[..],
                ty => std::slice::from_ref(ty),
            });
            // `contains<T> = Set<T> * T => Bool` is about sets.
            let of_any = |ty: &TypeExpr| {
                any(ty) || matches!(ty, TypeExpr::Named { generics, .. } if generics.is_empty())
            };
            let is_trait = func.body.exprs.is_empty()
                && (given.contains(&func.name.name) || !defined.contains(&func.name.name))
                && inputs.clone().any(any)
                && inputs.all(of_any);
            let built = constructed_type_expr(&func.return_ty)
                .cloned()
                .unwrap_or_else(|| func.return_ty.clone());
            let text = type_expr_canonical(&built);
            let (carried, generics) = carried(&func, &text);
            let own = TypeExpr::Named {
                name: func.name.name.clone(),
                generics,
                span: func.name.span,
            };
            out.push(Item::TypeDef(TypeDef {
                name: func.name.clone(),
                generic_params: carried,
                body: built,
                function: true,
                span: func.span,
            }));
            if !is_trait {
                out.push(Item::Function(FunctionDef {
                    return_ty: rebuilt(&func.return_ty, &own),
                    anonymous: true,
                    ..func
                }));
            }
        }
        out
    }

    pub fn parse(&mut self) -> Result<Module> {
        let (module, errors) = self.parse_recover();
        match errors.into_iter().next() {
            Some(err) => Err(err),
            None => Ok(module),
        }
    }

    /// Parse a single expression from the token stream. Tooling entry
    /// point — LSP completion types the chain to the left of the cursor
    /// by parsing it in isolation (it never appears inside a complete,
    /// parseable declaration while the user is mid-keystroke).
    pub(crate) fn parse_expression(&mut self) -> Result<Expr> {
        self.parse_expr()
    }

    fn parse_item(&mut self) -> Result<Item> {
        let start_span = self.current_span();

        if self.at_equation() {
            return self.parse_equation(start_span);
        }

        // Anonymous constructor: `(A) => B { … }` declares the `B`
        // constructor — its identity is the typed arrow itself, so there
        // is no name to write (the language spec, § Types and Functions).
        // Nothing
        // else at top level starts with `(` or `<`.
        if self.check(TokenKind::LParen) || self.check(TokenKind::Lt) {
            return self.parse_anonymous_ctor(start_span);
        }

        let first = self.expect(TokenKind::Ident, "expected a top-level definition")?;
        // `Self` is the internal name every constructor is normalized to
        // (`resolve_new_syntax`), so a user declaration under that name
        // would masquerade as a constructor of its own receiver — reject
        // it here, where user-written source is still distinguishable
        // from the sentinel, like the literal-`main` rejection.
        if first.lexeme == "Self" {
            return Err(CanonError::ParseError {
                message: "the name `Self` is reserved for the compiler's constructor \
                          normalization — pick another type name"
                    .to_string(),
                span: first.span,
            });
        }
        let mut first_ident = Ident {
            name: first.lexeme.clone(),
            span: first.span,
        };
        // Parens-free single-input anonymous constructor: `Request =>
        // Response { … }`. A bare type name followed directly by the
        // declaration arrow (no `=`, no generic params) is the
        // unparenthesized form of `(Request) => Response { … }`.
        if self.at_decl_arrow() {
            return self.parse_paren_free_ctor(first_ident, start_span);
        }

        // Parens-free product/union/repetition input: `Todos * Msg
        // => Todos { … }`, `Int^2 => Ord { … }`. The declaration
        // arrow `=>` binds looser than the type operators `*` / `+` /
        // `^`, so the leading ident starts a compound input type.
        // Rewind to re-include it, parse the whole input type, then
        // require the arrow. (Generic-arg inputs like `Foo<T> * Bar`
        // still need parens — `<` steers to the generic-params path
        // below.)
        if self.check(TokenKind::Star)
            || self.check(TokenKind::Plus)
            || self.check(TokenKind::Caret)
        {
            self.pos -= 1;
            let input = self.parse_type_expr()?;
            let param = Param {
                ty: input,
                span: start_span,
            };
            return self.finish_anonymous_ctor(Vec::new(), vec![param], start_span);
        }

        let pre_eq_generics = if self.check(TokenKind::Lt) {
            self.parse_generic_params()?
        } else {
            Vec::new()
        };

        self.expect(TokenKind::Eq, "expected `=` in top-level definition")?;
        // `path = (Request) => String`, its input between parentheses,
        // is a binding.
        if first.lexeme.starts_with(char::is_lowercase)
            && !self.check(TokenKind::LParen)
            && !self.check(TokenKind::Lt)
        {
            first_ident = self.named(&first);
            return self.parse_function(first_ident, pre_eq_generics, start_span);
        }

        if self.check(TokenKind::LParen) || self.check(TokenKind::Lt) {
            let span = first_ident.span;
            return match self.parse_function_after_eq(first_ident, start_span)? {
                // A generic function type: `Each<T, U> = (T) => U`.
                Item::TypeDef(td) => Ok(Item::TypeDef(TypeDef {
                    generic_params: pre_eq_generics,
                    ..td
                })),
                _ if !pre_eq_generics.is_empty() => Err(CanonError::ParseError {
                    message: "generic parameters on function definitions go after `=`, not before"
                        .to_string(),
                    span,
                }),
                item => Ok(item),
            };
        }

        let body = self.parse_type_expr()?;
        if self.at_decl_arrow() {
            return Err(CanonError::ParseError {
                message: format!(
                    "`{}` is declared by an arrow: a function is written in lowercase",
                    first_ident.name
                ),
                span: first_ident.span,
            });
        }
        let end_span = self.previous_span();
        Ok(Item::TypeDef(TypeDef {
            name: first_ident,
            generic_params: pre_eq_generics,
            body,
            function: false,
            span: span_join(start_span, end_span),
        }))
    }

    /// `name<T> = Input => Output`, its body in the equations of the file
    /// or between braces.
    fn parse_function(
        &mut self,
        name: Ident,
        generic_params: Vec<GenericParam>,
        start_span: Span,
    ) -> Result<Item> {
        let input = self.parse_type_expr()?;
        if !self.at_decl_arrow() {
            return Err(CanonError::ParseError {
                message: "a lowercase name is a function, declared by an arrow \
                          (`take<T> = Int * List<T> => List<T>`): a type is capitalised"
                    .to_string(),
                span: name.span,
            });
        }
        let param = Param {
            span: input.span(),
            ty: input,
        };
        let Item::Function(func) =
            self.finish_anonymous_ctor(generic_params, vec![param], start_span)?
        else {
            unreachable!("an arrow declares a function");
        };
        self.declared.insert(name.name.clone());
        Ok(Item::Function(FunctionDef {
            name,
            anonymous: false,
            ..func
        }))
    }

    /// An equation starts with a value: a literal, a call
    /// (`Uppercase("GoodBye") = "GOODBYE"`), or a name piped or read
    /// (`List -> Reverse -> Reverse = List`). A declaration starts with
    /// a type name followed by anything else, its type parameters
    /// included (`Box<T> = T`).
    fn at_equation(&self) -> bool {
        match self.peek().kind {
            TokenKind::IntLit
            | TokenKind::FloatLit
            | TokenKind::StringLit
            | TokenKind::FmtText
            | TokenKind::FmtEnd
            | TokenKind::Minus
            | TokenKind::LBracket
            | TokenKind::LBrace => true,
            TokenKind::Ident => {
                // Past the type arguments of a generic call
                // (`Map<String, Int>() -> …`), the call's parenthesis.
                let mut at = self.pos + 1;
                let mut depth = 0;
                while let Some(token) = self.tokens.get(at) {
                    match token.kind {
                        TokenKind::Lt => depth += 1,
                        TokenKind::Gt => depth -= 1,
                        _ if depth == 0 => break,
                        _ => {}
                    }
                    at += 1;
                }
                // A long equation breaks before its first pipe.
                while self
                    .tokens
                    .get(at)
                    .is_some_and(|t| t.kind == TokenKind::Newline)
                {
                    at += 1;
                }
                self.tokens.get(at).is_some_and(|t| {
                    matches!(
                        t.kind,
                        TokenKind::LParen | TokenKind::Arrow | TokenKind::Dot
                    )
                })
            }
            _ => false,
        }
    }

    /// `expr = expected` at top level: an equation, which `canon test`
    /// checks. It reads as the function `=` whose body compares both
    /// sides (`expr -> Eq(expected)`), so every pass sees an ordinary
    /// body.
    fn parse_equation(&mut self, start_span: Span) -> Result<Item> {
        let left = self.parse_expr()?;
        // The sign of a long law stands on the next line.
        if self.peek_past_newlines() == TokenKind::Eq {
            self.skip_newlines();
        }
        let sign = self
            .expect(TokenKind::Eq, "expected `=` after an equation's left side")?
            .span;
        let right = self.parse_expr()?;
        let span = span_join(start_span, self.previous_span());
        Ok(Item::Function(crate::ast::equation(
            left, right, sign, span,
        )))
    }

    /// `(A * B) -> C { … }` at top level — the anonymous constructor
    /// declaration. The synthesized `name` is the constructed type
    /// (`C`; `Result`/`Option`/`Future` wrappers peeled), so downstream
    /// (resolve_new_syntax, checker, codegen) treats it exactly like a
    /// self-named constructor; `anonymous` tells the formatter to emit
    /// the arrow form back out.
    fn parse_anonymous_ctor(&mut self, start_span: Span) -> Result<Item> {
        let generic_params = if self.check(TokenKind::Lt) {
            self.parse_generic_params()?
        } else {
            Vec::new()
        };
        self.expect(TokenKind::LParen, "expected `(` to begin parameter list")?;
        let mut params = Vec::new();
        if !self.check(TokenKind::RParen) {
            params.push(self.parse_param()?);
            if self.check(TokenKind::Comma) {
                return Err(self.comma_params_error());
            }
        }
        self.expect(TokenKind::RParen, "expected `)` to close parameter list")?;
        self.finish_anonymous_ctor(generic_params, params, start_span)
    }

    /// A single-input anonymous constructor with the parentheses dropped:
    /// `Request => Response { … }` is exactly `(Request) => Response { … }`.
    /// The leading type has already been consumed as `input`. Only the
    /// unparenthesized *single named* input reaches here — products,
    /// generics, and the nullary entry keep their parentheses, so the
    /// parse stays unambiguous (`*` / `<` never open a paren-free arrow).
    fn parse_paren_free_ctor(&mut self, input: Ident, start_span: Span) -> Result<Item> {
        let param = Param {
            ty: TypeExpr::Named {
                name: input.name.clone(),
                generics: Vec::new(),
                span: input.span,
            },
            span: input.span,
        };
        self.finish_anonymous_ctor(Vec::new(), vec![param], start_span)
    }

    /// Shared tail of every anonymous-constructor form: the declaration
    /// arrow, return type, constructed-name derivation, and body.
    fn finish_anonymous_ctor(
        &mut self,
        generic_params: Vec<GenericParam>,
        params: Vec<Param>,
        start_span: Span,
    ) -> Result<Item> {
        self.expect_decl_arrow("expected `=>` before return type")?;
        let return_ty = self.parse_type_expr()?;
        let Some(ctor_name) = crate::ast::constructed_type_name(&return_ty) else {
            return Err(CanonError::ParseError {
                message: "an anonymous constructor's return type must name the constructed type \
                          (`(A) => B { … }` declares the `B` constructor)"
                    .to_string(),
                span: start_span,
            });
        };
        // Without a body, the equations of the file define it.
        let body = if self.check(TokenKind::LBrace) {
            self.parse_block()?
        } else {
            Block {
                exprs: Vec::new(),
                span: self.previous_span(),
            }
        };
        let end_span = self.previous_span();
        Ok(Item::Function(FunctionDef {
            receiver: None,
            name: Ident {
                name: ctor_name,
                span: start_span,
            },
            generic_params,
            params,
            return_ty,
            body,
            extern_wasm: None,
            anonymous: true,
            span: span_join(start_span, end_span),
        }))
    }

    fn parse_function_after_eq(&mut self, name: Ident, start_span: Span) -> Result<Item> {
        let generic_params = if self.check(TokenKind::Lt) {
            self.parse_generic_params()?
        } else {
            Vec::new()
        };

        self.expect(TokenKind::LParen, "expected `(` to begin parameter list")?;
        let mut params = Vec::new();
        if !self.check(TokenKind::RParen) {
            params.push(self.parse_param()?);
            if self.check(TokenKind::Comma) {
                return Err(self.comma_params_error());
            }
        }
        self.expect(TokenKind::RParen, "expected `)` to close parameter list")?;
        self.expect_decl_arrow("expected `=>` before return type")?;
        let return_ty = self.parse_type_expr()?;

        if self.check(TokenKind::LBrace) {
            let body = self.parse_block()?;
            let end_span = self.previous_span();

            // Extract receiver from first param component
            let (final_receiver, final_params) = if name.name == "main" || params.is_empty() {
                // main or no-param function: no receiver
                (None, params)
            } else if matches!(
                crate::ast::entry_world_of(&return_ty),
                Some(crate::ast::EntryWorld::Http)
            ) {
                // World-shape return (`Response` / `Result<Response, _>`):
                // this is an HTTP entry, not a method. Suppress receiver
                // extraction so `home = (Request) -> Response { … }` stays
                // a free function with `Request` as its parameter (not
                // a method on `Request`). See the entry-point rule
                // (docs/src/spec/functions.md).
                (None, params)
            } else if Self::is_pascal_case_str(&name.name) {
                // PascalCase: defer to post-parse resolve_new_syntax
                (None, params)
            } else {
                // camelCase with params: extract first component as receiver
                extract_receiver_from_params(params)
            };

            return Ok(Item::Function(FunctionDef {
                receiver: final_receiver,
                name,
                generic_params,
                params: final_params,
                return_ty,
                body,
                extern_wasm: None,
                anonymous: false,
                span: span_join(start_span, end_span),
            }));
        }

        let end_span = self.previous_span();
        let func_ty_span = span_join(start_span, end_span);
        let function_ty = TypeExpr::Function {
            generic_params,
            params: params.into_iter().map(|p| p.ty).collect(),
            return_ty: Box::new(return_ty),
            span: func_ty_span,
        };
        Ok(Item::TypeDef(TypeDef {
            name,
            generic_params: Vec::new(),
            body: function_ty,
            function: false,
            span: func_ty_span,
        }))
    }

    fn parse_generic_params(&mut self) -> Result<Vec<GenericParam>> {
        self.expect(TokenKind::Lt, "expected `<` to begin generic parameters")?;
        let mut params = Vec::new();
        if !self.check(TokenKind::Gt) {
            loop {
                let start = self.current_span();
                let name_tok = self.expect(TokenKind::Ident, "expected generic parameter name")?;
                let name = Ident {
                    name: name_tok.lexeme.clone(),
                    span: name_tok.span,
                };
                let bound = if self.check(TokenKind::Colon) {
                    self.advance();
                    let token = self.peek().clone();
                    if token.lexeme.starts_with(char::is_lowercase) {
                        self.advance();
                        Some(TypeExpr::Named {
                            name: self.named(&token).name,
                            generics: Vec::new(),
                            span: token.span,
                        })
                    } else {
                        Some(self.parse_type_expr()?)
                    }
                } else {
                    None
                };
                let end = self.previous_span();
                params.push(GenericParam {
                    name,
                    bound,
                    span: span_join(start, end),
                });
                if self.check(TokenKind::Comma) {
                    self.advance();
                } else {
                    break;
                }
            }
        }
        self.expect(TokenKind::Gt, "expected `>` to close generic parameters")?;
        Ok(params)
    }

    fn parse_param(&mut self) -> Result<Param> {
        let start = self.current_span();
        let ty = self.parse_type_expr()?;
        let end = self.previous_span();
        Ok(Param {
            ty,
            span: span_join(start, end),
        })
    }

    fn parse_type_expr(&mut self) -> Result<TypeExpr> {
        let saved = self.enter_nest()?;
        let result = self.parse_type_union();
        self.nest_depth = saved;
        result
    }

    fn parse_type_union(&mut self) -> Result<TypeExpr> {
        let start = self.current_span();
        let first = self.parse_type_product()?;
        // Allow the `+` to appear on the next line so that multi-line union
        // type definitions (emitted by the formatter) round-trip correctly.
        if self.peek_past_newlines() != TokenKind::Plus {
            return Ok(first);
        }
        let mut variants = vec![first];
        while self.peek_past_newlines() == TokenKind::Plus {
            self.skip_newlines();
            self.advance(); // consume `+`
            self.skip_newlines();
            variants.push(self.parse_type_product()?);
        }
        let end = self.previous_span();
        Ok(TypeExpr::Union {
            variants,
            span: span_join(start, end),
        })
    }

    fn parse_type_product(&mut self) -> Result<TypeExpr> {
        let start = self.current_span();
        let first = self.parse_type_postfix()?;
        // Allow the `*` to appear on the next line so that multi-line product
        // type definitions (emitted by the formatter) round-trip correctly.
        if self.peek_past_newlines() != TokenKind::Star {
            return Ok(first);
        }
        let mut fields = vec![first];
        while self.peek_past_newlines() == TokenKind::Star {
            self.skip_newlines();
            self.advance(); // consume `*`
            self.skip_newlines();
            fields.push(self.parse_type_postfix()?);
        }
        let end = self.previous_span();
        Ok(TypeExpr::Product {
            fields,
            span: span_join(start, end),
        })
    }

    fn parse_type_postfix(&mut self) -> Result<TypeExpr> {
        let start = self.current_span();
        let atom = self.parse_type_atom()?;
        if !self.check(TokenKind::Caret) {
            return Ok(atom);
        }
        self.advance();
        // `T^N` is the N-fold product; there is no `T^*` — an unbounded
        // sequence is a `List<T>`.
        let count_tok = self.expect(
            TokenKind::IntLit,
            "expected a count after `^` (`T^3`); an unbounded sequence is a `List<T>`",
        )?;
        let count: u64 = count_tok
            .lexeme
            .parse()
            .map_err(|_| CanonError::ParseError {
                message: format!("invalid integer `{}` in repetition count", count_tok.lexeme),
                span: count_tok.span,
            })?;
        let end = self.previous_span();
        Ok(TypeExpr::Repeat {
            ty: Box::new(atom),
            count,
            span: span_join(start, end),
        })
    }

    fn parse_type_atom(&mut self) -> Result<TypeExpr> {
        let start = self.current_span();

        // Function type: `(Params) -> Ret` or `<T>(Params) -> Ret`
        if self.check(TokenKind::Lt) || self.check(TokenKind::LParen) {
            let generic_params = if self.check(TokenKind::Lt) {
                self.parse_generic_params()?
            } else {
                Vec::new()
            };
            self.expect(TokenKind::LParen, "expected `(` to begin function type")?;
            let mut params = Vec::new();
            if !self.check(TokenKind::RParen) {
                params.push(self.parse_type_expr()?);
                if self.check(TokenKind::Comma) {
                    return Err(self.comma_params_error());
                }
            }
            self.expect(TokenKind::RParen, "expected `)` to close function type")?;
            // `(T)` with no `->` following is type *grouping*, not a
            // function type — the formatter parenthesises function-typed
            // product members (`Stream<T> * ((T) -> Bool)`), so the
            // parens must round-trip. Only the single-type, non-generic
            // form qualifies as a group.
            if !self.at_decl_arrow() && generic_params.is_empty() && params.len() == 1 {
                return Ok(params.pop().unwrap());
            }
            self.expect_decl_arrow("expected `=>` in function type")?;
            let return_ty = self.parse_type_postfix()?;
            let end = self.previous_span();
            return Ok(TypeExpr::Function {
                generic_params,
                params,
                return_ty: Box::new(return_ty),
                span: span_join(start, end),
            });
        }

        let name_tok = self.expect(TokenKind::Ident, "expected a type name")?;
        let name = name_tok.lexeme.clone();

        let mut generics = Vec::new();
        if self.check(TokenKind::Lt) {
            self.advance();
            if !self.check(TokenKind::Gt) {
                loop {
                    generics.push(self.parse_type_expr()?);
                    if self.check(TokenKind::Comma) {
                        self.advance();
                    } else {
                        break;
                    }
                }
            }
            self.expect(TokenKind::Gt, "expected `>` to close generic application")?;
        }

        let end = self.previous_span();
        Ok(TypeExpr::Named {
            name,
            generics,
            span: span_join(start, end),
        })
    }

    fn parse_block(&mut self) -> Result<Block> {
        let lbrace = self.expect(TokenKind::LBrace, "expected `{` to begin block")?;
        let start = lbrace.span;

        let mut exprs = Vec::new();
        self.skip_newlines();
        while !self.check(TokenKind::RBrace) && !self.is_at_end() {
            exprs.push(self.parse_expr()?);
            self.skip_newlines();
        }
        let rbrace = self.expect(TokenKind::RBrace, "expected `}` to close block")?;

        Ok(Block {
            exprs,
            span: span_join(start, rbrace.span),
        })
    }

    /// An argument-position expression: a normal expression possibly joined
    /// with `*` into a value-level product. Used inside `(...)` arg lists.
    /// A call's argument: one expression, or a product of them.
    ///
    /// A `*` continuation may sit on its own line. That is unambiguous
    /// here and only here: dispatch arms are also written `* X => Y {…}`,
    /// but they are parsed by `finish_dispatch` from a `(` that follows
    /// `->` directly, never through an argument list — every caller of
    /// this function is already inside a `(` opened after a name. Without
    /// the newline the wrapped spelling is a parse error, which leaves a
    /// wide product as the one expression with no multi-line form.
    fn parse_arg_expr(&mut self) -> Result<Expr> {
        let first = self.parse_expr()?;
        if self.peek_past_newlines() != TokenKind::Star {
            return Ok(first);
        }
        self.skip_newlines();
        let start_span = first.span();
        let mut fields = vec![first];
        while self.peek_past_newlines() == TokenKind::Star {
            self.skip_newlines();
            self.advance();
            self.skip_newlines();
            fields.push(self.parse_expr()?);
        }
        let end_span = self.previous_span();
        Ok(Expr::ProductValue {
            fields,
            span: span_join(start_span, end_span),
        })
    }

    fn parse_expr(&mut self) -> Result<Expr> {
        let saved = self.enter_nest()?;
        let result = self.parse_expr_impl();
        self.nest_depth = saved;
        result
    }

    fn parse_expr_impl(&mut self) -> Result<Expr> {
        let mut expr = self.parse_primary()?;
        loop {
            let next = self.peek_past_newlines();
            let continues_chain = matches!(
                next,
                TokenKind::Dot | TokenKind::Question | TokenKind::Arrow
            );
            if continues_chain {
                self.skip_newlines();
                // A `.`/`?`/`->` chain doesn't recurse back through
                // `parse_expr` — it grows `expr` in this same loop — so
                // a long chain (`1 -> Sum(1) -> Sum(1) -> …`) wouldn't
                // trip `enter_nest`'s call-depth check even though it
                // builds an `Expr` tree just as deep, and a later pass
                // walking that tree recursively (the formatter, checker,
                // or codegen) would overflow the stack instead. Bump the
                // same counter per link so a too-long chain is rejected
                // here too; the `parse_expr` wrapper restores it on
                // return.
                self.enter_nest()?;
            }
            if self.check(TokenKind::Dot) {
                self.advance();
                // Positional access into a repetition parameter:
                // `Int.1`, `Int.2` (the language spec § Repetition).
                // The index is 1-based and rides in the field name; the
                // checker validates it against the parameter's count.
                if self.check(TokenKind::IntLit) {
                    let idx_tok = self.advance().clone();
                    let start_span = expr.span();
                    expr = Expr::FieldAccess {
                        receiver: Box::new(expr),
                        field: Ident {
                            name: idx_tok.lexeme.clone(),
                            span: idx_tok.span,
                        },
                        span: span_join(start_span, idx_tok.span),
                    };
                    continue;
                }
                let name_tok =
                    self.expect(TokenKind::Ident, "expected method or field name after `.`")?;
                let ident = Ident {
                    name: name_tok.lexeme.clone(),
                    span: name_tok.span,
                };
                // Optional generic type args after the field/method
                // name (`value.Inserted<String, Int>(…)`, etc.). See
                // `parse_expr_type_args` for the rationale.
                let type_args = self.parse_expr_type_args(&name_tok.lexeme)?;
                // `value.X` with no `(` after is field access; with `(`
                // it's a method call. A field access names a component,
                // not a call, so type arguments have nothing to apply to.
                if !self.check(TokenKind::LParen) {
                    if !type_args.is_empty() {
                        return Err(CanonError::ParseError {
                            message: "type arguments are not allowed on field access".to_string(),
                            span: name_tok.span,
                        });
                    }
                    let start_span = expr.span();
                    expr = Expr::FieldAccess {
                        receiver: Box::new(expr),
                        field: ident,
                        span: span_join(start_span, name_tok.span),
                    };
                    continue;
                }
                self.advance();
                self.skip_newlines();
                let mut args = Vec::new();
                if !self.check(TokenKind::RParen) {
                    args.push(self.parse_arg_expr()?);
                    self.skip_newlines();
                    if self.check(TokenKind::Comma) {
                        return Err(self.comma_args_error());
                    }
                }
                let rparen = self.expect(TokenKind::RParen, "expected `)` to close method call")?;
                let start_span = expr.span();
                expr = Expr::MethodCall {
                    receiver: Box::new(expr),
                    method: ident,
                    type_args,
                    args,
                    piped: false,
                    span: span_join(start_span, rparen.span),
                };
            } else if self.check(TokenKind::Question) {
                let q = self.advance().clone();
                let start_span = expr.span();
                expr = Expr::Try {
                    inner: Box::new(expr),
                    exits: Vec::new(),
                    converted: Vec::new(),
                    span: span_join(start_span, q.span),
                };
            } else if self.check(TokenKind::Arrow) {
                // Value-level pipe: `value -> Name` (optionally
                // `-> Name(rest…)`) sends the value along a declared
                // constructor arrow — the call-site mirror of the
                // declaration form `(A) => B { … }`. Semantically
                // identical to `Name(value, rest…)`; the value fills
                // the first slot of the constructor's input product.
                // The right-hand side is a PascalCase type name, so
                // a following `.`, `?`, or `->` continues the chain
                // on the pipe's result. Unambiguous in expression
                // position: `->` otherwise appears only inside lambda
                // signatures, which are opened by `(` at expression
                // *start* and consume their own arrow.
                self.advance();
                self.skip_newlines();
                // Dispatch on the pipe: `value -> ( arms )`. The `(`
                // opens an arm group (parens isolate the match, they
                // don't declare arguments), distinguishing it from the
                // pipe-into-constructor form `value -> Name(rest…)`.
                if self.check(TokenKind::LParen) {
                    self.advance();
                    expr = self.finish_dispatch(expr)?;
                    continue;
                }
                let name_tok = self.expect(TokenKind::Ident, "expected a type name after `->`")?;
                let method = self.named(&name_tok);
                let type_args = self.parse_expr_type_args(&method.name)?;
                let mut args = vec![expr];
                let mut end_span = name_tok.span;
                if self.check(TokenKind::LParen) {
                    self.advance();
                    self.skip_newlines();
                    if !self.check(TokenKind::RParen) {
                        args.push(self.parse_arg_expr()?);
                        self.skip_newlines();
                        if self.check(TokenKind::Comma) {
                            return Err(self.comma_args_error());
                        }
                    }
                    let rparen =
                        self.expect(TokenKind::RParen, "expected `)` to close pipe arguments")?;
                    end_span = rparen.span;
                }
                let receiver = args.remove(0);
                let start_span = receiver.span();
                expr = Expr::MethodCall {
                    receiver: Box::new(receiver),
                    method,
                    type_args,
                    args,
                    piped: true,
                    span: span_join(start_span, end_span),
                };
            } else {
                break;
            }
        }
        Ok(expr)
    }

    fn parse_primary(&mut self) -> Result<Expr> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::LParen => self.parse_lambda(),
            TokenKind::Ident => {
                self.advance();
                // Optional generic type arguments after a PascalCase
                // identifier (`Map<String, Int>()`). See
                // `parse_expr_type_args` for the rationale.
                let type_args = self.parse_expr_type_args(&tok.lexeme)?;
                if self.check(TokenKind::LParen) {
                    self.advance();
                    self.skip_newlines();
                    let mut args = Vec::new();
                    if !self.check(TokenKind::RParen) {
                        args.push(self.parse_arg_expr()?);
                        self.skip_newlines();
                        if self.check(TokenKind::Comma) {
                            return Err(self.comma_args_error());
                        }
                    }
                    let rparen =
                        self.expect(TokenKind::RParen, "expected `)` to close constructor")?;
                    return Ok(Expr::Constructor {
                        name: self.named(&tok),
                        type_args,
                        args,
                        span: span_join(tok.span, rparen.span),
                    });
                }
                if !type_args.is_empty() {
                    return Err(CanonError::ParseError {
                        message: "type arguments require a call: write `Name<Args>(…)`".to_string(),
                        span: tok.span,
                    });
                }
                Ok(Expr::Ident(Ident {
                    name: tok.lexeme,
                    span: tok.span,
                }))
            }
            TokenKind::StringLit => {
                self.advance();
                Ok(Expr::StringLit {
                    value: tok.lexeme,
                    span: tok.span,
                })
            }
            TokenKind::IntLit => {
                self.advance();
                let value: i64 = tok.lexeme.parse().map_err(|_| CanonError::ParseError {
                    message: format!("invalid integer literal `{}`", tok.lexeme),
                    span: tok.span,
                })?;
                Ok(Expr::IntLit {
                    value,
                    span: tok.span,
                })
            }
            TokenKind::FloatLit => {
                self.advance();
                let value: f64 = tok.lexeme.parse().map_err(|_| CanonError::ParseError {
                    message: format!("invalid float literal `{}`", tok.lexeme),
                    span: tok.span,
                })?;
                Ok(Expr::FloatLit {
                    value,
                    span: tok.span,
                })
            }
            TokenKind::LBrace => {
                let open = tok.span;
                self.advance();
                let mut builder = JsonPartBuilder::new();
                builder.push_char('{');
                self.parse_json_object_body(open, &mut builder)?;
                builder.push_char('}');
                let end = self.previous_span();
                Ok(Expr::JsonLit {
                    parts: builder.finish(),
                    span: span_join(open, end),
                })
            }
            TokenKind::LBracket => {
                let open = tok.span;
                self.advance();
                let mut builder = JsonPartBuilder::new();
                builder.push_char('[');
                self.parse_json_array_body(open, &mut builder)?;
                builder.push_char(']');
                let end = self.previous_span();
                Ok(Expr::JsonLit {
                    parts: builder.finish(),
                    span: span_join(open, end),
                })
            }
            TokenKind::HtmlText | TokenKind::HtmlEnd => self.parse_html_literal(),
            TokenKind::FmtText | TokenKind::FmtEnd => self.parse_format_literal(),
            _ => Err(CanonError::ParseError {
                message: format!("expected an expression (got {})", tok.kind),
                span: tok.span,
            }),
        }
    }

    /// Parse an HTML literal from the raw-fragment tokens the scanner
    /// emits: zero or more `HtmlText` fragments (each followed by an
    /// interpolated expression — the scanner already consumed the
    /// hole's braces) and a final `HtmlEnd` fragment.
    ///
    /// Pure-literal interpolations fold to Static text so an
    /// all-constant literal stays zero-runtime-cost: strings are
    /// HTML-escaped at parse time, ints/floats render as digits, and a
    /// nested HTML literal splices its parts verbatim (it is already
    /// HTML). Anything with runtime content becomes an `Interp` part,
    /// which the codegen `-> Escaped`-converts and concats into the
    /// surrounding markup.
    fn parse_html_literal(&mut self) -> Result<Expr> {
        let start = self.peek().span;
        let mut parts: Vec<HtmlLitPart> = Vec::new();
        loop {
            let tok = self.peek().clone();
            let is_end = match tok.kind {
                TokenKind::HtmlText => false,
                TokenKind::HtmlEnd => true,
                _ => {
                    return Err(CanonError::ParseError {
                        message: format!(
                            "expected `}}` to close HTML interpolation (got {})",
                            tok.kind
                        ),
                        span: tok.span,
                    });
                }
            };
            self.advance();
            push_html_static(&mut parts, &tok.lexeme);
            if is_end {
                break;
            }
            self.skip_newlines();
            let expr = self.parse_expr()?;
            self.skip_newlines();
            match expr {
                Expr::StringLit { value, .. } => {
                    push_html_static(&mut parts, &html_encode_text(&value));
                }
                Expr::IntLit { value, .. } => {
                    push_html_static(&mut parts, &value.to_string());
                }
                Expr::FloatLit { value, .. } => {
                    push_html_static(&mut parts, &value.to_string());
                }
                Expr::HtmlLit {
                    parts: inner_parts, ..
                } => {
                    // Splice the nested literal's parts directly so
                    // static chunks merge into the outer accumulator.
                    for p in inner_parts {
                        match p {
                            HtmlLitPart::Static(s) => push_html_static(&mut parts, &s),
                            HtmlLitPart::Interp(e) => parts.push(HtmlLitPart::Interp(e)),
                        }
                    }
                }
                other => {
                    parts.push(HtmlLitPart::Interp(Box::new(other)));
                }
            }
        }
        let end = self.previous_span();
        Ok(Expr::HtmlLit {
            parts,
            span: span_join(start, end),
        })
    }

    /// Parse a backtick format string from the raw-fragment tokens the
    /// scanner emits: zero or more `FmtText` fragments (each followed by
    /// an interpolated expression — the scanner already consumed the
    /// hole's braces) and a final `FmtEnd` fragment.
    ///
    /// Pure-literal interpolations fold to Static text (a string splices
    /// verbatim — no HTML escaping, unlike `parse_html_literal` — and
    /// ints/floats render as digits), so a fully constant backtick string
    /// collapses to a single `StringLit`, making `` `hi` `` identical to
    /// `"hi"` and keeping `canon check --fix`'s canonical plain-quote form.
    /// Anything with runtime content becomes an `Interp` part, which the
    /// codegen `-> String`-converts and concats into the surrounding text.
    fn parse_format_literal(&mut self) -> Result<Expr> {
        let start = self.peek().span;
        let mut parts: Vec<FormatLitPart> = Vec::new();
        loop {
            let tok = self.peek().clone();
            let is_end = match tok.kind {
                TokenKind::FmtText => false,
                TokenKind::FmtEnd => true,
                _ => {
                    return Err(CanonError::ParseError {
                        message: format!(
                            "expected `}}` to close format-string interpolation (got {})",
                            tok.kind
                        ),
                        span: tok.span,
                    });
                }
            };
            self.advance();
            push_fmt_static(&mut parts, &tok.lexeme);
            if is_end {
                break;
            }
            self.skip_newlines();
            let expr = self.parse_expr()?;
            self.skip_newlines();
            match expr {
                Expr::StringLit { value, .. } => {
                    push_fmt_static(&mut parts, &value);
                }
                Expr::IntLit { value, .. } => {
                    push_fmt_static(&mut parts, &value.to_string());
                }
                Expr::FloatLit { value, .. } => {
                    push_fmt_static(&mut parts, &value.to_string());
                }
                Expr::FormatLit {
                    parts: inner_parts, ..
                } => {
                    // Splice a nested backtick string's parts directly so
                    // static chunks merge into the outer accumulator.
                    for p in inner_parts {
                        match p {
                            FormatLitPart::Static(s) => push_fmt_static(&mut parts, &s),
                            FormatLitPart::Interp(e) => parts.push(FormatLitPart::Interp(e)),
                        }
                    }
                }
                other => {
                    parts.push(FormatLitPart::Interp(Box::new(other)));
                }
            }
        }
        let end = self.previous_span();
        let span = span_join(start, end);
        // A backtick string with no interpolation is just a string
        // constant — fold it so canonical form stays plain-quoted.
        if !parts.iter().any(|p| matches!(p, FormatLitPart::Interp(_))) {
            let value = parts
                .into_iter()
                .map(|p| match p {
                    FormatLitPart::Static(s) => s,
                    FormatLitPart::Interp(_) => unreachable!("checked no Interp above"),
                })
                .collect::<String>();
            return Ok(Expr::StringLit { value, span });
        }
        Ok(Expr::FormatLit { parts, span })
    }

    fn parse_json_object_body(
        &mut self,
        open_span: Span,
        builder: &mut JsonPartBuilder,
    ) -> Result<()> {
        self.skip_newlines();
        let mut first = true;
        while !self.check(TokenKind::RBrace) && !self.is_at_end() {
            if !first {
                self.expect(TokenKind::Comma, "expected `,` or `}` in JSON object")?;
                self.skip_newlines();
                if self.check(TokenKind::RBrace) {
                    break; // trailing comma
                }
                builder.push_char(',');
            }
            first = false;
            let key_tok =
                self.expect(TokenKind::StringLit, "expected string key in JSON object")?;
            builder.push_text(&json_encode_string(&key_tok.lexeme));
            self.skip_newlines();
            self.expect(TokenKind::Colon, "expected `:` after JSON key")?;
            self.skip_newlines();
            builder.push_char(':');
            self.parse_json_value(open_span, builder)?;
            self.skip_newlines();
        }
        self.expect(TokenKind::RBrace, "expected `}` to close JSON object")?;
        Ok(())
    }

    fn parse_json_array_body(
        &mut self,
        open_span: Span,
        builder: &mut JsonPartBuilder,
    ) -> Result<()> {
        self.skip_newlines();
        let mut first = true;
        while !self.check(TokenKind::RBracket) && !self.is_at_end() {
            if !first {
                self.expect(TokenKind::Comma, "expected `,` or `]` in JSON array")?;
                self.skip_newlines();
                if self.check(TokenKind::RBracket) {
                    break; // trailing comma
                }
                builder.push_char(',');
            }
            first = false;
            self.parse_json_value(open_span, builder)?;
            self.skip_newlines();
        }
        self.expect(TokenKind::RBracket, "expected `]` to close JSON array")?;
        Ok(())
    }

    /// Parse a single JSON value, appending it to `builder`. The strategy:
    ///
    /// 1. JSON-only forms (`{`, `[`, the keywords `true` / `false` /
    ///    `null`, and `-IntLit` / `-FloatLit` since Canon has no unary
    ///    minus at expression level) are consumed directly and emitted
    ///    as Static text.
    /// 2. Everything else is parsed as a full Canon expression. If the
    ///    resulting expression is itself a pure literal
    ///    (`StringLit` / `IntLit` / `FloatLit` / `JsonLit`), it's still
    ///    emitted as Static — so `{"k": 42}` stays fully constant. Any
    ///    expression with runtime content (`Ident`, `MethodCall`, etc.)
    ///    becomes an `Interp` part, which the codegen later
    ///    `-> Encoded`-converts and concats into the surrounding
    ///    scaffolding.
    ///
    /// This two-tier approach lets `{"x": foo.bar()}` parse as a JSON
    /// literal *with* an interpolated expression, without committing
    /// eagerly to the literal-shaped path on bare `IntLit`s.
    fn parse_json_value(&mut self, _open_span: Span, builder: &mut JsonPartBuilder) -> Result<()> {
        let saved = self.enter_nest()?;
        let result = self.parse_json_value_impl(_open_span, builder);
        self.nest_depth = saved;
        result
    }

    fn parse_json_value_impl(
        &mut self,
        _open_span: Span,
        builder: &mut JsonPartBuilder,
    ) -> Result<()> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::LBrace => {
                self.advance();
                builder.push_char('{');
                self.parse_json_object_body(tok.span, builder)?;
                builder.push_char('}');
                return Ok(());
            }
            TokenKind::LBracket => {
                self.advance();
                builder.push_char('[');
                self.parse_json_array_body(tok.span, builder)?;
                builder.push_char(']');
                return Ok(());
            }
            TokenKind::Minus => {
                // `-IntLit` / `-FloatLit` are folded as a static JSON
                // negative number. Canon has no general unary-minus, so
                // a bare `-` followed by anything else is an error here.
                self.advance();
                let num = self.peek().clone();
                match num.kind {
                    TokenKind::IntLit | TokenKind::FloatLit => {
                        self.advance();
                        builder.push_char('-');
                        builder.push_text(&num.lexeme);
                        return Ok(());
                    }
                    _ => {
                        return Err(CanonError::ParseError {
                            message: "expected a number after `-` in JSON literal".to_string(),
                            span: num.span,
                        });
                    }
                }
            }
            TokenKind::Ident if matches!(tok.lexeme.as_str(), "true" | "false" | "null") => {
                // JSON keywords: not valid Canon identifiers, so we have
                // to handle them before `parse_expr` would choke. (Canon
                // booleans are capitalised: `True()` / `False()`.)
                self.advance();
                builder.push_text(&tok.lexeme);
                return Ok(());
            }
            _ => {}
        }

        // General case: parse a full Canon expression. This handles
        // bare literals (`42`, `"hi"`), method chains (`x.foo()`,
        // `1.add(2)`), constructors (`Email("a")`), field access
        // (`User.Email`), `?` on Results, etc.
        let expr = self.parse_expr()?;
        // Fold pure-literal exprs into Static text so all-constant JSON
        // literals stay zero-runtime-cost. Anything with runtime content
        // becomes an Interp.
        match expr {
            Expr::StringLit { value, .. } => {
                builder.push_text(&json_encode_string(&value));
            }
            Expr::IntLit { value, .. } => {
                builder.push_text(&value.to_string());
            }
            Expr::FloatLit { value, .. } => {
                builder.push_text(&value.to_string());
            }
            Expr::JsonLit { parts, .. } => {
                // Inline the nested literal's parts directly so static
                // chunks merge into the outer accumulator.
                for p in parts {
                    match p {
                        JsonLitPart::Static(s) => builder.push_text(&s),
                        JsonLitPart::Interp(e) => builder.push_interp(*e),
                    }
                }
            }
            other => {
                builder.push_interp(other);
            }
        }
        Ok(())
    }

    fn parse_lambda(&mut self) -> Result<Expr> {
        let lparen = self.expect(TokenKind::LParen, "expected `(` to begin lambda")?;
        let mut params = Vec::new();
        if !self.check(TokenKind::RParen) {
            params.push(self.parse_param()?);
            if self.check(TokenKind::Comma) {
                return Err(self.comma_params_error());
            }
        }
        self.expect(
            TokenKind::RParen,
            "expected `)` to close lambda parameter list",
        )?;
        self.expect_decl_arrow("expected `=>` after lambda parameter list")?;
        let return_ty = self.parse_type_expr()?;
        let body = self.parse_block()?;
        Ok(Expr::Lambda {
            params,
            return_ty,
            body,
            span: span_join(lparen.span, self.previous_span()),
        })
    }

    /// Comma-separated argument lists are gone from the language: a call
    /// takes at most one argument, and multiple inputs are combined into
    /// a product. Position never carries meaning.
    fn comma_args_error(&self) -> CanonError {
        CanonError::ParseError {
            message: "comma-separated arguments are not allowed: combine inputs into a \
                      product with `*` — write `Name(a * b)`, not `Name(a, b)`. Position \
                      never carries meaning in Canon."
                .to_string(),
            span: self.peek().span,
        }
    }

    /// The declaration-side mirror of `comma_args_error`: a parameter
    /// list is a single product type, never a comma-separated list.
    fn comma_params_error(&self) -> CanonError {
        CanonError::ParseError {
            message: "comma-separated parameters are not allowed: compose inputs into a \
                      product with `*` — write `(A * B) => C`, not `(A, B) => C`. Position \
                      never carries meaning in Canon."
                .to_string(),
            span: self.peek().span,
        }
    }

    /// Parse the arm list of a dispatch, given the opening `(` was just
    /// consumed. Reached from the pipe spelling `value -> ( … )`.
    fn finish_dispatch(&mut self, scrutinee: Expr) -> Result<Expr> {
        let mut arms = Vec::new();
        self.skip_newlines();
        while !self.check(TokenKind::RParen) && !self.is_at_end() {
            // Consume optional `*` separator before each arm (including the first)
            if self.check(TokenKind::Star) {
                self.advance();
                self.skip_newlines();
            }
            if self.check(TokenKind::RParen) || self.is_at_end() {
                break;
            }
            match self.parse_match_arm() {
                Ok(arm) => arms.push(arm),
                Err(err) => {
                    // Recover to the next arm: `synchronize` stops at the
                    // following `*` (arm start), the arm's own `}`, or the
                    // next top-level item. A stray `}` isn't an arm
                    // boundary, so step over it and let the loop find the
                    // next `*` / `)`.
                    self.errors.push(err);
                    self.synchronize();
                    if self.check(TokenKind::RBrace) {
                        self.advance();
                    }
                }
            }
            self.skip_newlines();
        }
        let rparen = self.expect(TokenKind::RParen, "expected `)` to close dispatch")?;
        let start_span = scrutinee.span();
        Ok(Expr::Match {
            scrutinee: Box::new(scrutinee),
            arms,
            span: span_join(start_span, rparen.span),
        })
    }

    fn parse_match_arm(&mut self) -> Result<MatchArm> {
        let start = self.current_span();
        // Each arm is: Pattern => ReturnType { body }, where the pattern
        // is a variant type (`Some<String>`, `True`, `Prefix`) or a
        // literal (`"Add:"`, `123`). Patterns are bare — `* "Add:" => …`,
        // never `* ("Add:") => …` — since parens don't delimit arguments
        // anywhere.
        // A literal token in pattern position makes this a literal arm
        // (equality dispatch on a `String` / `Int` scrutinee). The
        // `param_ty` records the matching primitive type name so every
        // type-shaped consumer of the arm stays well-formed.
        let (param_ty, literals) = match self.peek().kind {
            TokenKind::StringLit | TokenKind::IntLit => {
                let first = self.parse_arm_literal()?;
                let mut literals = vec![first.1];
                // `* "a" + "b" { … }`: several literals share one arm,
                // joined by the union's `+`.
                while self.check(TokenKind::Plus) {
                    self.advance();
                    literals.push(self.parse_arm_literal()?.1);
                }
                (first.0, literals)
            }
            TokenKind::LParen => {
                return Err(CanonError::ParseError {
                    message: "dispatch arm patterns are bare: write `* Pattern => …`, \
                              not `* (Pattern) => …`"
                        .to_string(),
                    span: self.peek().span,
                });
            }
            // Parse the single variant type — may have generics:
            // Err<String>, Ok<Int>, Branch
            _ => (self.parse_type_atom()?, Vec::new()),
        };
        // The arm type is elidable when context supplies it: an arm in
        // return position whose type is the enclosing declaration's
        // return type writes `* Pattern { … }`, and the loader fills
        // the type by propagation (`propagate_elided_arm_types`). The
        // parser records the elision as a sentinel; a sentinel no
        // context resolves is a checker error.
        let return_ty = if self.check(TokenKind::LBrace) {
            elided_return_ty(param_ty.span())
        } else {
            self.expect_decl_arrow("expected `=>` or `{` in dispatch arm")?;
            self.parse_type_expr()?
        };
        let body = self.parse_block()?;
        let end = self.previous_span();
        Ok(MatchArm {
            param_ty,
            literals,
            return_ty,
            body,
            span: span_join(start, end),
        })
    }

    /// One literal of a literal arm's pattern, with the primitive type it
    /// matches (`String` / `Int`).
    fn parse_arm_literal(&mut self) -> Result<(TypeExpr, ArmLiteral)> {
        let tok = self.advance().clone();
        let (name, literal) = match tok.kind {
            TokenKind::StringLit => ("String", ArmLiteral::Str(tok.lexeme.clone())),
            TokenKind::IntLit => {
                let value: i64 = tok.lexeme.parse().map_err(|_| CanonError::ParseError {
                    message: format!("invalid integer literal `{}`", tok.lexeme),
                    span: tok.span,
                })?;
                ("Int", ArmLiteral::Int(value))
            }
            _ => {
                return Err(CanonError::ParseError {
                    message: "expected a literal after `+` in a dispatch arm".to_string(),
                    span: tok.span,
                })
            }
        };
        let ty = TypeExpr::Named {
            name: name.to_string(),
            generics: Vec::new(),
            span: tok.span,
        };
        Ok((ty, literal))
    }

    /// After a syntax error, skip tokens until the parser reaches a
    /// plausible resynchronization anchor — a closing `}` (end of a
    /// block body), a `*` (start of a dispatch arm), or an
    /// `Ident`/`(`/`<` in column 1 (start of a new top-level item) — or
    /// end of input. The anchor is left unconsumed; each recovery loop's
    /// own boundary test decides how to resume from it. The offending
    /// token is always skipped first, so callers can't stall.
    fn synchronize(&mut self) {
        if !self.is_at_end() {
            self.advance();
        }
        while !self.is_at_end() {
            match self.peek().kind {
                TokenKind::RBrace | TokenKind::Star => return,
                TokenKind::Ident | TokenKind::LParen | TokenKind::Lt
                    if self.peek().span.column == 1 =>
                {
                    return;
                }
                _ => {
                    self.advance();
                }
            }
        }
    }

    /// Top-level recovery: discard the rest of a broken definition and
    /// resume at the start of the next top-level item (an
    /// `Ident`/`(`/`<` in column 1) or end of input. Inner anchors
    /// (`}` / `*`) can't begin an item, so step over them and keep
    /// looking — this prevents a nested brace or arm marker from
    /// spawning a spurious second error at the top level.
    fn recover_to_item(&mut self) {
        loop {
            self.synchronize();
            if self.is_at_end() {
                return;
            }
            let tok = self.peek();
            if tok.span.column == 1
                && matches!(
                    tok.kind,
                    TokenKind::Ident | TokenKind::LParen | TokenKind::Lt
                )
            {
                return;
            }
            self.advance();
        }
    }

    fn skip_newlines(&mut self) {
        while self.check(TokenKind::Newline) {
            self.advance();
        }
    }

    fn peek_past_newlines(&self) -> TokenKind {
        let mut i = self.pos;
        while i < self.tokens.len() && self.tokens[i].kind == TokenKind::Newline {
            i += 1;
        }
        if i < self.tokens.len() {
            self.tokens[i].kind
        } else {
            TokenKind::Eof
        }
    }

    fn check(&self, kind: TokenKind) -> bool {
        self.peek().kind == kind
    }

    fn advance(&mut self) -> &Token {
        if !self.is_at_end() {
            self.pos += 1;
        }
        &self.tokens[self.pos - 1]
    }

    fn expect(&mut self, kind: TokenKind, msg: &str) -> Result<Token> {
        if self.check(kind) {
            Ok(self.advance().clone())
        } else {
            let actual = self.peek().clone();
            Err(CanonError::ParseError {
                message: format!("{} (got {})", msg, actual.kind),
                span: actual.span,
            })
        }
    }

    /// The arrow before a declaration's return type. `=>` declares,
    /// `->` executes (the language spec, § The One-Operator Endgame):
    /// every declaration site — function signatures, anonymous
    /// constructors, function *types* (shapes), lambdas, and dispatch
    /// arms — routes through here, and only the fat arrow is legal.
    /// The value-level pipe is the only place `->` appears.
    fn expect_decl_arrow(&mut self, msg: &str) -> Result<Token> {
        if self.check(TokenKind::Arrow) {
            return Err(CanonError::ParseError {
                message: "`->` is the value-level pipe, not a declaration arrow: \
                          declarations use `=>` (write `(A) => B { … }`)"
                    .to_string(),
                span: self.peek().span,
            });
        }
        self.expect(TokenKind::FatArrow, msg)
    }

    /// True at the declaration arrow `=>` — used where the presence of
    /// the arrow decides between a function type and plain type
    /// grouping.
    fn at_decl_arrow(&self) -> bool {
        self.check(TokenKind::FatArrow)
    }

    fn peek(&self) -> &Token {
        &self.tokens[self.pos]
    }

    fn previous_span(&self) -> Span {
        if self.pos == 0 {
            self.tokens[0].span
        } else {
            self.tokens[self.pos - 1].span
        }
    }

    fn current_span(&self) -> Span {
        self.tokens[self.pos].span
    }

    fn is_pascal_case_str(s: &str) -> bool {
        crate::ast::is_type_name(s)
    }

    fn is_at_end(&self) -> bool {
        matches!(self.peek().kind, TokenKind::Eof)
    }

    /// If the next token is `<` and the current identifier is PascalCase,
    /// consume a `<T1, T2, ...>` type-argument list and return it.
    ///
    /// Returns the empty vec when no list is present.
    ///
    /// This is how parameterized type names appear in expression position
    /// (`Map<String, Int>()`, `value -> Inserted<String, Int>(…)`), where
    /// a bare `<` would otherwise be a parse error. `<` is not used as a
    /// binary operator anywhere in expression position, so consuming it
    /// here is unambiguous. The checker decides where the arguments are
    /// meaningful; the parser only carries them.
    fn parse_expr_type_args(&mut self, ident_lexeme: &str) -> Result<Vec<TypeExpr>> {
        if !Self::is_pascal_case_str(ident_lexeme) {
            return Ok(Vec::new());
        }
        if !self.check(TokenKind::Lt) {
            return Ok(Vec::new());
        }
        self.advance();
        let mut type_args = Vec::new();
        if !self.check(TokenKind::Gt) {
            loop {
                type_args.push(self.parse_type_expr()?);
                if self.check(TokenKind::Comma) {
                    self.advance();
                } else {
                    break;
                }
            }
        }
        self.expect(TokenKind::Gt, "expected `>` to close generic argument list")?;
        Ok(type_args)
    }
}

/// Every function called inside `expr`, by its name in the tree.
fn calls(expr: &Expr) -> Vec<String> {
    match expr {
        Expr::MethodCall {
            receiver, method, ..
        } => {
            let mut out = calls(receiver);
            out.push(method.name.clone());
            out
        }
        Expr::Constructor { name, .. } => vec![name.name.clone()],
        _ => Vec::new(),
    }
}

/// Whether `left` applies `name` to names alone, `Int -> rest(String)`: its
/// equation gives the body.
fn is_definition(left: &Expr, name: &str) -> bool {
    let Expr::MethodCall {
        receiver,
        method,
        args,
        ..
    } = left
    else {
        return false;
    };
    let is_name = |e: &Expr| matches!(e, Expr::Ident(_));
    method.name == name
        && is_name(receiver)
        && args.iter().all(|arg| match arg {
            Expr::ProductValue { fields, .. } => fields.iter().all(is_name),
            arg => is_name(arg),
        })
}

/// `items` with `insert = Key * Map * Value => Map` told as the message
/// `Insert = Key * Value` and the command `Insert * Map => Map`, each
/// input read from the message: what the solver reads a law on a view as.
/// `None` when the function gives back none of its inputs, or when it has
/// a body or an equation that is one.
fn as_message(func: &FunctionDef, items: &[Item]) -> Option<Vec<Item>> {
    let written = |item: &Item| match item {
        Item::Function(f) => f
            .sides()
            .is_some_and(|(left, _)| is_definition(left, &func.name.name)),
        Item::TypeDef(_) => false,
    };
    if !func.body.exprs.is_empty() || items.iter().any(written) {
        return None;
    }
    let [Param {
        ty: TypeExpr::Product { fields, span },
        ..
    }] = &func.params[..]
    else {
        return None;
    };
    let built = type_expr_canonical(&func.return_ty);
    let (own, rest): (Vec<_>, Vec<_>) = fields
        .iter()
        .cloned()
        .partition(|f| type_expr_canonical(f) == built);
    let names: Option<Vec<&str>> = rest.iter().map(head).collect();
    let (names, [own]) = (names?, &own[..]) else {
        return None;
    };
    let returned = head(own)?;
    if names.contains(&returned) {
        return None;
    }
    let ident = |name: &str| Ident {
        name: name.to_string(),
        span: func.name.span,
    };
    let message = Expr::Ident(func.name.clone());
    // `Test<T> = (T) => Bool` alone is the message itself.
    let applied = items.iter().find_map(|item| match item {
        Item::TypeDef(td) if names == [td.name.name.as_str()] => {
            matches!(td.body, TypeExpr::Function { .. }).then(|| td.body.clone())
        }
        _ => None,
    });
    let is_function = applied.is_some();
    let body = match (applied, &rest[..]) {
        (Some(body), _) => body,
        (None, [one]) => one.clone(),
        (None, _) => TypeExpr::Product {
            fields: rest.clone(),
            span: *span,
        },
    };
    let text = type_expr_canonical(&body);
    let (carried, generics) = carried(func, &text);
    let named = TypeExpr::Named {
        name: func.name.name.clone(),
        generics,
        span: func.name.span,
    };
    let mut inputs = vec![named, own.clone()];
    inputs.sort_by_key(|i| head(i).map(str::to_string));
    let read = |name: &&str| match rest.len() {
        1 => message.clone(),
        _ => Expr::FieldAccess {
            receiver: Box::new(message.clone()),
            field: ident(name),
            span: func.name.span,
        },
    };
    let reads: HashMap<String, Expr> = names.iter().map(|n| (n.to_string(), read(n))).collect();
    let renamed = names
        .iter()
        .map(|n| (n.to_string(), func.name.name.clone()));
    let renamed: HashMap<_, _> = renamed.collect();
    let command = FunctionDef {
        name: ident(returned),
        params: vec![Param {
            ty: TypeExpr::Product {
                fields: inputs,
                span: *span,
            },
            span: *span,
        }],
        anonymous: true,
        ..func.clone()
    };
    let mut out = Vec::new();
    for mut item in items.iter().cloned() {
        let own = matches!(&item, Item::Function(f) if f.span == func.span);
        if own {
            out.push(Item::TypeDef(TypeDef {
                name: func.name.clone(),
                generic_params: carried.clone(),
                body: body.clone(),
                function: true,
                span: func.span,
            }));
            item = Item::Function(command.clone());
        }
        let says = match &item {
            Item::Function(f) => f
                .sides()
                .is_some_and(|(left, _)| calls(left).contains(&func.name.name)),
            Item::TypeDef(_) => false,
        };
        if own || says {
            if is_function {
                crate::ast::rename_item(&mut item, &renamed);
            } else if let Item::Function(f) = &mut item {
                for expr in &mut f.body.exprs {
                    crate::ast::replace_in(expr, &reads, &HashSet::new());
                }
            }
        }
        out.push(item);
    }
    Some(out)
}

/// The name `ty` is read by: `List` for a `List<T>`.
fn head(ty: &TypeExpr) -> Option<&str> {
    match ty {
        TypeExpr::Named { name, .. } => Some(name),
        _ => None,
    }
}

/// The type parameters of `func` that `text` names, declared and applied.
fn carried(func: &FunctionDef, text: &str) -> (Vec<GenericParam>, Vec<TypeExpr>) {
    let named = |g: &&GenericParam| {
        text.split(|c: char| !c.is_alphanumeric())
            .any(|word| word == g.name.name)
    };
    let carried: Vec<GenericParam> = func
        .generic_params
        .iter()
        .filter(named)
        .map(|g| GenericParam {
            bound: None,
            ..g.clone()
        })
        .collect();
    let applied = carried
        .iter()
        .map(|g| TypeExpr::Named {
            name: g.name.name.clone(),
            generics: Vec::new(),
            span: g.span,
        })
        .collect();
    (carried, applied)
}

/// `ty` with the type it constructs replaced by `own`, its `Result`,
/// `Option` or `Future` kept.
fn rebuilt(ty: &TypeExpr, own: &TypeExpr) -> TypeExpr {
    match ty {
        TypeExpr::Named {
            name,
            generics,
            span,
        } if matches!(name.as_str(), "Result" | "Option" | "Future") && !generics.is_empty() => {
            let mut generics = generics.clone();
            generics[0] = rebuilt(&generics[0], own);
            TypeExpr::Named {
                name: name.clone(),
                generics,
                span: *span,
            }
        }
        _ => own.clone(),
    }
}

fn span_join(a: Span, b: Span) -> Span {
    Span::new(a.start.min(b.start), a.end.max(b.end), a.line, a.column).with_file(a.file)
}

/// Accumulator used while parsing a JSON literal: collects pre-encoded
/// JSON text fragments into a flat list of `JsonLitPart`s, merging
/// consecutive static text so the final `parts` always alternates
/// `Static` ↔ `Interp` (starting and ending with `Static` when not
/// empty). See `Expr::JsonLit`.
struct JsonPartBuilder {
    parts: Vec<JsonLitPart>,
    current: String,
}

impl JsonPartBuilder {
    fn new() -> Self {
        Self {
            parts: Vec::new(),
            current: String::new(),
        }
    }

    fn push_text(&mut self, s: &str) {
        self.current.push_str(s);
    }

    fn push_char(&mut self, c: char) {
        self.current.push(c);
    }

    fn push_interp(&mut self, expr: Expr) {
        if !self.current.is_empty() {
            self.parts
                .push(JsonLitPart::Static(std::mem::take(&mut self.current)));
        }
        self.parts.push(JsonLitPart::Interp(Box::new(expr)));
    }

    fn finish(mut self) -> Vec<JsonLitPart> {
        if !self.current.is_empty() {
            self.parts.push(JsonLitPart::Static(self.current));
        }
        self.parts
    }
}

/// Re-encode a Canon string value (already unescaped by the scanner) as a
/// JSON string literal, including the surrounding double-quote characters.
/// Append a static HTML fragment, merging into a preceding `Static`
/// part so all-constant literals collapse to a single part (which is
/// what triggers the codegen's zero-cost fast path). Empty fragments
/// (e.g. two adjacent interpolation holes) are dropped.
fn push_html_static(parts: &mut Vec<HtmlLitPart>, s: &str) {
    if s.is_empty() {
        return;
    }
    if let Some(HtmlLitPart::Static(last)) = parts.last_mut() {
        last.push_str(s);
    } else {
        parts.push(HtmlLitPart::Static(s.to_string()));
    }
}

/// Append a static fragment to a backtick format string, merging into a
/// preceding `Static` part (the format-string analogue of
/// `push_html_static`). Empty fragments are dropped.
fn push_fmt_static(parts: &mut Vec<FormatLitPart>, s: &str) {
    if s.is_empty() {
        return;
    }
    if let Some(FormatLitPart::Static(last)) = parts.last_mut() {
        last.push_str(s);
    } else {
        parts.push(FormatLitPart::Static(s.to_string()));
    }
}

/// HTML-escape a string for element text content — the parse-time
/// equivalent of the stdlib's `text()` (`packages/canon/src/web/
/// html.can`), applied when a string-literal interpolation is folded
/// statically.
fn html_encode_text(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '"' => out.push_str("&quot;"),
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
    out
}

fn json_encode_string(s: &str) -> String {
    let mut out = String::from('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
