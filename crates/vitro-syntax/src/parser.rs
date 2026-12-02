use crate::ast::*;
use crate::lexer::SyntaxError;
use crate::span::Span;
use crate::token::{Token, TokenKind};

pub struct Parser {
    tokens: Vec<Token>,
    comments: Vec<Comment>,
    pos: usize,
    errors: Vec<SyntaxError>,
}

impl Parser {
    pub fn new(tokens: Vec<Token>) -> Self {
        Self::new_with_comments(tokens, Vec::new())
    }

    pub fn new_with_comments(tokens: Vec<Token>, comments: Vec<Comment>) -> Self {
        Self {
            tokens,
            comments,
            pos: 0,
            errors: Vec::new(),
        }
    }

    pub fn parse_module(mut self) -> Result<Module, Vec<SyntaxError>> {
        let start_span = self.peek().span;
        let path = if self.eat(&TokenKind::KwModule) {
            self.parse_path_segments()
        } else {
            self.error_here(
                "expected `module` declaration at top of file",
                Some("Start the file with `module <name>` (for example `module app::main`)."),
            );
            Vec::new()
        };

        let mut items = Vec::new();
        while !self.at_eof() {
            match &self.peek().kind {
                TokenKind::KwImport => {
                    if let Some(imp) = self.parse_import() {
                        items.push(Item::Import(imp));
                    } else {
                        self.recover_to_item();
                    }
                }
                TokenKind::KwPub => {
                    let pub_span = self.advance().span;
                    match &self.peek().kind {
                        TokenKind::KwCapability => {
                            if let Some(cap) = self.parse_capability(true, Some(pub_span)) {
                                items.push(Item::Capability(cap));
                            } else {
                                self.recover_to_item();
                            }
                        }
                        TokenKind::KwType => {
                            if let Some(ty) = self.parse_type_alias(true, Some(pub_span)) {
                                items.push(Item::TypeAlias(ty));
                            } else {
                                self.recover_to_item();
                            }
                        }
                        TokenKind::KwStruct => {
                            if let Some(st) = self.parse_struct(true, Some(pub_span)) {
                                items.push(Item::Struct(st));
                            } else {
                                self.recover_to_item();
                            }
                        }
                        TokenKind::KwEnum => {
                            if let Some(en) = self.parse_enum(true, Some(pub_span)) {
                                items.push(Item::Enum(en));
                            } else {
                                self.recover_to_item();
                            }
                        }
                        TokenKind::KwTrait => {
                            if let Some(tr) = self.parse_trait(true, Some(pub_span)) {
                                items.push(Item::Trait(tr));
                            } else {
                                self.recover_to_item();
                            }
                        }
                        TokenKind::KwAsync => {
                            let _ = self.advance(); // async
                            if self.check(&TokenKind::KwFn) {
                                if let Some(func) =
                                    self.parse_fn_inner(true, true, false, Some(pub_span))
                                {
                                    items.push(Item::Function(func));
                                } else {
                                    self.recover_to_item();
                                }
                            } else {
                                let msg = format!(
                                    "expected `fn` after `pub async`, found {}",
                                    self.peek().kind.describe()
                                );
                                self.error_here(msg, None);
                                self.recover_to_item();
                            }
                        }
                        TokenKind::KwFn => {
                            if let Some(func) = self.parse_fn(true, Some(pub_span)) {
                                items.push(Item::Function(func));
                            } else {
                                self.recover_to_item();
                            }
                        }
                        other => {
                            let msg = format!(
                                "expected `capability`, `type`, `struct`, `enum`, `trait`, `async fn`, or `fn` after `pub`, found {}",
                                other.describe()
                            );
                            self.error_here(msg, None);
                            self.recover_to_item();
                        }
                    }
                }
                TokenKind::KwCapability => {
                    if let Some(cap) = self.parse_capability(false, None) {
                        items.push(Item::Capability(cap));
                    } else {
                        self.recover_to_item();
                    }
                }
                TokenKind::KwType => {
                    if let Some(ty) = self.parse_type_alias(false, None) {
                        items.push(Item::TypeAlias(ty));
                    } else {
                        self.recover_to_item();
                    }
                }
                TokenKind::KwStruct => {
                    if let Some(st) = self.parse_struct(false, None) {
                        items.push(Item::Struct(st));
                    } else {
                        self.recover_to_item();
                    }
                }
                TokenKind::KwEnum => {
                    if let Some(en) = self.parse_enum(false, None) {
                        items.push(Item::Enum(en));
                    } else {
                        self.recover_to_item();
                    }
                }
                TokenKind::KwTrait => {
                    if let Some(tr) = self.parse_trait(false, None) {
                        items.push(Item::Trait(tr));
                    } else {
                        self.recover_to_item();
                    }
                }
                TokenKind::KwImpl => {
                    if let Some(im) = self.parse_impl() {
                        items.push(Item::Impl(im));
                    } else {
                        self.recover_to_item();
                    }
                }
                TokenKind::KwAsync => {
                    let async_span = self.advance().span;
                    if self.check(&TokenKind::KwFn) {
                        if let Some(func) =
                            self.parse_fn_inner(false, true, false, Some(async_span))
                        {
                            items.push(Item::Function(func));
                        } else {
                            self.recover_to_item();
                        }
                    } else {
                        let msg = format!(
                            "expected `fn` after `async`, found {}",
                            self.peek().kind.describe()
                        );
                        self.error_here(msg, None);
                        self.recover_to_item();
                    }
                }
                TokenKind::KwFn => {
                    if let Some(func) = self.parse_fn(false, None) {
                        items.push(Item::Function(func));
                    } else {
                        self.recover_to_item();
                    }
                }
                TokenKind::KwTest => {
                    if let Some(test) = self.parse_test() {
                        items.push(Item::Test(test));
                    } else {
                        self.recover_to_item();
                    }
                }
                TokenKind::KwMock => {
                    if let Some(mock) = self.parse_mock() {
                        items.push(Item::Mock(mock));
                    } else {
                        self.recover_to_item();
                    }
                }
                other => {
                    let msg = format!("unexpected token {} at top level", other.describe());
                    self.error_here(
                        msg,
                        Some("Top-level items must start with `import`, `pub`, `capability`, `type`, `struct`, `enum`, `trait`, `impl`, `async fn`, `fn`, `test`, or `mock`."),
                    );
                    self.advance();
                    self.recover_to_item();
                }
            }
        }

        if self.errors.is_empty() {
            let end_span = items.last().map(Item::span).unwrap_or(start_span);
            Ok(Module {
                path,
                items,
                comments: self.comments,
                span: start_span.merge(end_span),
            })
        } else {
            Err(self.errors)
        }
    }

