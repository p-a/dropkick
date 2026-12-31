use super::*;

impl Parser {
    /// Build an expression around operands whose highest tree has the given height.
    fn grow(&mut self, operand_height: usize, kind: ExprKind, span: SourceSpan) -> Option<Expr> {
        if self.strict_kickass
            && matches!(
                kind,
                ExprKind::Unary {
                    op: UnaryOp::Pos,
                    ..
                } | ExprKind::Binary {
                    op: BinaryOp::Mod,
                    ..
                } | ExprKind::IncDec { prefix: true, .. }
                    | ExprKind::Assign {
                        op: AssignOp::Mod
                            | AssignOp::BitAnd
                            | AssignOp::BitOr
                            | AssignOp::BitXor
                            | AssignOp::Shl
                            | AssignOp::Shr,
                        ..
                    }
            )
        {
            self.diagnostics.push(Diagnostic::syntax_error(
                "Operator unsupported by KickAssembler 5.25",
                span.clone(),
            ));
        }
        self.height = operand_height + 1;
        if self.height > MAX_EXPR_HEIGHT {
            return self.reject("Expression has too many operators");
        }
        Some(Expr { kind, span })
    }

    fn unary(&mut self, op: UnaryOp, expr: Expr, span: SourceSpan) -> Option<Expr> {
        let kind = ExprKind::Unary {
            op,
            expr: Box::new(expr),
        };
        self.grow(self.height, kind, span)
    }

    /// Parse a left-associative chain of the operators that `op_for` recognizes.
    fn binary_chain(
        &mut self,
        operand: fn(&mut Self) -> Option<Expr>,
        op_for: fn(&TokenKind) -> Option<BinaryOp>,
    ) -> Option<Expr> {
        let mut left = operand(self)?;
        while let Some(op) = op_for(&self.peek().kind) {
            let span = self.advance().span;
            let left_height = self.height;
            let right = operand(self)?;
            let kind = ExprKind::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
            left = self.grow(left_height.max(self.height), kind, span)?;
        }
        Some(left)
    }

    pub(super) fn parse_qualified_name(&mut self) -> Option<Expr> {
        let span = self.peek().span.clone();
        let root = if matches!(self.peek().kind, TokenKind::At) {
            self.pos += 1;
            true
        } else {
            false
        };
        let name = self.expect_ident().ok()?;
        let mut expr = Expr {
            kind: ExprKind::Ident { name, root },
            span,
        };
        while matches!(self.peek().kind, TokenKind::Dot) {
            self.pos += 1;
            let fspan = self.peek().span.clone();
            let field = self.expect_ident().ok()?;
            expr = Expr {
                kind: ExprKind::Member {
                    object: Box::new(expr),
                    field,
                },
                span: fspan,
            };
        }
        Some(expr)
    }

