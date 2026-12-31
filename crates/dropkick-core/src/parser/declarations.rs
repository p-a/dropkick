use super::*;
use crate::value::StructLayout;

impl Parser {
    pub(super) fn parse_label(&mut self, _directive: SourceSpan) -> Option<Stmt> {
        let span = self.peek().span.clone();
        let (ident, root) = self.parse_opt_root_ident()?;
        self.expect(&TokenKind::Eq).ok()?;
        let value = self.parse_expr()?;
        let end = self.pos;
        self.skip_newlines();
        let body = if matches!(self.peek().kind, TokenKind::LBrace) {
            Some(self.parse_brace_block()?)
        } else {
            self.pos = end;
            None
        };
        Some(Stmt {
            kind: StmtKind::LabelAssign {
                name: ident,
                root,
                value,
                body,
            },
            span,
        })
    }

    pub(super) fn parse_define(&mut self, span: SourceSpan) -> Option<Stmt> {
        let mut names = vec![self.expect_ident().ok()?];
        while matches!(self.peek().kind, TokenKind::Comma) {
            self.pos += 1;
            names.push(self.expect_ident().ok()?);
        }
        let body = self.parse_brace_block()?;
        Some(Stmt {
            kind: StmtKind::Define { names, body },
            span,
        })
    }
    pub(super) fn parse_const(&mut self, span: SourceSpan) -> Option<Stmt> {
        let (ident, root) = self.parse_opt_root_ident()?;
        self.expect(&TokenKind::Eq).ok()?;
        let value = self.parse_expr()?;
        Some(Stmt {
            kind: StmtKind::ConstDecl {
                name: ident,
                root,
                value,
            },
            span,
        })
    }

    pub(super) fn parse_var(&mut self, span: SourceSpan) -> Option<Stmt> {
        let (ident, root) = self.parse_opt_root_ident()?;
        let value = if matches!(self.peek().kind, TokenKind::Eq) {
            self.pos += 1;
            Some(self.parse_expr()?)
        } else {
            None
        };
        Some(Stmt {
            kind: StmtKind::VarDecl {
                name: ident,
                root,
                value,
            },
            span,
        })
    }

    pub(super) fn parse_function(&mut self, span: SourceSpan) -> Option<Stmt> {
        let (ident, root) = self.parse_opt_root_ident()?;
        let params = self.parse_param_list()?;
        self.skip_newlines();
        let outer = std::mem::replace(&mut self.inside_function, true);
        let body = self.parse_brace_block();
        self.inside_function = outer;
        let body = body?;
        Some(Stmt {
            kind: StmtKind::FunctionDef {
                name: ident,
                root,
                params: params.into(),
                body: body.into(),
            },
            span,
        })
    }

    pub(super) fn parse_macro(&mut self, span: SourceSpan) -> Option<Stmt> {
        let (ident, root) = self.parse_opt_root_ident()?;
        let params = self.parse_param_list()?;
        self.skip_newlines();
        let body = self.parse_brace_block()?;
        Some(Stmt {
            kind: StmtKind::MacroDef {
                name: ident,
                root,
                params: params.into(),
                body: body.into(),
            },
            span,
        })
    }

    pub(super) fn parse_pseudo_command(&mut self, span: SourceSpan) -> Option<Stmt> {
        let (ident, root) = self.parse_opt_root_ident()?;
        let mut params = Vec::new();
        while !matches!(self.peek().kind, TokenKind::LBrace | TokenKind::Eof) {
            self.skip_newlines();
            if matches!(self.peek().kind, TokenKind::LBrace) {
                break;
            }
            params.push(self.expect_ident().ok()?);
            if matches!(self.peek().kind, TokenKind::Colon) {
                self.pos += 1;
            } else {
                break;
            }
        }
        self.skip_newlines();
        let body = self.parse_brace_block()?;
        Some(Stmt {
            kind: StmtKind::PseudoCmdDef {
                name: ident,
                root,
                params: params.into(),
                body: body.into(),
            },
            span,
        })
    }

    pub(super) fn parse_namespace(&mut self, span: SourceSpan) -> Option<Stmt> {
        let ns = self.expect_ident().ok()?;
        self.skip_newlines();
        let body = self.parse_brace_block()?;
        Some(Stmt {
            kind: StmtKind::Namespace { name: ns, body },
            span,
        })
    }

    pub(super) fn parse_file_namespace(&mut self, span: SourceSpan) -> Option<Stmt> {
        let ns = self.expect_ident().ok()?;
        Some(Stmt {
            kind: StmtKind::FileNamespace { name: ns },
            span,
        })
    }

    pub(super) fn parse_struct(&mut self, span: SourceSpan) -> Option<Stmt> {
        let sname = self.expect_ident().ok()?;
        self.skip_newlines();
        self.expect(&TokenKind::LBrace).ok()?;
        let mut fields = Vec::new();
        while !matches!(self.peek().kind, TokenKind::RBrace | TokenKind::Eof) {
            self.skip_separators();
            if matches!(self.peek().kind, TokenKind::RBrace | TokenKind::Eof) {
                break;
            }
            fields.push(self.expect_ident().ok()?);
            if matches!(self.peek().kind, TokenKind::Comma) {
                self.pos += 1;
            }
        }
        self.expect(&TokenKind::RBrace).ok()?;
        Some(Stmt {
            kind: StmtKind::StructDef {
                name: sname,
                layout: StructLayout::new(fields),
            },
            span,
        })
    }

    pub(super) fn parse_enum(&mut self, span: SourceSpan) -> Option<Stmt> {
        self.skip_newlines();
        self.expect(&TokenKind::LBrace).ok()?;
        let mut entries = Vec::new();
        while !matches!(self.peek().kind, TokenKind::RBrace | TokenKind::Eof) {
            self.skip_separators();
            if matches!(self.peek().kind, TokenKind::RBrace | TokenKind::Eof) {
                break;
            }
            let ename = self.expect_ident().ok()?;
            let val = if matches!(self.peek().kind, TokenKind::Eq) {
                self.pos += 1;
                Some(self.parse_expr()?)
            } else {
                None
            };
            entries.push((ename, val));
            if matches!(self.peek().kind, TokenKind::Comma) {
                self.pos += 1;
            }
        }
        self.expect(&TokenKind::RBrace).ok()?;
        Some(Stmt {
            kind: StmtKind::EnumDef { entries },
            span,
        })
    }
}