    fn peek(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().expect("tokens must end with Eof"))
    }

    fn peek_n(&self, offset: usize) -> &Token {
        self.tokens
            .get(self.pos + offset)
            .unwrap_or_else(|| self.tokens.last().expect("tokens must end with Eof"))
    }

    fn at_eof(&self) -> bool {
        matches!(self.peek().kind, TokenKind::Eof)
    }

    fn advance(&mut self) -> Token {
        let tok = self.peek().clone();
        if !self.at_eof() {
            self.pos += 1;
        }
        tok
    }

    fn check(&self, kind: &TokenKind) -> bool {
        std::mem::discriminant(&self.peek().kind) == std::mem::discriminant(kind)
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.check(kind) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: &TokenKind) -> Option<Token> {
        if self.check(kind) {
            Some(self.advance())
        } else {
            let found = self.peek().kind.describe();
            self.error_here(
                format!("expected {}, found {}", kind.describe(), found),
                None,
            );
            None
        }
    }

    fn expect_ident(&mut self) -> Option<(String, Span)> {
        match &self.peek().kind {
            TokenKind::Ident(_) => {
                let tok = self.advance();
                if let TokenKind::Ident(name) = tok.kind {
                    Some((name, tok.span))
                } else {
                    unreachable!()
                }
            }
            other => {
                let found = other.describe();
                self.error_here(format!("expected identifier, found {found}"), None);
                None
            }
        }
    }

    fn error_here(&mut self, message: impl Into<String>, hint: Option<&str>) {
        self.errors.push(SyntaxError {
            message: message.into(),
            span: self.peek().span,
            hint: hint.map(str::to_string),
        });
    }

    fn recover_to_item(&mut self) {
        while !self.at_eof() {
            match self.peek().kind {
                TokenKind::KwImport
                | TokenKind::KwPub
                | TokenKind::KwCapability
                | TokenKind::KwType
                | TokenKind::KwStruct
                | TokenKind::KwEnum
                | TokenKind::KwTrait
                | TokenKind::KwImpl
                | TokenKind::KwAsync
                | TokenKind::KwFn
                | TokenKind::KwTest
                | TokenKind::KwMock => break,
                _ => {
                    self.advance();
                }
            }
        }
    }

    fn expect_module_segment(&mut self) -> Option<(String, Span)> {
        match &self.peek().kind {
            TokenKind::Ident(_) => self.expect_ident(),
            TokenKind::KwTest => {
                let tok = self.advance();
                Some(("test".to_string(), tok.span))
            }
            _ => self.expect_ident(),
        }
    }

    fn parse_path_segments(&mut self) -> Vec<String> {
        let mut segments = Vec::new();
        if let Some((first, _)) = self.expect_module_segment() {
            segments.push(first);
        } else {
            return segments;
        }
        while self.eat(&TokenKind::ColonColon) {
            if let Some((seg, _)) = self.expect_module_segment() {
                segments.push(seg);
            } else {
                break;
            }
        }
        segments
    }

    fn parse_import(&mut self) -> Option<ImportDecl> {
        let start = self.advance().span; // import
        let (first, first_span) = self.expect_module_segment()?;
        let mut path = vec![first];
        let mut end = first_span;
        let mut items = ImportItems::Module;

        while self.eat(&TokenKind::ColonColon) {
            if self.eat(&TokenKind::Star) {
                end = self.tokens[self.pos.saturating_sub(1)].span;
                items = ImportItems::All;
                break;
            }
            if self.eat(&TokenKind::LBrace) {
                let mut names = Vec::new();
                while !self.check(&TokenKind::RBrace) && !self.at_eof() {
                    let (name, _) = self.expect_ident()?;
                    names.push(name);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                end = self.expect(&TokenKind::RBrace)?.span;
                items = ImportItems::Named(names);
                break;
            }
            let (seg, seg_span) = self.expect_module_segment()?;
            path.push(seg);
            end = seg_span;
        }

        if self.eat(&TokenKind::Semi) {
            end = self.tokens[self.pos.saturating_sub(1)].span;
        }

        Some(ImportDecl {
            path,
            items,
            span: start.merge(end),
        })
    }

    fn parse_fn_type_params(&mut self) -> Option<(Vec<String>, Vec<TypeBound>)> {
        let mut params = Vec::new();
        let mut bounds = Vec::new();
        if !self.eat(&TokenKind::Lt) {
            return Some((params, bounds));
        }
        while !self.check(&TokenKind::Gt) && !self.at_eof() {
            let (name, p_span) = self.expect_ident()?;
            params.push(name.clone());
            if self.eat(&TokenKind::Colon) {
                let mut traits = Vec::new();
                let mut b_end;
                loop {
                    let (first, first_span) = self.expect_ident()?;
                    let mut segs = vec![first];
                    let mut t_end = first_span;
                    while self.eat(&TokenKind::ColonColon) {
                        let (seg, seg_span) = self.expect_ident()?;
                        segs.push(seg);
                        t_end = seg_span;
                    }
                    b_end = t_end;
                    traits.push(segs);
                    if !self.eat(&TokenKind::Plus) {
                        break;
                    }
                }
                bounds.push(TypeBound {
                    param: name,
                    traits,
                    span: p_span.merge(b_end),
                });
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::Gt)?;
        Some((params, bounds))
    }

    fn parse_type_params(&mut self) -> Option<Vec<String>> {
        let mut params = Vec::new();
        if !self.eat(&TokenKind::Lt) {
            return Some(params);
        }
        while !self.check(&TokenKind::Gt) && !self.at_eof() {
            let (name, _) = self.expect_ident()?;
            params.push(name);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::Gt)?;
        Some(params)
    }

    fn parse_capability(&mut self, is_pub: bool, pub_span: Option<Span>) -> Option<CapabilityDecl> {
        let kw_span = self.advance().span; // capability
        let start = pub_span.unwrap_or(kw_span);
        let (name, _) = self.expect_ident()?;
        self.expect(&TokenKind::LBrace)?;
        let mut methods = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.at_eof() {
            if !self.check(&TokenKind::KwFn) {
                self.error_here(
                    format!(
                        "expected `fn` inside capability `{name}`, found {}",
                        self.peek().kind.describe()
                    ),
                    None,
                );
                self.advance();
                continue;
            }
            let fn_start = self.advance().span;
            let (m_name, _) = self.expect_ident()?;
            let params = self.parse_param_list()?;
            let return_type = if self.eat(&TokenKind::Arrow) {
                Some(self.parse_type_expr()?)
            } else {
                None
            };
            let effects = if self.check(&TokenKind::KwEffects) {
                self.parse_effects_clause()?
            } else {
                Vec::new()
            };
            self.eat(&TokenKind::Semi);
            let fn_end = self.tokens[self.pos.saturating_sub(1)].span;
            methods.push(CapMethod {
                name: m_name,
                params,
                return_type,
                effects,
                span: fn_start.merge(fn_end),
            });
        }
        let end = self.expect(&TokenKind::RBrace)?.span;
        Some(CapabilityDecl {
            is_pub,
            name,
            methods,
            span: start.merge(end),
        })
    }

    fn parse_type_alias(&mut self, is_pub: bool, pub_span: Option<Span>) -> Option<TypeAliasDecl> {
        let kw_span = self.advance().span; // type
        let start = pub_span.unwrap_or(kw_span);
        let (name, _) = self.expect_ident()?;
        let type_params = self.parse_type_params()?;
        self.expect(&TokenKind::Eq)?;
        let base = self.parse_type_expr()?;
        let mut end = base.span();
        let constraint = if self.eat(&TokenKind::LParen) {
            let expr = self.parse_expr(true)?;
            let close = self.expect(&TokenKind::RParen)?.span;
            end = close;
            Some(expr)
        } else {
            None
        };
        if self.eat(&TokenKind::Semi) {
            end = self.tokens[self.pos.saturating_sub(1)].span;
        }
        Some(TypeAliasDecl {
            is_pub,
            name,
            type_params,
            base,
            constraint,
            span: start.merge(end),
        })
    }

    fn parse_struct(&mut self, is_pub: bool, pub_span: Option<Span>) -> Option<StructDecl> {
        let kw_span = self.advance().span; // struct
        let start = pub_span.unwrap_or(kw_span);
        let (name, _) = self.expect_ident()?;
        let type_params = self.parse_type_params()?;
        let fields = self.parse_field_block()?;
        let end = self.tokens[self.pos.saturating_sub(1)].span;
        Some(StructDecl {
            is_pub,
            name,
            type_params,
            fields,
            span: start.merge(end),
        })
    }

    fn parse_field_block(&mut self) -> Option<Vec<FieldDecl>> {
        self.expect(&TokenKind::LBrace)?;
        let mut fields = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.at_eof() {
            let (name, f_start) = self.expect_ident()?;
            self.expect(&TokenKind::Colon)?;
            let ty = self.parse_type_expr()?;
            let f_end = ty.span();
            fields.push(FieldDecl {
                name,
                ty,
                span: f_start.merge(f_end),
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RBrace)?;
        Some(fields)
    }

    fn parse_enum(&mut self, is_pub: bool, pub_span: Option<Span>) -> Option<EnumDecl> {
        let kw_span = self.advance().span; // enum
        let start = pub_span.unwrap_or(kw_span);
        let (name, _) = self.expect_ident()?;
        let type_params = self.parse_type_params()?;
        self.expect(&TokenKind::LBrace)?;
        let mut variants = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.at_eof() {
            let (v_name, v_start) = self.expect_ident()?;
            let (kind, v_end) = if self.eat(&TokenKind::LParen) {
                let mut tuple_types = Vec::new();
                while !self.check(&TokenKind::RParen) && !self.at_eof() {
                    tuple_types.push(self.parse_type_expr()?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                let close = self.expect(&TokenKind::RParen)?.span;
                (VariantKind::Tuple(tuple_types), close)
            } else if self.check(&TokenKind::LBrace) {
                let fields = self.parse_field_block()?;
                let close = self.tokens[self.pos.saturating_sub(1)].span;
                (VariantKind::Struct(fields), close)
            } else {
                (VariantKind::Unit, v_start)
            };
            variants.push(VariantDecl {
                name: v_name,
                kind,
                span: v_start.merge(v_end),
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        let end = self.expect(&TokenKind::RBrace)?.span;
        Some(EnumDecl {
            is_pub,
            name,
            type_params,
            variants,
            span: start.merge(end),
        })
    }

    fn parse_trait(&mut self, is_pub: bool, pub_span: Option<Span>) -> Option<TraitDecl> {
        let kw_span = self.advance().span; // trait
        let start = pub_span.unwrap_or(kw_span);
        let (name, _) = self.expect_ident()?;
        self.expect(&TokenKind::LBrace)?;
        let mut assoc_types = Vec::new();
        let mut methods = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.at_eof() {
            if self.check(&TokenKind::KwType) {
                let ty_span = self.advance().span; // type
                let (assoc_name, name_span) = self.expect_ident()?;
                self.eat(&TokenKind::Semi);
                let end_span = self.tokens[self.pos.saturating_sub(1)].span;
                assoc_types.push(AssocTypeDecl {
                    name: assoc_name,
                    span: ty_span.merge(end_span.merge(name_span)),
                });
                continue;
            }
            let mut m_start = None;
            let is_async = if self.check(&TokenKind::KwAsync) {
                m_start = Some(self.advance().span);
                true
            } else {
                false
            };
            if !self.check(&TokenKind::KwFn) {
                self.error_here(
                    format!(
                        "expected `type` or `fn` inside trait `{name}`, found {}",
                        self.peek().kind.describe()
                    ),
                    None,
                );
                self.advance();
                continue;
            }
            let fn_span = self.advance().span;
            let fn_start = m_start.unwrap_or(fn_span);
            let (m_name, _) = self.expect_ident()?;
            let (has_self, params) = self.parse_param_list_with_self(true)?;
            let return_type = if self.eat(&TokenKind::Arrow) {
                Some(self.parse_type_expr()?)
            } else {
                None
            };
            let effects = if self.check(&TokenKind::KwEffects) {
                self.parse_effects_clause()?
            } else {
                Vec::new()
            };
            let default_body = if self.check(&TokenKind::LBrace) {
                Some(self.parse_block()?)
            } else {
                self.eat(&TokenKind::Semi);
                None
            };
            let fn_end = self.tokens[self.pos.saturating_sub(1)].span;
            methods.push(TraitMethod {
                is_async,
                name: m_name,
                has_self,
                params,
                return_type,
                effects,
                default_body,
                span: fn_start.merge(fn_end),
            });
        }
        let end = self.expect(&TokenKind::RBrace)?.span;
        Some(TraitDecl {
            is_pub,
            name,
            assoc_types,
            methods,
            span: start.merge(end),
        })
    }

    fn parse_impl(&mut self) -> Option<ImplDecl> {
        let start = self.advance().span; // impl
        let first_ty = self.parse_type_expr()?;
        let (trait_name, target_type) = if self.eat(&TokenKind::KwFor) {
            let trait_path = match first_ty {
                TypeExpr::Named { name, args, span } => {
                    if !args.is_empty() {
                        self.errors.push(SyntaxError {
                            message: "generic trait arguments in `impl` headers are not supported"
                                .to_string(),
                            span,
                            hint: Some("Write `impl Trait for Type` without type arguments on the trait.".into()),
                        });
                        return None;
                    }
                    name.split("::").map(str::to_string).collect()
                }
                TypeExpr::Fn { span, .. } | TypeExpr::DynTrait { span, .. } => {
                    self.errors.push(SyntaxError {
                        message: "expected trait name before `for` in `impl`".to_string(),
                        span,
                        hint: None,
                    });
                    return None;
                }
            };
            let target = self.parse_type_expr()?;
            (Some(trait_path), target)
        } else {
            (None, first_ty)
        };

        self.expect(&TokenKind::LBrace)?;
        let mut assoc_types = Vec::new();
        let mut methods = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.at_eof() {
            if self.check(&TokenKind::KwType) {
                let ty_span = self.advance().span; // type
                let (assoc_name, _) = self.expect_ident()?;
                self.expect(&TokenKind::Eq)?;
                let ty = self.parse_type_expr()?;
                self.eat(&TokenKind::Semi);
                let end_span = self.tokens[self.pos.saturating_sub(1)].span;
                assoc_types.push(AssocTypeBinding {
                    name: assoc_name,
                    ty,
                    span: ty_span.merge(end_span),
                });
                continue;
            }
            let mut start_span: Option<Span> = None;
            let is_pub = if self.check(&TokenKind::KwPub) {
                start_span = Some(self.advance().span);
                true
            } else {
                false
            };
            let is_async = if self.check(&TokenKind::KwAsync) {
                let s = self.advance().span;
                if start_span.is_none() {
                    start_span = Some(s);
                }
                true
            } else {
                false
            };
            if !self.check(&TokenKind::KwFn) {
                self.error_here(
                    format!(
                        "expected `type` or `fn` inside `impl` block, found {}",
                        self.peek().kind.describe()
                    ),
                    None,
                );
                self.advance();
                continue;
            }
            methods.push(self.parse_fn_inner(is_pub, is_async, true, start_span)?);
        }
        let end = self.expect(&TokenKind::RBrace)?.span;
        Some(ImplDecl {
            trait_name,
            target_type,
            assoc_types,
            methods,
            span: start.merge(end),
        })
    }

    fn parse_fn(&mut self, is_pub: bool, pub_span: Option<Span>) -> Option<FnDecl> {
        self.parse_fn_inner(is_pub, false, false, pub_span)
    }

    fn parse_fn_inner(
        &mut self,
        is_pub: bool,
        is_async: bool,
        allow_self: bool,
        leading_span: Option<Span>,
    ) -> Option<FnDecl> {
        let kw_span = self.advance().span; // fn
        let start = leading_span.unwrap_or(kw_span);
        let (name, _) = self.expect_ident()?;
        let (type_params, type_bounds) = self.parse_fn_type_params()?;
        let (has_self, params) = self.parse_param_list_with_self(allow_self)?;
        let return_type = if self.eat(&TokenKind::Arrow) {
            Some(self.parse_type_expr()?)
        } else {
            None
        };
        let effects = if self.check(&TokenKind::KwEffects) {
            self.parse_effects_clause()?
        } else {
            Vec::new()
        };
        let mut requires = Vec::new();
        let mut ensures = Vec::new();
        loop {
            if self.eat(&TokenKind::KwRequires) {
                requires.push(self.parse_expr(false)?);
            } else if self.eat(&TokenKind::KwEnsures) {
                ensures.push(self.parse_expr(false)?);
            } else {
                break;
            }
        }
        let body = self.parse_block()?;
        let end = body.span;
        Some(FnDecl {
            is_pub,
            is_async,
            has_self,
            name,
            type_params,
            type_bounds,
            params,
            return_type,
            effects,
            requires,
            ensures,
            body,
            span: start.merge(end),
        })
    }

    fn parse_test(&mut self) -> Option<TestDecl> {
        let start = self.advance().span; // test
        let name = match &self.peek().kind {
            TokenKind::StringLit(_) => {
                if let TokenKind::StringLit(s) = self.advance().kind {
                    s
                } else {
                    unreachable!()
                }
            }
            other => {
                let found = other.describe();
                self.error_here(
                    format!("expected test name string literal, found {found}"),
                    None,
                );
                return None;
            }
        };
        let body = self.parse_block()?;
        let end = body.span;
        Some(TestDecl {
            name,
            body,
            span: start.merge(end),
        })
    }

    fn parse_mock(&mut self) -> Option<MockDecl> {
        let start = self.advance().span; // mock
        let (capability, _) = self.expect_ident()?;
        self.expect(&TokenKind::LBrace)?;
        let mut methods = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.at_eof() {
            let mut lead_span = None;
            let is_async = if self.check(&TokenKind::KwAsync) {
                lead_span = Some(self.advance().span);
                true
            } else {
                false
            };
            if !self.check(&TokenKind::KwFn) {
                self.error_here(
                    format!(
                        "expected `fn` inside `mock {capability}`, found {}",
                        self.peek().kind.describe()
                    ),
                    None,
                );
                self.advance();
                continue;
            }
            methods.push(self.parse_fn_inner(false, is_async, false, lead_span)?);
        }
        let end = self.expect(&TokenKind::RBrace)?.span;
        Some(MockDecl {
            capability,
            methods,
            span: start.merge(end),
        })
    }

    fn parse_param_list(&mut self) -> Option<Vec<Param>> {
        let (_, params) = self.parse_param_list_with_self(false)?;
        Some(params)
    }

    fn parse_param_list_with_self(&mut self, allow_self: bool) -> Option<(bool, Vec<Param>)> {
        self.expect(&TokenKind::LParen)?;
        let mut has_self = false;
        let mut params = Vec::new();
        if allow_self && matches!(&self.peek().kind, TokenKind::Ident(s) if s == "self") {
            let self_tok = self.advance();
            has_self = true;
            if self.eat(&TokenKind::Colon) {
                let _ = self.parse_type_expr()?;
            }
            if !self.eat(&TokenKind::Comma) {
                self.expect(&TokenKind::RParen)?;
                return Some((has_self, params));
            }
            let _ = self_tok;
        }
        while !self.check(&TokenKind::RParen) && !self.at_eof() {
            let (name, p_start) = self.expect_ident()?;
            self.expect(&TokenKind::Colon)?;
            let ty = self.parse_type_expr()?;
            let p_end = ty.span();
            params.push(Param {
                name,
                ty,
                span: p_start.merge(p_end),
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen)?;
        Some((has_self, params))
    }

    fn expect_effect_segment(&mut self) -> Option<(String, Span)> {
        match &self.peek().kind {
            TokenKind::Ident(_) => self.expect_ident(),
            TokenKind::KwAsync => {
                let tok = self.advance();
                Some(("async".to_string(), tok.span))
            }
            TokenKind::KwAwait => {
                let tok = self.advance();
                Some(("await".to_string(), tok.span))
            }
            TokenKind::KwTest => {
                let tok = self.advance();
                Some(("test".to_string(), tok.span))
            }
            TokenKind::KwType => {
                let tok = self.advance();
                Some(("type".to_string(), tok.span))
            }
            _ => self.expect_ident(),
        }
    }

    fn parse_effects_clause(&mut self) -> Option<Vec<EffectRef>> {
        self.expect(&TokenKind::KwEffects)?;
        self.expect(&TokenKind::LBracket)?;
        let mut effects = Vec::new();
        while !self.check(&TokenKind::RBracket) && !self.at_eof() {
            let (first, start) = self.expect_effect_segment()?;
            let mut segments = vec![first];
            let mut end = start;
            while self.eat(&TokenKind::Dot) {
                let (seg, seg_span) = self.expect_effect_segment()?;
                segments.push(seg);
                end = seg_span;
            }
            effects.push(EffectRef {
                segments,
                span: start.merge(end),
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RBracket)?;
        Some(effects)
    }

    fn parse_type_expr(&mut self) -> Option<TypeExpr> {
        if self.check(&TokenKind::KwDyn) {
            let start = self.advance().span;
            let (first, first_span) = self.expect_ident()?;
            let mut path = vec![first];
            let mut end = first_span;
            while self.eat(&TokenKind::ColonColon) {
                let (seg, seg_span) = self.expect_ident()?;
                path.push(seg);
                end = seg_span;
            }
            return Some(TypeExpr::DynTrait {
                path,
                span: start.merge(end),
            });
        }
        if matches!(&self.peek().kind, TokenKind::Ident(s) if s == "Fn")
            && matches!(self.peek_n(1).kind, TokenKind::LParen)
        {
            let start = self.advance().span; // Fn
            self.advance(); // (
            let mut params = Vec::new();
            while !self.check(&TokenKind::RParen) && !self.at_eof() {
                params.push(self.parse_type_expr()?);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            let close_span = self.expect(&TokenKind::RParen)?.span;
            let (return_type, end) = if self.eat(&TokenKind::Arrow) {
                let ret = self.parse_type_expr()?;
                let ret_span = ret.span();
                (ret, ret_span)
            } else {
                (
                    TypeExpr::Named {
                        name: "Unit".to_string(),
                        args: Vec::new(),
                        span: close_span,
                    },
                    close_span,
                )
            };
            return Some(TypeExpr::Fn {
                params,
                return_type: Box::new(return_type),
                span: start.merge(end),
            });
        }

        let (first, start) = self.expect_ident()?;
        let mut name = first;
        let mut end = start;
        while self.eat(&TokenKind::ColonColon) {
            let (seg, seg_span) = self.expect_ident()?;
            name.push_str("::");
            name.push_str(&seg);
            end = seg_span;
        }
        let mut args = Vec::new();
        if self.eat(&TokenKind::Lt) {
            while !self.check(&TokenKind::Gt) && !self.at_eof() {
                args.push(self.parse_type_expr()?);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            end = self.expect(&TokenKind::Gt)?.span;
        }
        Some(TypeExpr::Named {
            name,
            args,
            span: start.merge(end),
        })
    }

    fn parse_block(&mut self) -> Option<Block> {
        let start = self.expect(&TokenKind::LBrace)?.span;
        let mut stmts = Vec::new();
        let mut tail = None;

        while !self.check(&TokenKind::RBrace) && !self.at_eof() {
            if self.check(&TokenKind::KwLet) {
                let let_span = self.advance().span;
                let mutable = self.eat(&TokenKind::KwMut);
                let (name, _) = self.expect_ident()?;
                let ty = if self.eat(&TokenKind::Colon) {
                    Some(self.parse_type_expr()?)
                } else {
                    None
                };
                self.expect(&TokenKind::Eq)?;
                let value = self.parse_expr(true)?;
                let mut end = value.span;
                if self.eat(&TokenKind::Semi) {
                    end = self.tokens[self.pos.saturating_sub(1)].span;
                }
                stmts.push(Stmt::Let {
                    mutable,
                    name,
                    ty,
                    value,
                    span: let_span.merge(end),
                });
                continue;
            }

            if self.check(&TokenKind::KwReturn) {
                let ret_tok = self.advance();
                let value = if self.check(&TokenKind::Semi)
                    || self.check(&TokenKind::RBrace)
                    || self.peek().span.line > ret_tok.span.line
                {
                    None
                } else {
                    Some(self.parse_expr(true)?)
                };
                let mut end = value.as_ref().map(|e| e.span).unwrap_or(ret_tok.span);
                if self.eat(&TokenKind::Semi) {
                    end = self.tokens[self.pos.saturating_sub(1)].span;
                }
                stmts.push(Stmt::Return {
                    value,
                    span: ret_tok.span.merge(end),
                });
                continue;
            }

            if self.check(&TokenKind::KwMock) {
                let m = self.parse_mock()?;
                stmts.push(Stmt::Mock(m));
                continue;
            }

            // Assignment: `ident = expr`
            if matches!(self.peek().kind, TokenKind::Ident(_))
                && matches!(self.peek_n(1).kind, TokenKind::Eq)
            {
                let (target, t_span) = self.expect_ident()?;
                self.advance(); // `=`
                let value = self.parse_expr(true)?;
                let mut end = value.span;
                if self.eat(&TokenKind::Semi) {
                    end = self.tokens[self.pos.saturating_sub(1)].span;
                }
                stmts.push(Stmt::Assign {
                    target,
                    value,
                    span: t_span.merge(end),
                });
                continue;
            }

            let expr = self.parse_expr(true)?;
            let has_semi = self.eat(&TokenKind::Semi);
            let end = if has_semi {
                self.tokens[self.pos.saturating_sub(1)].span
            } else {
                expr.span
            };

            if !has_semi && self.check(&TokenKind::RBrace) {
                tail = Some(Box::new(expr));
                break;
            }

            stmts.push(Stmt::Expr {
                span: expr.span.merge(end),
                expr,
                has_semi,
            });
        }

        let end = self.expect(&TokenKind::RBrace)?.span;
        Some(Block {
            stmts,
            tail,
            span: start.merge(end),
        })
    }

    fn parse_expr(&mut self, allow_struct_lit: bool) -> Option<Expr> {
        self.parse_closure_or_range(allow_struct_lit)
    }

    fn parse_closure_or_range(&mut self, allow_struct_lit: bool) -> Option<Expr> {
        if self.check(&TokenKind::OrOr) {
            let start = self.advance().span;
            let body = self.parse_expr(allow_struct_lit)?;
            let span = start.merge(body.span);
            return Some(Expr {
                kind: ExprKind::Closure {
                    params: Vec::new(),
                    body: Box::new(body),
                },
                span,
            });
        }

        if self.check(&TokenKind::Pipe) {
            let start = self.advance().span;
            let mut params = Vec::new();
            while !self.check(&TokenKind::Pipe) && !self.at_eof() {
                let (name, p_start) = self.expect_ident()?;
                let (ty, p_end) = if self.eat(&TokenKind::Colon) {
                    let t = self.parse_type_expr()?;
                    let s = t.span();
                    (Some(t), s)
                } else {
                    (None, p_start)
                };
                params.push(ClosureParam {
                    name,
                    ty,
                    span: p_start.merge(p_end),
                });
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::Pipe)?;
            let body = self.parse_expr(allow_struct_lit)?;
            let span = start.merge(body.span);
            return Some(Expr {
                kind: ExprKind::Closure {
                    params,
                    body: Box::new(body),
                },
                span,
            });
        }

        // Prefix range `..end` or `..=end`
        if self.check(&TokenKind::DotDot) || self.check(&TokenKind::DotDotEq) {
            let op_tok = self.advance();
            let inclusive = matches!(op_tok.kind, TokenKind::DotDotEq);
            let end_expr = if self.can_start_expr()
                && (allow_struct_lit || !self.check(&TokenKind::LBrace))
            {
                Some(Box::new(self.parse_binary(1, allow_struct_lit)?))
            } else {
                None
            };
            let end_span = end_expr.as_ref().map(|e| e.span).unwrap_or(op_tok.span);
            return Some(Expr {
                kind: ExprKind::Range {
                    start: None,
                    end: end_expr,
                    inclusive,
                },
                span: op_tok.span.merge(end_span),
            });
        }

        let lhs = self.parse_binary(1, allow_struct_lit)?;
        if self.check(&TokenKind::DotDot) || self.check(&TokenKind::DotDotEq) {
            let op_tok = self.advance();
            let inclusive = matches!(op_tok.kind, TokenKind::DotDotEq);
            let end_expr = if self.can_start_expr()
                && (allow_struct_lit || !self.check(&TokenKind::LBrace))
            {
                Some(Box::new(self.parse_binary(1, allow_struct_lit)?))
            } else {
                None
            };
            let end_span = end_expr.as_ref().map(|e| e.span).unwrap_or(op_tok.span);
            let span = lhs.span.merge(end_span);
            return Some(Expr {
                kind: ExprKind::Range {
                    start: Some(Box::new(lhs)),
                    end: end_expr,
                    inclusive,
                },
                span,
            });
        }

        Some(lhs)
    }

    fn parse_binary(&mut self, min_prec: u8, allow_struct_lit: bool) -> Option<Expr> {
        let mut left = self.parse_unary(allow_struct_lit)?;

        while let Some((op, prec)) = self.peek_bin_op() {
            if prec < min_prec {
                break;
            }
            self.advance();
            let right = self.parse_binary(prec + 1, allow_struct_lit)?;
            let span = left.span.merge(right.span);
            left = Expr {
                kind: ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }

        Some(left)
    }

    fn peek_bin_op(&self) -> Option<(BinOp, u8)> {
        match self.peek().kind {
            TokenKind::OrOr => Some((BinOp::Or, 1)),
            TokenKind::AndAnd => Some((BinOp::And, 2)),
            TokenKind::EqEq => Some((BinOp::Eq, 3)),
            TokenKind::NotEq => Some((BinOp::NotEq, 3)),
            TokenKind::Lt => Some((BinOp::Lt, 4)),
            TokenKind::LtEq => Some((BinOp::LtEq, 4)),
            TokenKind::Gt => Some((BinOp::Gt, 4)),
            TokenKind::GtEq => Some((BinOp::GtEq, 4)),
            TokenKind::Plus => Some((BinOp::Add, 5)),
            TokenKind::Minus => Some((BinOp::Sub, 5)),
            TokenKind::Star => Some((BinOp::Mul, 6)),
            TokenKind::Slash => Some((BinOp::Div, 6)),
            TokenKind::Percent => Some((BinOp::Rem, 6)),
            _ => None,
        }
    }

    fn parse_unary(&mut self, allow_struct_lit: bool) -> Option<Expr> {
        if self.check(&TokenKind::KwAwait) {
            let op_tok = self.advance();
            let expr = self.parse_unary(allow_struct_lit)?;
            let span = op_tok.span.merge(expr.span);
            return Some(Expr {
                kind: ExprKind::Await(Box::new(expr)),
                span,
            });
        }
        if self.check(&TokenKind::Minus) || self.check(&TokenKind::Bang) {
            let op_tok = self.advance();
            let op = match op_tok.kind {
                TokenKind::Minus => UnaryOp::Neg,
                TokenKind::Bang => UnaryOp::Not,
                _ => unreachable!(),
            };
            let expr = self.parse_unary(allow_struct_lit)?;
            let span = op_tok.span.merge(expr.span);
            return Some(Expr {
                kind: ExprKind::Unary {
                    op,
                    expr: Box::new(expr),
                },
                span,
            });
        }
        self.parse_postfix(allow_struct_lit)
    }

    fn parse_postfix(&mut self, allow_struct_lit: bool) -> Option<Expr> {
        let mut expr = self.parse_primary(allow_struct_lit)?;

        loop {
            if self.eat(&TokenKind::Question) {
                let end = self.tokens[self.pos.saturating_sub(1)].span;
                let span = expr.span.merge(end);
                expr = Expr {
                    kind: ExprKind::Try(Box::new(expr)),
                    span,
                };
            } else if self.eat(&TokenKind::LParen) {
                let mut args = Vec::new();
                while !self.check(&TokenKind::RParen) && !self.at_eof() {
                    args.push(self.parse_expr(true)?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                let end = self.expect(&TokenKind::RParen)?.span;
                let span = expr.span.merge(end);
                expr = Expr {
                    kind: ExprKind::Call {
                        callee: Box::new(expr),
                        args,
                    },
                    span,
                };
            } else if self.eat(&TokenKind::Dot) {
                if self.eat(&TokenKind::KwAwait) {
                    let await_span = self.tokens[self.pos.saturating_sub(1)].span;
                    let span = expr.span.merge(await_span);
                    expr = Expr {
                        kind: ExprKind::Await(Box::new(expr)),
                        span,
                    };
                    continue;
                }
                let (member, m_span) = self.expect_ident()?;
                let mut type_args = Vec::new();
                if matches!(self.peek().kind, TokenKind::ColonColon)
                    && matches!(self.peek_n(1).kind, TokenKind::Lt)
                {
                    self.advance(); // ::
                    self.advance(); // <
                    while !self.check(&TokenKind::Gt) && !self.at_eof() {
                        type_args.push(self.parse_type_expr()?);
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    self.expect(&TokenKind::Gt)?;
                }
                if self.eat(&TokenKind::LParen) {
                    let mut args = Vec::new();
                    while !self.check(&TokenKind::RParen) && !self.at_eof() {
                        args.push(self.parse_expr(true)?);
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    let end = self.expect(&TokenKind::RParen)?.span;
                    let span = expr.span.merge(end);
                    expr = Expr {
                        kind: ExprKind::MethodCall {
                            receiver: Box::new(expr),
                            method: member,
                            type_args,
                            args,
                        },
                        span,
                    };
                } else if !type_args.is_empty() {
                    self.error_here("expected `(` after method type arguments `::<...>`", None);
                    return None;
                } else {
                    let span = expr.span.merge(m_span);
                    expr = Expr {
                        kind: ExprKind::Field {
                            object: Box::new(expr),
                            field: member,
                        },
                        span,
                    };
                }
            } else if self.eat(&TokenKind::LBracket) {
                let index = self.parse_expr(true)?;
                let end = self.expect(&TokenKind::RBracket)?.span;
                let span = expr.span.merge(end);
                expr = Expr {
                    kind: ExprKind::Index {
                        target: Box::new(expr),
                        index: Box::new(index),
                    },
                    span,
                };
            } else {
                break;
            }
        }

        Some(expr)
    }

    fn parse_primary(&mut self, allow_struct_lit: bool) -> Option<Expr> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::IntLit(v) => {
                self.advance();
                Some(Expr {
                    kind: ExprKind::Int(v),
                    span: tok.span,
                })
            }
            TokenKind::FloatLit(v) => {
                self.advance();
                Some(Expr {
                    kind: ExprKind::Float(v),
                    span: tok.span,
                })
            }
            TokenKind::StringLit(s) => {
                self.advance();
                Some(Expr {
                    kind: ExprKind::String(s),
                    span: tok.span,
                })
            }
            TokenKind::KwTrue => {
                self.advance();
                Some(Expr {
                    kind: ExprKind::Bool(true),
                    span: tok.span,
                })
            }
            TokenKind::KwFalse => {
                self.advance();
                Some(Expr {
                    kind: ExprKind::Bool(false),
                    span: tok.span,
                })
            }
            TokenKind::LParen => {
                self.advance();
                if self.eat(&TokenKind::RParen) {
                    let end = self.tokens[self.pos.saturating_sub(1)].span;
                    return Some(Expr {
                        kind: ExprKind::Unit,
                        span: tok.span.merge(end),
                    });
                }
                let inner = self.parse_expr(true)?;
                let end = self.expect(&TokenKind::RParen)?.span;
                Some(Expr {
                    kind: inner.kind,
                    span: tok.span.merge(end),
                })
            }
            TokenKind::LBracket => {
                self.advance();
                let mut items = Vec::new();
                while !self.check(&TokenKind::RBracket) && !self.at_eof() {
                    items.push(self.parse_expr(true)?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                let end = self.expect(&TokenKind::RBracket)?.span;
                Some(Expr {
                    kind: ExprKind::ListLit(items),
                    span: tok.span.merge(end),
                })
            }
            TokenKind::KwIf => self.parse_if_expr(),
            TokenKind::KwMatch => self.parse_match_expr(),
            TokenKind::KwWhile => self.parse_while_expr(),
            TokenKind::KwFor => self.parse_for_expr(),
            TokenKind::KwBreak => {
                self.advance();
                Some(Expr {
                    kind: ExprKind::Break,
                    span: tok.span,
                })
            }
            TokenKind::KwContinue => {
                self.advance();
                Some(Expr {
                    kind: ExprKind::Continue,
                    span: tok.span,
                })
            }
            TokenKind::LBrace => {
                let block = self.parse_block()?;
                let span = block.span;
                Some(Expr {
                    kind: ExprKind::Block(block),
                    span,
                })
            }
            TokenKind::Ident(first) => {
                self.advance();
                let mut segments = vec![first];
                let mut end = tok.span;
                while self.eat(&TokenKind::ColonColon) {
                    let (seg, seg_span) = self.expect_ident()?;
                    segments.push(seg);
                    end = seg_span;
                }

                if allow_struct_lit && self.looks_like_struct_lit() {
                    self.advance(); // `{`
                    let mut fields = Vec::new();
                    while !self.check(&TokenKind::RBrace) && !self.at_eof() {
                        let (f_name, f_start) = self.expect_ident()?;
                        self.expect(&TokenKind::Colon)?;
                        let value = self.parse_expr(true)?;
                        let f_end = value.span;
                        fields.push(StructFieldInit {
                            name: f_name,
                            value,
                            span: f_start.merge(f_end),
                        });
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    let close = self.expect(&TokenKind::RBrace)?.span;
                    return Some(Expr {
                        kind: ExprKind::StructLit {
                            path: segments,
                            fields,
                        },
                        span: tok.span.merge(close),
                    });
                }

                let kind = if segments.len() == 1 {
                    ExprKind::Ident(segments.into_iter().next().unwrap())
                } else {
                    ExprKind::Path(segments)
                };
                Some(Expr {
                    kind,
                    span: tok.span.merge(end),
                })
            }
            other => {
                self.error_here(
                    format!("expected expression, found {}", other.describe()),
                    None,
                );
                self.advance();
                None
            }
        }
    }

    fn looks_like_struct_lit(&self) -> bool {
        if !matches!(self.peek().kind, TokenKind::LBrace) {
            return false;
        }
        match &self.peek_n(1).kind {
            TokenKind::RBrace => true,
            TokenKind::Ident(_) => matches!(self.peek_n(2).kind, TokenKind::Colon),
            _ => false,
        }
    }

    fn parse_if_expr(&mut self) -> Option<Expr> {
        let start = self.advance().span; // if
        let cond = self.parse_expr(false)?;
        let then_branch = self.parse_block()?;
        let mut end = then_branch.span;
        let else_branch = if self.eat(&TokenKind::KwElse) {
            if self.check(&TokenKind::KwIf) {
                let elif = self.parse_if_expr()?;
                end = elif.span;
                Some(ElseBranch::If(Box::new(elif)))
            } else {
                let else_blk = self.parse_block()?;
                end = else_blk.span;
                Some(ElseBranch::Block(else_blk))
            }
        } else {
            None
        };
        Some(Expr {
            kind: ExprKind::If {
                cond: Box::new(cond),
                then_branch,
                else_branch,
            },
            span: start.merge(end),
        })
    }

    fn parse_match_expr(&mut self) -> Option<Expr> {
        let start = self.advance().span; // match
        let scrutinee = self.parse_expr(false)?;
        self.expect(&TokenKind::LBrace)?;
        let mut arms = Vec::new();
        while !self.check(&TokenKind::RBrace) && !self.at_eof() {
            let pattern = self.parse_pattern()?;
            let pat_span = pattern.span;
            self.expect(&TokenKind::FatArrow)?;
            let body = self.parse_expr(true)?;
            let body_span = body.span;
            let is_block = matches!(body.kind, ExprKind::Block(_));
            arms.push(MatchArm {
                pattern,
                body,
                span: pat_span.merge(body_span),
            });
            if !self.eat(&TokenKind::Comma) && !is_block {
                break;
            }
        }
        let end = self.expect(&TokenKind::RBrace)?.span;
        Some(Expr {
            kind: ExprKind::Match {
                scrutinee: Box::new(scrutinee),
                arms,
            },
            span: start.merge(end),
        })
    }

    fn parse_while_expr(&mut self) -> Option<Expr> {
        let start = self.advance().span; // while
        let cond = self.parse_expr(false)?;
        let body = self.parse_block()?;
        let end = body.span;
        Some(Expr {
            kind: ExprKind::While {
                cond: Box::new(cond),
                body,
            },
            span: start.merge(end),
        })
    }

    fn parse_for_expr(&mut self) -> Option<Expr> {
        let start = self.advance().span; // for
        let (var, _) = self.expect_ident()?;
        self.expect(&TokenKind::KwIn)?;
        let iter = self.parse_expr(false)?;
        let body = self.parse_block()?;
        let end = body.span;
        Some(Expr {
            kind: ExprKind::For {
                var,
                iter: Box::new(iter),
                body,
            },
            span: start.merge(end),
        })
    }

    fn parse_pattern(&mut self) -> Option<Pattern> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::IntLit(v) => {
                self.advance();
                Some(Pattern {
                    kind: PatternKind::Int(v),
                    span: tok.span,
                })
            }
            TokenKind::KwTrue => {
                self.advance();
                Some(Pattern {
                    kind: PatternKind::Bool(true),
                    span: tok.span,
                })
            }
            TokenKind::KwFalse => {
                self.advance();
                Some(Pattern {
                    kind: PatternKind::Bool(false),
                    span: tok.span,
                })
            }
            TokenKind::StringLit(s) => {
                self.advance();
                Some(Pattern {
                    kind: PatternKind::String(s),
                    span: tok.span,
                })
            }
            TokenKind::Ident(first) => {
                self.advance();
                if first == "_" && !self.check(&TokenKind::ColonColon) {
                    return Some(Pattern {
                        kind: PatternKind::Wildcard,
                        span: tok.span,
                    });
                }

                let mut path = vec![first];
                let mut end = tok.span;
                while self.eat(&TokenKind::ColonColon) {
                    let (seg, seg_span) = self.expect_ident()?;
                    path.push(seg);
                    end = seg_span;
                }

                if self.eat(&TokenKind::LParen) {
                    let mut args = Vec::new();
                    while !self.check(&TokenKind::RParen) && !self.at_eof() {
                        args.push(self.parse_pattern()?);
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    let close = self.expect(&TokenKind::RParen)?.span;
                    return Some(Pattern {
                        kind: PatternKind::Variant { path, args },
                        span: tok.span.merge(close),
                    });
                }

                if self.eat(&TokenKind::LBrace) {
                    let mut fields = Vec::new();
                    let mut has_rest = false;
                    while !self.check(&TokenKind::RBrace) && !self.at_eof() {
                        if self.eat(&TokenKind::DotDot) {
                            has_rest = true;
                            self.eat(&TokenKind::Comma);
                            break;
                        }
                        let (f_name, f_start) = self.expect_ident()?;
                        let (pattern, f_end) = if self.eat(&TokenKind::Colon) {
                            let p = self.parse_pattern()?;
                            let s = p.span;
                            (Some(p), s)
                        } else {
                            (None, f_start)
                        };
                        fields.push(FieldPattern {
                            name: f_name,
                            pattern,
                            span: f_start.merge(f_end),
                        });
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    let close = self.expect(&TokenKind::RBrace)?.span;
                    return Some(Pattern {
                        kind: PatternKind::StructVariant {
                            path,
                            fields,
                            has_rest,
                        },
                        span: tok.span.merge(close),
                    });
                }

                let kind = if path.len() == 1 {
                    PatternKind::Ident(path.into_iter().next().unwrap())
                } else {
                    PatternKind::Variant {
                        path,
                        args: Vec::new(),
                    }
                };
                Some(Pattern {
                    kind,
                    span: tok.span.merge(end),
                })
            }
            other => {
                self.error_here(
                    format!("expected pattern, found {}", other.describe()),
                    None,
                );
                self.advance();
                None
            }
        }
    }

    fn can_start_expr(&self) -> bool {
        matches!(
            self.peek().kind,
            TokenKind::IntLit(_)
                | TokenKind::FloatLit(_)
                | TokenKind::StringLit(_)
                | TokenKind::KwTrue
                | TokenKind::KwFalse
                | TokenKind::Ident(_)
                | TokenKind::LParen
                | TokenKind::LBracket
                | TokenKind::LBrace
                | TokenKind::KwIf
                | TokenKind::KwMatch
                | TokenKind::KwWhile
                | TokenKind::KwFor
                | TokenKind::KwBreak
                | TokenKind::KwContinue
                | TokenKind::KwAwait
                | TokenKind::Minus
                | TokenKind::Bang
                | TokenKind::Pipe
                | TokenKind::OrOr
        )
    }
}
