use super::*;

impl Parser {
    pub(super) fn parse_stmt(&mut self) -> Option<Stmt> {
        let first = self.pos;
        let stmt = self.nested(Self::parse_stmt_inner)?;
        if let Some(columns) = &mut self.columns {
            let tokens = &self.tokens[first..self.pos];
            // Match the identifier token alone for forced modes such as lda.zp.
            let index = match &stmt.kind {
                StmtKind::Instruction {
                    label: Some((_, root)),
                    ..
                } => 2 + usize::from(*root),
                _ => 0,
            };
            let head = match tokens.get(index..) {
                Some(
                    [Token {
                        kind: TokenKind::Dot,
                        span,
                        ..
                    }, Token {
                        kind: TokenKind::Ident(name),
                        span: end,
                        ..
                    }, ..],
                ) => Some((span.col, end.col + name.chars().count() - 1)),
                Some(
                    [Token {
                        kind: TokenKind::Ident(name),
                        span,
                        ..
                    }, ..],
                ) => Some((span.col, span.col + name.chars().count() - 1)),
                _ => None,
            };
            if let Some(bounds) = head {
                columns.insert(stmt.span.clone(), bounds);
            }
        }
        if self.strict_kickass
            && !self.at_stmt_end()
            && matches!(
                stmt.kind,
                StmtKind::Data { .. } | StmtKind::Instruction { .. } | StmtKind::Fill { .. }
            )
            && !matches!(&self.peek().kind,TokenKind::Dot if matches!(&self.peek_at(1).kind,TokenKind::Ident(s) if s=="else"))
        {
            return self.reject("Expected end of statement");
        }
        Some(stmt)
    }

    pub(super) fn parse_file_body(&mut self) -> Vec<Stmt> {
        let mut body = Vec::new();
        while !matches!(
            self.peek().kind,
            TokenKind::FileEnd | TokenKind::Eof | TokenKind::RBrace
        ) {
            self.skip_separators();
            if matches!(
                self.peek().kind,
                TokenKind::FileEnd | TokenKind::Eof | TokenKind::RBrace
            ) {
                break;
            }
            let before = self.pos;
            if let Some(s) = self.parse_stmt() {
                body.push(s);
            } else {
                self.sync_to_newline();
                if self.pos == before
                    && !matches!(
                        self.peek().kind,
                        TokenKind::FileEnd | TokenKind::Eof | TokenKind::RBrace
                    )
                {
                    self.advance();
                }
            }
        }
        body
    }

    fn parse_stmt_inner(&mut self) -> Option<Stmt> {
        let span = self.peek().span.clone();

        // Synthetic file block from preprocessor
        if let TokenKind::FileBegin(file) = self.peek().kind.clone() {
            self.pos += 1;
            let body = self.parse_file_body();
            if matches!(self.peek().kind, TokenKind::FileEnd) {
                self.pos += 1;
            }
            return Some(Stmt {
                kind: StmtKind::FileBlock { file, body },
                span,
            });
        }

        // Bare scope block `{ ... }`
        if matches!(self.peek().kind, TokenKind::LBrace) {
            let body = self.parse_brace_block()?;
            return Some(Stmt {
                kind: StmtKind::ScopeBlock { label: None, body },
                span,
            });
        }

        // `* = expr ["name"] [virtual]` or `*=$xxxx`
        if matches!(self.peek().kind, TokenKind::StarEq) {
            self.pos += 1;
            return self.parse_set_pc(span);
        }
        if matches!(self.peek().kind, TokenKind::Star)
            && matches!(self.peek_at(1).kind, TokenKind::Eq)
        {
            self.pos += 2;
            return self.parse_set_pc(span);
        }

        // Multi-label `!name:` or `!:`
        if matches!(self.peek().kind, TokenKind::Bang) {
            if matches!(self.peek_at(1).kind, TokenKind::Colon) {
                self.pos += 2;
                return Some(Stmt {
                    kind: StmtKind::MultiLabel {
                        name: String::new(),
                    },
                    span,
                });
            }
            if let TokenKind::Ident(name) = self.peek_at(1).kind.clone() {
                if matches!(self.peek_at(2).kind, TokenKind::Colon) {
                    self.pos += 3;
                    return Some(Stmt {
                        kind: StmtKind::MultiLabel { name },
                        span,
                    });
                }
            }
        }

        // Optional leading `:` for macro call `:BasicUpstart2(start)` or forced pseudocommand `:nop #3`
        if matches!(self.peek().kind, TokenKind::Colon) {
            return self.parse_colon_call(None, span);
        }

        // Directive `.foo`
        if matches!(self.peek().kind, TokenKind::Dot) {
            self.pos += 1;
            return self.parse_directive(span);
        }

        // Label `@name:` or `name:` (optionally attached to `{ ... }`, a macro call, or a pseudocommand on the same line)
        if matches!(self.peek().kind, TokenKind::At) {
            if let TokenKind::Ident(name) = self.peek_at(1).kind.clone() {
                if matches!(self.peek_at(2).kind, TokenKind::Colon) {
                    self.pos += 3;
                    return self.parse_after_label(name.into(), true, span);
                }
            }
        }

        if let TokenKind::Ident(name) = self.peek().kind.clone() {
            if matches!(self.peek_at(1).kind, TokenKind::Colon) {
                self.pos += 2;
                return self.parse_after_label(name.into(), false, span);
            }

            // Macro call: `Name(...)` or `Ns.Name(...)`
            if self.looks_like_macro_call() {
                return self.parse_macro_call(None, span);
            }

            // Otherwise: 6502 instruction (possibly with `.zp`/`.abs`) or pseudocommand invocation
            return self.parse_instruction_stmt(None, span);
        }

        let tok = self.peek().clone();
        self.diagnostics.push(Diagnostic::syntax_error(
            format!("Unexpected token at statement start: {:?}", tok.kind),
            tok.span,
        ));
        None
    }

