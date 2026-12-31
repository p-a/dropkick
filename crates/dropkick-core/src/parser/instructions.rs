use super::*;

impl Parser {
    pub(super) fn parse_colon_call(
        &mut self,
        label: Option<(Name, bool)>,
        span: SourceSpan,
    ) -> Option<Stmt> {
        self.pos += 1; // consume `:`
        if self.looks_like_macro_call() {
            return self.parse_macro_call(label, span);
        }
        self.parse_command(label, true, span)
    }

    pub(super) fn parse_macro_call(
        &mut self,
        label: Option<(Name, bool)>,
        span: SourceSpan,
    ) -> Option<Stmt> {
        let name = self.parse_qualified_name()?;
        let args = self.parse_call_args()?;
        Some(Stmt {
            kind: StmtKind::MacroCall { label, name, args },
            span,
        })
    }

    /// `name arg:arg`. With a space before `(`, as in `mov ($10),y:$2000`, the parenthesis
    /// belongs to the first argument. If that does not parse, `name (a, b)` is a macro call.
    fn parse_command(
        &mut self,
        label: Option<(Name, bool)>,
        force_pseudo: bool,
        span: SourceSpan,
    ) -> Option<Stmt> {
        let start = (self.pos, self.diagnostics.len());
        let mnemonic = self.expect_ident().ok()?;
        let opens_paren = matches!(self.peek().kind, TokenKind::LParen);
        let args = self.parse_cmd_args(&mnemonic);
        if !self.strict_kickass
            && opens_paren
            && !is_mnemonic(&mnemonic)
            && (args.is_none() || !self.at_stmt_end())
        {
            let failed = (self.pos, self.diagnostics.split_off(start.1));
            self.pos = start.0;
            if let Some(call) = self.parse_macro_call(label.clone(), span.clone()) {
                if self.at_stmt_end() {
                    return Some(call);
                }
            }
            self.pos = failed.0;
            self.diagnostics.truncate(start.1);
            self.diagnostics.extend(failed.1);
        }
        Some(Stmt {
            kind: StmtKind::Instruction {
                label,
                arg_label: None,
                mnemonic,
                force: None,
                force_pseudo,
                args: args?,
            },
            span,
        })
    }

    pub(super) fn parse_instruction_stmt(
        &mut self,
        label: Option<(Name, bool)>,
        span: SourceSpan,
    ) -> Option<Stmt> {
        if matches!(&self.peek().kind, TokenKind::Ident(s) if !is_mnemonic(s))
            && matches!(self.peek_at(1).kind, TokenKind::LParen)
        {
            return self.parse_command(label, false, span);
        }
        let name = self.expect_ident().ok()?;
        let force = if crate::cpu::Cpu::Mega.recognizes(&name)
            || crate::cpu::Cpu::Cmos65c02.recognizes(&name)
            || is_mnemonic(&name)
        {
            self.instruction_suffix_at(0)
        } else {
            None
        };
        if force.is_some() {
            self.pos += 2;
        }
        // KickAss inline operand label (self-modifying code), e.g.:
        //   `lda current: #$80`  or  `jmp subirq: return`  or  `lda @ptr: $1000,x`
        let mut arg_label = None;
        if crate::cpu::supported_mnemonic(&name) {
            if matches!(self.peek().kind, TokenKind::At) {
                if let TokenKind::Ident(lname) = self.peek_at(1).kind.clone() {
                    if matches!(self.peek_at(2).kind, TokenKind::Colon) {
                        self.pos += 3;
                        arg_label = Some((lname.into(), true));
                    }
                }
            } else if let TokenKind::Ident(lname) = self.peek().kind.clone() {
                if matches!(self.peek_at(1).kind, TokenKind::Colon) {
                    self.pos += 2;
                    arg_label = Some((lname.into(), false));
                }
            }
        }
        let args = if crate::cpu::bit_branch(&name.to_ascii_lowercase()).is_some()
            && self.has_bit_branch_operands()
        {
            let first = self.parse_expr()?;
            self.expect(&TokenKind::Comma).ok()?;
            vec![
                CmdArgAst::Absolute(first),
                CmdArgAst::Absolute(self.parse_expr()?),
            ]
        } else {
            self.parse_cmd_args(&name)?
        };
        Some(Stmt {
            kind: StmtKind::Instruction {
                label,
                arg_label,
                mnemonic: name,
                force,
                force_pseudo: false,
                args,
            },
            span,
        })
    }

