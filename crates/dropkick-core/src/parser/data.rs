use super::*;

impl Parser {
    pub(super) fn parse_data(&mut self, span: SourceSpan, kind: DataKind) -> Option<Stmt> {
        Some(Stmt {
            kind: StmtKind::Data {
                kind,
                values: if self.strict_kickass && matches!(kind, DataKind::Text) {
                    vec![self.parse_expr()?]
                } else {
                    self.parse_expr_list()?
                },
            },
            span,
        })
    }

    pub(super) fn parse_zp(&mut self, span: SourceSpan) -> Option<Stmt> {
        Some(Stmt {
            kind: StmtKind::ZeroPage(self.parse_brace_block()?),
            span,
        })
    }
    pub(super) fn parse_memblock(&mut self, span: SourceSpan) -> Option<Stmt> {
        Some(Stmt {
            kind: StmtKind::MemBlock(self.parse_expr()?),
            span,
        })
    }
    pub(super) fn parse_fill(&mut self, span: SourceSpan, kind: FillKind) -> Option<Stmt> {
        let count = self.parse_expr()?;
        self.expect(&TokenKind::Comma).ok()?;
        let expr =
            if !matches!(kind, FillKind::LoHi) && matches!(self.peek().kind, TokenKind::LBracket) {
                self.pos += 1;
                let values = self.parse_expr_list()?;
                self.expect(&TokenKind::RBracket).ok()?;
                values
            } else {
                vec![self.parse_expr()?]
            };
        Some(Stmt {
            kind: StmtKind::Fill { kind, count, expr },
            span,
        })
    }

    pub(super) fn parse_align(&mut self, span: SourceSpan) -> Option<Stmt> {
        let boundary = self.parse_expr()?;
        let trail = if matches!(self.peek().kind, TokenKind::Comma) {
            self.pos += 1;
            Some(self.parse_expr()?)
        } else {
            None
        };
        Some(Stmt {
            kind: StmtKind::Align { boundary, trail },
            span,
        })
    }

    pub(super) fn parse_pc(&mut self, span: SourceSpan) -> Option<Stmt> {
        if matches!(self.peek().kind, TokenKind::Eq) {
            self.pos += 1;
        }
        self.parse_set_pc(span)
    }

    pub(super) fn parse_pseudo_pc(&mut self, span: SourceSpan) -> Option<Stmt> {
        let addr = self.parse_expr()?;
        let body = self.parse_stmt_or_block()?;
        Some(Stmt {
            kind: StmtKind::PseudoPc { addr, body },
            span,
        })
    }

    pub(super) fn parse_import(&mut self, span: SourceSpan) -> Option<Stmt> {
        let kind_str = self.expect_ident().ok()?.to_ascii_lowercase();
        let kind = match kind_str.as_str() {
            "binary" => ImportDataKind::Binary,
            "c64" => ImportDataKind::C64,
            "text" => ImportDataKind::Text,
            _ => {
                self.diagnostics.push(Diagnostic::syntax_error(
                    format!("Unknown .import kind: {kind_str}"),
                    span,
                ));
                return None;
            }
        };
        let path = self.parse_expr()?;
        let start = if matches!(self.peek().kind, TokenKind::Comma) {
            self.pos += 1;
            Some(self.parse_expr()?)
        } else {
            None
        };
        let length = if matches!(self.peek().kind, TokenKind::Comma) {
            self.pos += 1;
            Some(self.parse_expr()?)
        } else {
            None
        };
        Some(Stmt {
            kind: StmtKind::ImportData {
                kind,
                path,
                start,
                length,
            },
            span,
        })
    }

    pub(super) fn parse_encoding(&mut self, span: SourceSpan) -> Option<Stmt> {
        let name = self.parse_expr()?;
        Some(Stmt {
            kind: StmtKind::Encoding { name },
            span,
        })
    }

    pub(super) fn parse_segment(&mut self, span: SourceSpan) -> Option<Stmt> {
        let seg = self.expect_ident().ok()?;
        // `.segment Name [start=$1000]` also defines the segment
        let params = if matches!(self.peek().kind, TokenKind::LBracket) {
            Some(self.parse_bracket_params(&span)?)
        } else {
            None
        };
        let block_name = if self.at_stmt_end() {
            None
        } else {
            Some(self.parse_expr()?)
        };
        Some(Stmt {
            kind: StmtKind::Segment {
                name: seg.to_string(),
                params,
                block_name,
            },
            span,
        })
    }

    pub(super) fn parse_segment_def(&mut self, span: SourceSpan) -> Option<Stmt> {
        let seg = self.expect_ident().ok()?;
        let params = self.parse_bracket_params(&span)?;
        Some(Stmt {
            kind: StmtKind::SegmentDef {
                name: seg.to_string(),
                params,
            },
            span,
        })
    }

    pub(super) fn parse_disk(&mut self, span: SourceSpan) -> Option<Stmt> {
        let params = self.parse_bracket_params(&span)?;
        self.skip_newlines();
        self.expect(&TokenKind::LBrace).ok()?;
        let mut rows = Vec::new();
        loop {
            self.skip_newlines();
            if !matches!(self.peek().kind, TokenKind::LBracket) {
                break;
            }
            rows.push(self.parse_bracket_params(&span)?);
            self.skip_newlines();
            if !matches!(self.peek().kind, TokenKind::Comma) {
                break;
            }
            self.pos += 1;
        }
        self.expect(&TokenKind::RBrace).ok()?;
        Some(Stmt {
            kind: StmtKind::Disk { params, rows },
            span,
        })
    }
    pub(super) fn parse_segment_out(&mut self, span: SourceSpan) -> Option<Stmt> {
        let params = self.parse_bracket_params(&span)?;
        Some(Stmt {
            kind: StmtKind::SegmentOut { params },
            span,
        })
    }

    pub(super) fn parse_file(&mut self, span: SourceSpan) -> Option<Stmt> {
        let params = self.parse_bracket_params(&span)?;
        Some(Stmt {
            kind: StmtKind::FileOut { params },
            span,
        })
    }

    pub(super) fn parse_cpu(&mut self, span: SourceSpan) -> Option<Stmt> {
        let selection = self.parse_expr()?;
        Some(Stmt {
            kind: StmtKind::Cpu { selection },
            span,
        })
    }
}
