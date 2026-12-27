use super::*;

impl Parser {
    pub(super) fn parse_eval(&mut self, span: SourceSpan) -> Option<Stmt> {
        let expr = self.parse_expr()?;
        Some(Stmt {
            kind: StmtKind::Eval { expr },
            span,
        })
    }

    pub(super) fn parse_for(&mut self, span: SourceSpan) -> Option<Stmt> {
        self.expect(&TokenKind::LParen).ok()?;
        self.skip_newlines();
        let mut inits = Vec::new();
        if !matches!(self.peek().kind, TokenKind::Semi) {
            loop {
                self.skip_newlines();
                // Accept `var x = expr` or `.var x = expr` or bare expression
                let is_dot_var = matches!(self.peek().kind, TokenKind::Dot)
                    && matches!(&self.peek_at(1).kind, TokenKind::Ident(s) if s == "var");
                if is_dot_var {
                    self.pos += 2;
                    let vname = self.expect_ident().ok()?;
                    self.expect(&TokenKind::Eq).ok()?;
                    let vexpr = self.parse_expr()?;
                    inits.push(ForInit::VarDecl(vname, vexpr));
                } else if matches!(&self.peek().kind, TokenKind::Ident(s) if s == "var") {
                    self.pos += 1;
                    let vname = self.expect_ident().ok()?;
                    self.expect(&TokenKind::Eq).ok()?;
                    let vexpr = self.parse_expr()?;
                    inits.push(ForInit::VarDecl(vname, vexpr));
                } else {
                    inits.push(ForInit::Expr(self.parse_expr()?));
                }
                self.skip_newlines();
                if matches!(self.peek().kind, TokenKind::Comma) {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }
        self.expect(&TokenKind::Semi).ok()?;
        self.skip_newlines();
        let cond = if matches!(self.peek().kind, TokenKind::Semi) {
            None
        } else {
            Some(self.parse_expr()?)
        };
        self.skip_newlines();
        self.expect(&TokenKind::Semi).ok()?;
        self.skip_newlines();
        let mut steps = Vec::new();
        if !matches!(self.peek().kind, TokenKind::RParen) {
            loop {
                self.skip_newlines();
                steps.push(self.parse_expr()?);
                self.skip_newlines();
                if matches!(self.peek().kind, TokenKind::Comma) {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }
        self.expect(&TokenKind::RParen).ok()?;
        let body = self.parse_stmt_or_block()?;
        Some(Stmt {
            kind: StmtKind::For {
                inits,
                cond,
                steps,
                body,
            },
            span,
        })
    }

    pub(super) fn parse_while(&mut self, span: SourceSpan) -> Option<Stmt> {
        self.expect(&TokenKind::LParen).ok()?;
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::RParen).ok()?;
        let body = self.parse_stmt_or_block()?;
        Some(Stmt {
            kind: StmtKind::While { cond, body },
            span,
        })
    }

    pub(super) fn parse_return(&mut self, span: SourceSpan) -> Option<Stmt> {
        let value = if self.at_stmt_end() {
            None
        } else {
            Some(self.parse_expr()?)
        };
        Some(Stmt {
            kind: StmtKind::Return { value },
            span,
        })
    }

    pub(super) fn parse_break(&mut self, span: SourceSpan) -> Option<Stmt> {
        let cond = if self.at_stmt_end() {
            None
        } else {
            Some(self.parse_expr()?)
        };
        Some(Stmt {
            kind: StmtKind::Break { cond },
            span,
        })
    }

    pub(super) fn parse_if_stmt(&mut self, span: SourceSpan) -> Option<Stmt> {
        self.expect(&TokenKind::LParen).ok()?;
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::RParen).ok()?;
        self.skip_newlines();
        let then_body = self.parse_stmt_or_block()?;
        let save = self.pos;
        self.skip_newlines();
        let has_else = if matches!(self.peek().kind, TokenKind::Dot)
            && matches!(&self.peek_at(1).kind, TokenKind::Ident(s) if s.eq_ignore_ascii_case("else"))
        {
            if self.strict_kickass {
                return self.reject("Use else without a dot");
            }
            self.pos += 2;
            true
        } else if matches!(&self.peek().kind, TokenKind::Ident(s) if s.eq_ignore_ascii_case("else"))
        {
            if self.strict_kickass && !matches!(&self.peek().kind,TokenKind::Ident(s) if s=="else")
            {
                return self.reject("Expected lowercase else");
            }
            self.pos += 1;
            true
        } else {
            self.pos = save;
            false
        };

        let else_body = if has_else {
            self.skip_newlines();
            // Support `.else .if (...)`, `else .if (...)`, and `else if (...)`
            if matches!(&self.peek().kind, TokenKind::Ident(s) if s.eq_ignore_ascii_case("if")) {
                if self.strict_kickass {
                    return self.reject("Use else .if or a nested block");
                }
                let if_span = self.advance().span;
                Some(vec![self.nested(|p| p.parse_if_stmt(if_span))?])
            } else {
                Some(self.parse_stmt_or_block()?)
            }
        } else {
            None
        };

        Some(Stmt {
            kind: StmtKind::If {
                cond,
                then_body,
                else_body,
            },
            span,
        })
    }
}