    // A user pseudocommand in the default CPU can have the same name.
    // Only the comma following the first expression selects bit-branch syntax.
    fn has_bit_branch_operands(&mut self) -> bool {
        if self.at_stmt_end() {
            return false;
        }
        let saved = (self.pos, self.height, self.diagnostics.len());
        let pair = self.parse_expr().is_some() && matches!(self.peek().kind, TokenKind::Comma);
        self.pos = saved.0;
        self.height = saved.1;
        self.diagnostics.truncate(saved.2);
        pair
    }

    fn instruction_suffix_at(&self, offset: usize) -> Option<crate::cpu::ForceMode> {
        let dot = self.peek_at(offset);
        match (&dot.kind, &self.peek_at(offset + 1).kind) {
            (TokenKind::Dot, TokenKind::Ident(ext)) if !dot.space_before => force_mode(ext),
            _ => None,
        }
    }

    pub(super) fn looks_like_macro_call(&self) -> bool {
        let mut i = 0usize;
        if matches!(self.peek_at(i).kind, TokenKind::At) {
            i += 1;
        }
        if !matches!(self.peek_at(i).kind, TokenKind::Ident(_)) {
            return false;
        }
        let first_is_mnemonic =
            matches!(&self.peek_at(i).kind, TokenKind::Ident(s) if is_mnemonic(s));
        i += 1;
        let mut dotted = false;
        while matches!(self.peek_at(i).kind, TokenKind::Dot)
            && matches!(self.peek_at(i + 1).kind, TokenKind::Ident(_))
        {
            dotted = true;
            i += 2;
        }
        // A forced instruction like lda.zp (ptr,x) also has a dotted name.
        if i == 3 && first_is_mnemonic && self.instruction_suffix_at(1).is_some() {
            return false;
        }
        // As in KickAssembler, a macro call has no space before `(`. With a space, as in
        // `mov ($10),y:$2000`, it is a pseudocommand. Mnemonics are never macros.
        matches!(self.peek_at(i).kind, TokenKind::LParen)
            && (dotted || (!first_is_mnemonic && !self.peek_at(i).space_before))
    }

    fn parse_cmd_args(&mut self, mnemonic: &str) -> Option<Vec<CmdArgAst>> {
        let mut args = Vec::new();
        if self.at_stmt_end() {
            return Some(args);
        }
        loop {
            let arg = self.parse_single_cmd_arg(mnemonic)?;
            args.push(arg);
            if matches!(self.peek().kind, TokenKind::Colon)
                || (self.pseudo_c3x && matches!(self.peek().kind, TokenKind::Semi))
            {
                self.pos += 1;
            } else {
                break;
            }
        }
        Some(args)
    }