    fn parse_after_label(&mut self, name: Name, root: bool, span: SourceSpan) -> Option<Stmt> {
        // Check same-line or next-line scope block / macro call / forced pseudocommand (`foo:\n{ ... }`, `foo:\n:m()`)
        let save = self.pos;
        let had_newline = matches!(self.peek().kind, TokenKind::Newline);
        self.skip_newlines();
        if matches!(self.peek().kind, TokenKind::LBrace) {
            let body = self.parse_brace_block()?;
            return Some(Stmt {
                kind: StmtKind::ScopeBlock {
                    label: Some((name, root)),
                    body,
                },
                span,
            });
        }
        // `first: :kernel(...)` or `first:\n :kernel(...)` or `first: :mycmd ...`
        if matches!(self.peek().kind, TokenKind::Colon) {
            return self.parse_colon_call(Some((name, root)), span);
        }
        // `first: kernel(...)` or `first:\n kernel(...)`
        if self.looks_like_macro_call() {
            return self.parse_macro_call(Some((name, root)), span);
        }
        // Only attach bare instruction/pseudocommand on the same line (not across newlines)
        if !had_newline {
            if let TokenKind::Ident(_) = &self.peek().kind {
                if !matches!(self.peek_at(1).kind, TokenKind::Colon) {
                    return self.parse_instruction_stmt(Some((name, root)), span);
                }
            }
        }
        self.pos = save;
        Some(Stmt {
            kind: StmtKind::Label { name, root },
            span,
        })
    }

    pub(super) fn parse_set_pc(&mut self, span: SourceSpan) -> Option<Stmt> {
        let addr = self.parse_expr()?;
        let mut name = None;
        let mut is_virtual = false;
        while !self.at_stmt_end() {
            match &self.peek().kind {
                TokenKind::StringLit(_) => {
                    name = Some(self.parse_expr()?);
                }
                TokenKind::Ident(s) if s.eq_ignore_ascii_case("virtual") => {
                    self.pos += 1;
                    is_virtual = true;
                }
                _ => break,
            }
        }
        Some(Stmt {
            kind: StmtKind::SetPc {
                addr,
                name,
                is_virtual,
            },
            span,
        })
    }

    pub(super) fn parse_brace_block(&mut self) -> Option<Vec<Stmt>> {
        self.expect(&TokenKind::LBrace).ok()?;
        let mut body = Vec::new();
        while !matches!(self.peek().kind, TokenKind::RBrace | TokenKind::Eof) {
            self.skip_separators();
            if matches!(self.peek().kind, TokenKind::RBrace | TokenKind::Eof) {
                break;
            }
            let before = self.pos;
            if let Some(s) = self.parse_stmt() {
                body.push(s);
            } else {
                self.sync_to_newline();
                if self.pos == before
                    && !matches!(self.peek().kind, TokenKind::RBrace | TokenKind::Eof)
                {
                    self.advance();
                }
            }
        }
        self.expect(&TokenKind::RBrace).ok()?;
        Some(body)
    }

    pub(super) fn parse_stmt_or_block(&mut self) -> Option<Vec<Stmt>> {
        self.skip_newlines();
        if matches!(self.peek().kind, TokenKind::LBrace) {
            self.parse_brace_block()
        } else {
            let s = self.parse_stmt()?;
            Some(vec![s])
        }
    }
}
