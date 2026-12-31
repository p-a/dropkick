use super::*;

impl<'a> ExecCtx<'a> {
    pub(super) fn start_block(&mut self, addr: u32, name: String, is_virtual: bool) {
        self.charge(std::mem::size_of::<MemoryBlock>());
        self.lines.last_emit = None;
        self.memory
            .output
            .start_block(addr, name, is_virtual, self.lines.stmt_span.clone());
    }

    pub(super) fn emit_byte(&mut self, b: u8) {
        self.emit_bytes(&[b]);
    }

    pub(super) fn emit_bytes(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        if !self.budget.reserve_output(data.len()) {
            self.fatal(format!(
                "Program emits more than {} MiB",
                MAX_PASS_BYTES / (1024 * 1024)
            ));
            return;
        }
        if self.memory.output.cur_block.is_none() {
            self.start_block(self.memory.output.pc, String::new(), false);
        }
        if self.pass.phase == Phase::Emit && self.memory.output.capture.is_none() {
            let addr = self.memory.logical_pc();
            self.lines
                .record_line(&mut self.memory.output, addr, data.len() as u32);
        }
        self.memory.output.append(data);
    }

    /// Emit the low `size` bytes of `n`, least significant first.
    pub(super) fn emit_number(&mut self, n: i64, size: usize) {
        self.emit_bytes(&n.to_le_bytes()[..size]);
    }

    /// Run `stmts` at the current PC but collect what they emit instead of adding it to the output.
    pub(super) fn capture_blocks(
        &mut self,
        stmts: &[Stmt],
        what: &'static str,
    ) -> Vec<MemoryBlock> {
        let captured = self.with_captured_output(what, |ctx| ctx.exec_stmts(stmts));
        self.check_blocks(&format!("In {what}"), &captured, &OutputRules::default());
        captured
    }

    fn with_captured_output(
        &mut self,
        what: &'static str,
        run: impl FnOnce(&mut Self),
    ) -> Vec<MemoryBlock> {
        let pc = self.memory.output.pc;
        let temporary = context::OutputCursor {
            pc,
            capture: Some(what),
            ..Default::default()
        };
        let outer = std::mem::replace(&mut self.memory.output, temporary);
        self.start_block(pc, String::new(), false);
        run(self);
        self.lines.last_emit = None;
        std::mem::replace(&mut self.memory.output, outer).blocks
    }

    /// Runs in every pass, so that the block can refer to its own later labels.
    pub(super) fn capture_assert_block(&mut self, stmts: &[Stmt]) -> (u32, Vec<u8>) {
        let saved_aborted = std::mem::take(&mut self.pass.aborted);
        let outer_pc = self.memory.output.pc;
        let start_pc = if self.strict_kickass {
            DEFAULT_PC
        } else {
            outer_pc
        };
        self.memory.output.pc = start_pc;
        let mut blocks = Vec::new();
        self.in_anon_scope(self.names.current_scope, false, |ctx| {
            blocks = ctx.capture_blocks(stmts, "an .assert block");
        });
        self.pass.aborted = saved_aborted || self.budget.fatal;
        self.memory.output.pc = outer_pc;
        flatten_captured_blocks(&blocks, start_pc)
    }

    pub(super) fn exec_set_pc(
        &mut self,
        addr: &Expr,
        name: Option<&Expr>,
        is_virtual: bool,
        span: &SourceSpan,
    ) {
        let addr = self.eval_address(addr, "PC address");
        let block_name = name.map(|e| self.eval_text(e)).unwrap_or_default();
        if self.memory.pseudo_offset.is_some() {
            self.error_code(
                DiagnosticCode::InvalidPseudoPc,
                "Cannot start a new memory block inside .pseudopc",
                span,
            );
        } else if let Some(addr) = addr {
            self.start_block(addr, block_name, is_virtual);
        }
    }

    pub(super) fn exec_pseudo_pc(&mut self, addr: &Expr, body: &[Stmt], span: &SourceSpan) {
        if self.memory.pseudo_offset.is_some() {
            self.error_code(
                DiagnosticCode::InvalidPseudoPc,
                ".pseudopc blocks cannot be nested",
                span,
            );
            return;
        }
        let offset = self
            .eval_address(addr, ".pseudopc address")
            .map_or(0, |n| i64::from(n) - i64::from(self.memory.output.pc));
        self.with_pseudo_pc(offset, |ctx| ctx.exec_stmts(body));
    }

    fn with_pseudo_pc(&mut self, offset: i64, run: impl FnOnce(&mut Self)) {
        let outer = self.memory.pseudo_offset.replace(offset);
        run(self);
        self.memory.pseudo_offset = outer;
    }

    // Keep * stable while streaming bytes, including inside .pseudopc.
    pub(super) fn with_data_pc(&mut self, emit: impl FnOnce(&mut Self)) {
        let outer = self.pass.data_pc.replace(self.memory.logical_pc());
        emit(self);
        self.pass.data_pc = outer;
    }