    fn parse_single_cmd_arg(&mut self, mnemonic: &str) -> Option<CmdArgAst> {
        use crate::cpu::AddrMode;
        if !self.strict_kickass && matches!(self.peek().kind, TokenKind::LBracket) {
            let checkpoint = (self.pos, self.diagnostics.len());
            self.pos += 1;
            let inner = self.parse_expr()?;
            self.expect(&TokenKind::RBracket).ok()?;
            let mode = if matches!(self.peek().kind, TokenKind::Comma)
                && matches!(&self.peek_at(1).kind,TokenKind::Ident(r) if r.eq_ignore_ascii_case("z"))
            {
                self.pos += 2;
                AddrMode::LongZ
            } else if crate::cpu::Cpu::Mega
                .opcode(&mnemonic.to_ascii_lowercase(), AddrMode::Long)
                .is_some()
            {
                AddrMode::Long
            } else {
                // In 5.25 square brackets also group expressions, including assignments.
                self.pos = checkpoint.0;
                self.diagnostics.truncate(checkpoint.1);
                return self.parse_absolute_arg();
            };
            return Some(CmdArgAst::Extended(mode, inner));
        }
        // Immediate: `#expr`
        if matches!(self.peek().kind, TokenKind::Hash) {
            self.pos += 1;
            let expr = self.parse_expr()?;
            return Some(CmdArgAst::Immediate(expr));
        }

        // Check for indirect forms: `(expr, x)` / `(expr), y` / `(expr)`
        if matches!(self.peek().kind, TokenKind::LParen) {
            let save = self.pos;
            self.pos += 1;
            if let Some(inner) = self.parse_expr() {
                // `(expr, x)`
                if matches!(self.peek().kind, TokenKind::Comma) {
                    if let TokenKind::Ident(reg) = self.peek_at(1).kind.clone() {
                        if !self.strict_kickass
                            && reg.eq_ignore_ascii_case("sp")
                            && matches!(self.peek_at(2).kind, TokenKind::RParen)
                            && matches!(self.peek_at(3).kind, TokenKind::Comma)
                            && matches!(&self.peek_at(4).kind,TokenKind::Ident(r) if r.eq_ignore_ascii_case("y"))
                        {
                            self.pos += 5;
                            return Some(CmdArgAst::Extended(AddrMode::StackY, inner));
                        }
                        if reg.eq_ignore_ascii_case("x")
                            && matches!(self.peek_at(2).kind, TokenKind::RParen)
                        {
                            self.pos += 3;
                            return Some(CmdArgAst::IndirectX(inner));
                        }
                    }
                }
                if matches!(self.peek().kind, TokenKind::RParen) {
                    let after_rparen = self.pos + 1;
                    // `(expr), y`
                    if matches!(self.peek_at(1).kind, TokenKind::Comma) {
                        if let TokenKind::Ident(reg) = self.peek_at(2).kind.clone() {
                            if !self.strict_kickass && reg.eq_ignore_ascii_case("z") {
                                self.pos += 3;
                                return Some(CmdArgAst::Extended(AddrMode::IndirectZ, inner));
                            }
                            if reg.eq_ignore_ascii_case("y") {
                                self.pos += 3;
                                return Some(CmdArgAst::IndirectY(inner));
                            }
                        }
                    }
                    // If `)` ends the argument (newline, semi, colon, rbrace, eof), it's Indirect `(expr)`
                    // UNLESS it's something like `(a+b)*2` where another operator follows `)`
                    let next_kind = &self.tokens.get(after_rparen).map(|t| &t.kind);
                    let ends_arg = matches!(
                        next_kind,
                        Some(
                            TokenKind::Newline
                                | TokenKind::Semi
                                | TokenKind::Colon
                                | TokenKind::RBrace
                                | TokenKind::FileEnd
                                | TokenKind::Eof
                        )
                    );
                    if ends_arg {
                        self.pos = after_rparen;
                        return Some(CmdArgAst::Indirect(inner));
                    }
                }
            }
            // Backtrack: it was a parenthesized expression like `(a+b)*2` or `(a+b),x`
            self.pos = save;
        }

        self.parse_absolute_arg()
    }

    fn parse_absolute_arg(&mut self) -> Option<CmdArgAst> {
        let expr = self.parse_expr()?;
        if matches!(self.peek().kind, TokenKind::Comma) {
            if let TokenKind::Ident(reg) = self.peek_at(1).kind.clone() {
                if reg.eq_ignore_ascii_case("x") {
                    self.pos += 2;
                    return Some(CmdArgAst::AbsoluteX(expr));
                }
                if reg.eq_ignore_ascii_case("y") {
                    self.pos += 2;
                    return Some(CmdArgAst::AbsoluteY(expr));
                }
            }
        }
        Some(CmdArgAst::Absolute(expr))
    }
}