    /// Leaves `height` at that of the highest argument.
    pub(super) fn parse_call_args(&mut self) -> Option<Vec<Expr>> {
        self.expect(&TokenKind::LParen).ok()?;
        let mut args = Vec::new();
        let mut height = 0;
        self.skip_newlines();
        if !matches!(self.peek().kind, TokenKind::RParen) {
            loop {
                self.skip_newlines();
                args.push(self.parse_expr()?);
                height = height.max(self.height);
                self.skip_newlines();
                if matches!(self.peek().kind, TokenKind::Comma) {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }
        self.expect(&TokenKind::RParen).ok()?;
        self.height = height;
        Some(args)
    }

    pub(super) fn parse_expr_list(&mut self) -> Option<Vec<Expr>> {
        let mut list = Vec::new();
        loop {
            list.push(self.parse_expr()?);
            if matches!(self.peek().kind, TokenKind::Comma) {
                self.pos += 1;
            } else {
                break;
            }
        }
        Some(list)
    }

    // ---- Expression Parser (precedence climbing) ----

    pub fn parse_expr(&mut self) -> Option<Expr> {
        self.nested(Self::parse_assign)
    }

    fn parse_assign(&mut self) -> Option<Expr> {
        let left = self.parse_ternary()?;
        let op = match self.peek().kind {
            TokenKind::Eq => AssignOp::Set,
            TokenKind::PlusEq => AssignOp::Add,
            TokenKind::MinusEq => AssignOp::Sub,
            TokenKind::StarEq => AssignOp::Mul,
            TokenKind::SlashEq => AssignOp::Div,
            TokenKind::PercentEq => AssignOp::Mod,
            TokenKind::AmpEq => AssignOp::BitAnd,
            TokenKind::PipeEq => AssignOp::BitOr,
            TokenKind::CaretEq => AssignOp::BitXor,
            TokenKind::ShlEq => AssignOp::Shl,
            TokenKind::ShrEq => AssignOp::Shr,
            _ => return Some(left),
        };
        let span = self.advance().span;
        let left_height = self.height;
        let right = self.nested(Self::parse_assign)?;
        let kind = ExprKind::Assign {
            op,
            target: Box::new(left),
            value: Box::new(right),
        };
        self.grow(left_height.max(self.height), kind, span)
    }

    fn parse_ternary(&mut self) -> Option<Expr> {
        let cond = self.parse_log_or()?;
        if !matches!(self.peek().kind, TokenKind::Question) {
            return Some(cond);
        }
        let span = self.advance().span;
        let cond_height = self.height;
        let then_expr = self.parse_expr()?;
        let then_height = self.height;
        self.expect(&TokenKind::Colon).ok()?;
        let else_expr = self.nested(Self::parse_ternary)?;
        let kind = ExprKind::Ternary {
            cond: Box::new(cond),
            then_expr: Box::new(then_expr),
            else_expr: Box::new(else_expr),
        };
        self.grow(cond_height.max(then_height).max(self.height), kind, span)
    }

    fn parse_log_or(&mut self) -> Option<Expr> {
        self.binary_chain(Self::parse_log_and, |t| {
            matches!(t, TokenKind::PipePipe).then_some(BinaryOp::LogOr)
        })
    }

    fn parse_log_and(&mut self) -> Option<Expr> {
        self.binary_chain(Self::parse_bit_or, |t| {
            matches!(t, TokenKind::AmpAmp).then_some(BinaryOp::LogAnd)
        })
    }

    fn parse_bit_or(&mut self) -> Option<Expr> {
        self.binary_chain(Self::parse_bit_xor, |t| {
            matches!(t, TokenKind::Pipe).then_some(BinaryOp::BitOr)
        })
    }

    fn parse_bit_xor(&mut self) -> Option<Expr> {
        self.binary_chain(Self::parse_bit_and, |t| {
            matches!(t, TokenKind::Caret).then_some(BinaryOp::BitXor)
        })
    }

    fn parse_bit_and(&mut self) -> Option<Expr> {
        self.binary_chain(Self::parse_equality, |t| {
            matches!(t, TokenKind::Amp).then_some(BinaryOp::BitAnd)
        })
    }

    fn parse_equality(&mut self) -> Option<Expr> {
        self.binary_chain(Self::parse_comparison, |t| match t {
            TokenKind::EqEq => Some(BinaryOp::Eq),
            TokenKind::BangEq => Some(BinaryOp::Ne),
            _ => None,
        })
    }

    fn parse_comparison(&mut self) -> Option<Expr> {
        self.binary_chain(Self::parse_lo_hi, |t| match t {
            TokenKind::Lt => Some(BinaryOp::Lt),
            TokenKind::Le => Some(BinaryOp::Le),
            TokenKind::Gt => Some(BinaryOp::Gt),
            TokenKind::Ge => Some(BinaryOp::Ge),
            _ => None,
        })
    }

    /// Unary low-byte `<expr` and high-byte `>expr` have lower precedence than
    /// arithmetic/shifts (e.g. `<$10fe+3` == `<($10fe+3)`), matching KickAssembler.
    fn parse_lo_hi(&mut self) -> Option<Expr> {
        let op = match self.peek().kind {
            TokenKind::Lt => UnaryOp::LowByte,
            TokenKind::Gt => UnaryOp::HighByte,
            _ => return self.parse_shift(),
        };
        let span = self.advance().span;
        let expr = self.nested(Self::parse_lo_hi)?;
        self.unary(op, expr, span)
    }

    fn parse_shift(&mut self) -> Option<Expr> {
        self.binary_chain(Self::parse_additive, |t| match t {
            TokenKind::Shl => Some(BinaryOp::Shl),
            TokenKind::Shr => Some(BinaryOp::Shr),
            _ => None,
        })
    }

    fn parse_additive(&mut self) -> Option<Expr> {
        self.binary_chain(Self::parse_multiplicative, |t| match t {
            TokenKind::Plus => Some(BinaryOp::Add),
            TokenKind::Minus => Some(BinaryOp::Sub),
            _ => None,
        })
    }

    fn parse_multiplicative(&mut self) -> Option<Expr> {
        self.binary_chain(Self::parse_unary, |t| match t {
            TokenKind::Star => Some(BinaryOp::Mul),
            TokenKind::Slash => Some(BinaryOp::Div),
            TokenKind::Percent => Some(BinaryOp::Mod),
            _ => None,
        })
    }

    fn parse_unary(&mut self) -> Option<Expr> {
        let op = match self.peek().kind {
            TokenKind::Minus => UnaryOp::Neg,
            TokenKind::Plus => UnaryOp::Pos,
            TokenKind::Tilde => UnaryOp::BitNot,
            TokenKind::Lt => UnaryOp::LowByte,
            TokenKind::Gt => UnaryOp::HighByte,
            TokenKind::PlusPlus | TokenKind::MinusMinus => {
                let inc = matches!(self.peek().kind, TokenKind::PlusPlus);
                let span = self.advance().span;
                let target = self.nested(Self::parse_unary)?;
                let kind = ExprKind::IncDec {
                    target: Box::new(target),
                    inc,
                    prefix: true,
                };
                return self.grow(self.height, kind, span);
            }
            TokenKind::Bang => {
                // Could be a multi-label reference `!loop+`, `!loop-`, `!+`, `!-`, `!++`, `!--`
                // OR logical NOT `!expr`!
                if let Some(ml) = self.try_parse_multilabel_ref() {
                    self.height = 1;
                    return Some(ml);
                }
                UnaryOp::LogNot
            }
            _ => return self.parse_postfix(),
        };
        let span = self.advance().span;
        let expr = self.nested(Self::parse_unary)?;
        self.unary(op, expr, span)
    }

    fn try_parse_multilabel_ref(&mut self) -> Option<Expr> {
        let save = self.pos;
        let span = self.peek().span.clone();
        if !matches!(self.peek().kind, TokenKind::Bang) {
            return None;
        }
        self.pos += 1;
        let name = if let TokenKind::Ident(s) = &self.peek().kind {
            if !self.peek().space_before {
                let s = s.clone();
                self.pos += 1;
                s
            } else {
                String::new()
            }
        } else {
            String::new()
        };

        // Count contiguous `+` or `-` (including `++` / `--` tokens) without spaces
        let mut offset: i32 = 0;
        let mut dir: i32 = 0; // +1 or -1
        loop {
            if self.peek().space_before {
                break;
            }
            match self.peek().kind {
                TokenKind::Plus if dir >= 0 => {
                    dir = 1;
                    offset += 1;
                    self.pos += 1;
                }
                TokenKind::PlusPlus if dir >= 0 => {
                    dir = 1;
                    offset += 2;
                    self.pos += 1;
                }
                TokenKind::Minus if dir <= 0 => {
                    dir = -1;
                    offset -= 1;
                    self.pos += 1;
                }
                TokenKind::MinusMinus if dir <= 0 => {
                    dir = -1;
                    offset -= 2;
                    self.pos += 1;
                }
                _ => break,
            }
        }
        if offset != 0 {
            return Some(Expr {
                kind: ExprKind::MultiLabelRef { name, offset },
                span,
            });
        }
        self.pos = save;
        None
    }

    fn parse_postfix(&mut self) -> Option<Expr> {
        let mut expr = self.parse_primary()?;
        loop {
            let height = self.height;
            match self.peek().kind {
                TokenKind::Dot => {
                    self.pos += 1;
                    let span = self.peek().span.clone();
                    let field = self.expect_ident().ok()?;
                    let object = Box::new(expr);
                    expr = self.grow(height, ExprKind::Member { object, field }, span)?;
                }
                TokenKind::LParen => {
                    let span = expr.span.clone();
                    let args = self.parse_call_args()?;
                    let callee = Box::new(expr);
                    let height = height.max(self.height);
                    expr = self.grow(height, ExprKind::Call { callee, args }, span)?;
                }
                TokenKind::PlusPlus | TokenKind::MinusMinus => {
                    let inc = matches!(self.peek().kind, TokenKind::PlusPlus);
                    let span = self.advance().span;
                    let kind = ExprKind::IncDec {
                        target: Box::new(expr),
                        inc,
                        prefix: false,
                    };
                    expr = self.grow(height, kind, span)?;
                }
                _ => break,
            }
        }
        Some(expr)
    }

    fn parse_primary(&mut self) -> Option<Expr> {
        let tok = self.peek().clone();
        self.height = 1;
        match tok.kind {
            TokenKind::Int(v) => {
                self.pos += 1;
                Some(Expr {
                    kind: ExprKind::Int(v),
                    span: tok.span,
                })
            }
            TokenKind::Float(v) => {
                self.pos += 1;
                Some(Expr {
                    kind: ExprKind::Float(v),
                    span: tok.span,
                })
            }
            TokenKind::StringLit(s) => {
                self.pos += 1;
                Some(Expr {
                    kind: ExprKind::StringLit(s),
                    span: tok.span,
                })
            }
            TokenKind::CharLit(c) => {
                self.pos += 1;
                Some(Expr {
                    kind: ExprKind::CharLit(c),
                    span: tok.span,
                })
            }
            TokenKind::Star => {
                self.pos += 1;
                Some(Expr {
                    kind: ExprKind::Pc,
                    span: tok.span,
                })
            }
            TokenKind::At => {
                self.pos += 1;
                let name = self.expect_ident().ok()?;
                Some(Expr {
                    kind: ExprKind::Ident { name, root: true },
                    span: tok.span,
                })
            }
            TokenKind::Ident(s) => {
                self.pos += 1;
                match s.as_str() {
                    "true" => Some(Expr {
                        kind: ExprKind::Bool(true),
                        span: tok.span,
                    }),
                    "false" => Some(Expr {
                        kind: ExprKind::Bool(false),
                        span: tok.span,
                    }),
                    _ => Some(Expr {
                        kind: ExprKind::Ident {
                            name: s.into(),
                            root: false,
                        },
                        span: tok.span,
                    }),
                }
            }
            TokenKind::LParen => {
                self.pos += 1;
                self.skip_newlines();
                let inner = self.parse_expr()?;
                self.skip_newlines();
                self.expect(&TokenKind::RParen).ok()?;
                Some(inner)
            }
            TokenKind::LBracket => {
                self.pos += 1;
                self.skip_newlines();
                let inner = self.parse_expr()?;
                self.skip_newlines();
                self.expect(&TokenKind::RBracket).ok()?;
                Some(inner)
            }
            _ => {
                self.diagnostics.push(Diagnostic::syntax_error(
                    format!("Expected expression, found {:?}", tok.kind),
                    tok.span,
                ));
                None
            }
        }
    }
}