    pub(super) fn exec_data(&mut self, kind: DataKind, expr: &Expr) {
        let (size, what) = match kind {
            DataKind::Byte => (1, "A .byte value"),
            DataKind::Word => (2, "A .word value"),
            DataKind::Dword => (4, "A .dword value"),
            DataKind::Text => {
                let v = self.eval_expr(expr);
                if v.is_unresolved() {
                    self.pass.convergence.unresolved += 1;
                } else {
                    let encoded = match v {
                        Value::String(s) => s
                            .units()
                            .map(|u| self.memory.encoding.encode_unit(u))
                            .collect(),
                        Value::Character { unit, .. } => {
                            vec![self.memory.encoding.encode_unit(unit)]
                        }
                        _ => {
                            let text = self.script_text(&v, &expr.span);
                            self.memory.encoding.encode_str(&text)
                        }
                    };
                    self.emit_bytes(&encoded);
                }
                return;
            }
        };
        let n = self.eval_number(expr, what).unwrap_or(0);
        self.emit_number(n, size);
    }

    pub(super) fn exec_fill(&mut self, kind: FillKind, count: &Expr, values: &[Expr]) {
        let (size, forward) = self.eval_tracked(count);
        if self.strict_kickass && forward {
            self.error_code(
                DiagnosticCode::InvalidFillCount,
                "Fill count must be known on the first pass",
                &count.span,
            );
            return;
        }
        let Some(n) = self.number_from(&size, "The .fill count", &count.span) else {
            return;
        };
        if !(0..=MAX_FILL_COUNT).contains(&n.saturating_mul(values.len() as i64)) {
            self.error_code(
                DiagnosticCode::InvalidFillCount,
                format!("The .fill count must be between 0 and {MAX_FILL_COUNT}, found {n}"),
                &count.span,
            );
            return;
        }
        self.in_anon_scope(self.names.current_scope, true, |ctx| {
            let scope = ctx.names.current_scope;
            let name = Name::new("i");
            let mut high = Vec::new();
            for i in 0..n {
                if ctx.pass.aborted {
                    break;
                }
                let index = Variable::new(Value::int(i), false);
                ctx.names.scopes[scope].vars.insert(name.clone(), index);
                for expr in values {
                    if ctx.pass.aborted {
                        break;
                    }
                    let v = ctx.eval_number(expr, "A .fill value").unwrap_or(0);
                    match kind {
                        FillKind::Byte => ctx.emit_number(v, 1),
                        FillKind::Word => ctx.emit_number(v, 2),
                        FillKind::LoHi => {
                            ctx.emit_number(v, 1);
                            high.push((v >> 8) as u8);
                        }
                    }
                }
            }
            ctx.emit_bytes(&high);
        });
    }

    pub(super) fn exec_align(&mut self, boundary: &Expr, trail: Option<&Expr>) {
        let Some(align) = self.eval_number(boundary, "The .align boundary") else {
            return;
        };
        if align <= 0 {
            self.error_code(
                DiagnosticCode::InvalidAlignment,
                "The .align boundary must be positive",
                &boundary.span,
            );
            return;
        }
        // The boundary applies to the address the code runs at, also inside .pseudopc
        let pad = (align - self.memory.logical_pc().rem_euclid(align)) % align;
        if let Some(size) = trail {
            let Some(n) = self.eval_number(size, "The .align trail size") else {
                return;
            };
            if n <= 0 {
                self.error_code(
                    DiagnosticCode::InvalidAlignment,
                    "Trail size must be positive",
                    &size.span,
                );
                return;
            }
            if n <= pad {
                return;
            }
        }
        if pad > MAX_FILL_COUNT {
            self.error_code(
                DiagnosticCode::ResourceLimit,
                format!(
                    "The .align boundary needs {pad} bytes of padding (limit {MAX_FILL_COUNT})"
                ),
                &boundary.span,
            );
            return;
        }
        self.emit_bytes(&vec![0; pad as usize]);
    }
}

impl context::MemoryState {
    pub(super) fn logical_pc(&self) -> i64 {
        (self.output.pc as i64) + self.pseudo_offset.unwrap_or_default()
    }
}
impl context::OutputCursor {
    fn start_block(&mut self, addr: u32, name: String, is_virtual: bool, span: SourceSpan) {
        self.pc = addr;
        self.cur_block = Some(self.blocks.len());

        self.blocks.push(MemoryBlock {
            name,
            start: addr,
            bytes: Vec::new(),
            is_virtual,
            span,
            lines: Vec::new(),
        });
    }

    fn append(&mut self, data: &[u8]) {
        if let Some(block) = self.cur_block.and_then(|i| self.blocks.get_mut(i)) {
            block.bytes.extend_from_slice(data);
            self.pc += data.len() as u32;
        }
    }
}
