use super::*;

impl Parser {
    pub(super) fn parse_print(&mut self, span: SourceSpan, now: bool) -> Option<Stmt> {
        Some(Stmt {
            kind: StmtKind::Print {
                expr: self.parse_expr()?,
                now,
            },
            span,
        })
    }

    pub(super) fn parse_error(&mut self, span: SourceSpan) -> Option<Stmt> {
        let expr = self.parse_expr()?;
        Some(Stmt {
            kind: StmtKind::Error { expr },
            span,
        })
    }

    pub(super) fn parse_error_if(&mut self, span: SourceSpan) -> Option<Stmt> {
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::Comma).ok()?;
        let msg = self.parse_expr()?;
        Some(Stmt {
            kind: StmtKind::ErrorIf { cond, msg },
            span,
        })
    }

    pub(super) fn parse_assert(&mut self, span: SourceSpan) -> Option<Stmt> {
        let msg = self.parse_expr()?;
        self.expect(&TokenKind::Comma).ok()?;
        let actual = if matches!(self.peek().kind, TokenKind::LBrace) {
            AssertTarget::Block(self.parse_brace_block()?)
        } else {
            AssertTarget::Expr(self.parse_expr()?)
        };
        self.expect(&TokenKind::Comma).ok()?;
        let expected = if matches!(self.peek().kind, TokenKind::LBrace) {
            AssertTarget::Block(self.parse_brace_block()?)
        } else {
            AssertTarget::Expr(self.parse_expr()?)
        };
        Some(Stmt {
            kind: StmtKind::Assert {
                msg,
                actual,
                expected,
            },
            span,
        })
    }

    pub(super) fn parse_assert_error(&mut self, span: SourceSpan) -> Option<Stmt> {
        let msg = self.parse_expr()?;
        self.expect(&TokenKind::Comma).ok()?;
        let target = if matches!(self.peek().kind, TokenKind::LBrace) {
            AssertTarget::Block(self.parse_brace_block()?)
        } else {
            AssertTarget::Expr(self.parse_expr()?)
        };
        Some(Stmt {
            kind: StmtKind::AssertError { msg, target },
            span,
        })
    }

    pub(super) fn parse_modify(&mut self, span: SourceSpan, rest_of_file: bool) -> Option<Stmt> {
        let mname = self.expect_ident().ok()?;
        let args = if matches!(self.peek().kind, TokenKind::LParen) {
            self.parse_call_args()?
        } else {
            Vec::new()
        };
        // The 5.25 file form wraps the remaining source and discards
        // its arguments. The ordinary .modify form evaluates them.
        let (body, args) = if rest_of_file {
            let args = if self.strict_kickass {
                Vec::new()
            } else {
                args
            };
            (self.parse_file_body(), args)
        } else {
            self.skip_newlines();
            (self.parse_brace_block()?, args)
        };
        Some(Stmt {
            kind: StmtKind::Modify {
                name: mname.to_string(),
                args,
                body,
            },
            span,
        })
    }

    pub(super) fn parse_plugin(&mut self, span: SourceSpan) -> Option<Stmt> {
        // Supported forms:
        //   .plugin "path/to/cruncher.wasm"
        //   .plugin MyName "path/to/cruncher.wasm"
        //   .plugin wasm [MyName] "path/to/cruncher.wasm"
        //   .plugin exec MyName "exomizer raw -c -o {out} {in}"
        let mut kind = PluginDeclKind::Auto;
        let mut name = None;
        if let TokenKind::Ident(first) = self.peek().kind.clone() {
            if first.eq_ignore_ascii_case("wasm") {
                self.pos += 1;
                kind = PluginDeclKind::Wasm;
                if let TokenKind::Ident(n) = self.peek().kind.clone() {
                    self.pos += 1;
                    name = Some(n);
                }
            } else if first.eq_ignore_ascii_case("exec") {
                self.pos += 1;
                kind = PluginDeclKind::Exec;
                name = Some(self.expect_ident().ok()?.to_string());
            } else {
                self.pos += 1;
                name = Some(first);
            }
        }
        let spec = self.parse_expr()?;
        Some(Stmt {
            kind: StmtKind::Plugin { kind, name, spec },
            span,
        })
    }

    pub(super) fn parse_watch(&mut self, span: SourceSpan) -> Option<Stmt> {
        let mut args = Vec::new();
        // An omitted end address is legal in .watch addr,,condition.
        loop {
            let item = if self.at_stmt_end() || matches!(self.peek().kind, TokenKind::Comma) {
                None
            } else {
                Some(self.parse_expr()?)
            };
            args.push(item);
            if !matches!(self.peek().kind, TokenKind::Comma) {
                break;
            }
            self.pos += 1;
        }
        if self.strict_kickass && (args[0].is_none() || args.len() > 3) {
            return self.reject("Expected .watch address [, end [, condition]]");
        }
        Some(Stmt {
            kind: StmtKind::Watch { args },
            span,
        })
    }
}
