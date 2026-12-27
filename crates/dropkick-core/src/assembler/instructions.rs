use super::*;
use crate::cpu::{mega, OperandType};

impl<'a> ExecCtx<'a> {
    pub(super) fn eval_cmd_arg(&mut self, arg: &CmdArgAst) -> Variable {
        let (arg_type, expr) = split_cmd_arg(arg);
        let (value, forward) = self.eval_tracked(expr);
        // An argument passed on from an outer pseudocommand keeps its own addressing mode
        if arg_type == OperandType::Absolute && matches!(value, Value::CmdArg { .. }) {
            return Variable::new(value, forward);
        }
        Variable::new(
            Value::CmdArg {
                arg_type: arg_type.script_tag(),
                value: Box::new(value),
            },
            forward,
        )
    }

    pub(super) fn exec_instruction(
        &mut self,
        label: Option<&(String, bool)>,
        arg_label: Option<&(String, bool)>,
        mnemonic: &str,
        force: Option<ForceMode>,
        args: &[CmdArgAst],
        span: &SourceSpan,
    ) {
        if let Some((name, root)) = label {
            self.define_label((name, *root), span);
        }

        if !self.pass.cpu.recognizes(mnemonic)
            || (self.strict_kickass
                && matches!(mnemonic.to_ascii_lowercase().as_str(), "kil" | "jam"))
        {
            self.pass.convergence.unresolved += 1;
            self.error_code(
                DiagnosticCode::UnknownInstruction,
                format!("Unknown instruction or pseudocommand '{mnemonic}'"),
                span,
            );
            return;
        }

        if let Some((name, root)) = arg_label {
            let operand_pc = Value::int(self.memory.logical_pc() + 1);
            self.define_symbol((name, *root), operand_pc, SymbolKind::Operand, false, span);
        }

        let lower = mnemonic.to_ascii_lowercase();
        if let Some(op) = crate::cpu::bit_branch(&lower) {
            let [CmdArgAst::Absolute(zp), CmdArgAst::Absolute(target)] = args else {
                self.error_code(
                    DiagnosticCode::InvalidAddressingMode,
                    "Expected zero page and target",
                    span,
                );
                return;
            };
            let addr = self.eval_number(zp, "Zero page address").unwrap_or(0);
            let offset = self
                .eval_number(target, "Branch target")
                .map_or(0, |t| t.saturating_sub(self.memory.logical_pc() + 3));
            if !(-128..=127).contains(&offset) {
                self.error_code(
                    DiagnosticCode::BranchOutOfRange,
                    format!("Branch target out of range ({offset} bytes)"),
                    &target.span,
                );
            }
            self.emit_bytes(&[op, addr as u8, offset as u8]);
            return;
        }
        let arg = match args {
            [] => {
                match self.pass.cpu.opcode(&lower, AddrMode::Implied) {
                    Some(op) => {
                        self.emit_bytes(mega::prefix(self.pass.cpu, &lower, AddrMode::Implied));
                        self.emit_byte(op)
                    }
                    None => self.error_code(
                        DiagnosticCode::InvalidAddressingMode,
                        format!("Instruction '{lower}' requires an operand"),
                        span,
                    ),
                }
                return;
            }
            [arg] => arg,
            _ => {
                self.error_code(
                    DiagnosticCode::InvalidArgumentCount,
                    format!("Too many arguments for instruction '{lower}'"),
                    span,
                );
                return;
            }
        };

        // Accumulator `asl a`
        if let CmdArgAst::Absolute(Expr {
            kind: ExprKind::Ident { name, root: false },
            ..
        }) = arg
        {
            if !self.strict_kickass
                && name.eq_ignore_ascii_case("a")
                && self.lookup_value(name, false).is_none()
            {
                if let Some(op) = self.pass.cpu.opcode(&lower, AddrMode::Accumulator) {
                    self.emit_bytes(mega::prefix(self.pass.cpu, &lower, AddrMode::Accumulator));
                    self.emit_byte(op);
                    return;
                }
            }
        }

        let (syntax, expr) = split_cmd_arg(arg);
        self.pass.forward_zp = false;
        let (value, forward) = self.eval_tracked(expr);
        // Inside a pseudocommand the argument brings its own addressing mode
        let (syntax, value) = match value {
            Value::CmdArg { arg_type, value } if syntax == OperandType::Absolute => {
                (OperandType::from_script(arg_type), *value)
            }
            value => (syntax, value),
        };
        let num = self.number_from(&value, "The operand", &expr.span);

        if self.pass.cpu.opcode(&lower, AddrMode::Relative).is_some()
            && matches!(
                syntax,
                OperandType::Absolute | OperandType::Fixed(AddrMode::Relative)
            )
            && force.is_none()
        {
            let Some(op) = self.pass.cpu.opcode(&lower, AddrMode::Relative) else {
                return;
            };
            let diff = num.map_or(0, |target| {
                target.saturating_sub(self.memory.logical_pc() + 2)
            });
            if self.pass.cpu == Cpu::Mega && mega::is_long_branch(&lower) {
                self.emit_byte(op);
                self.emit_number(diff, 2);
                return;
            }
            if !(-128..=127).contains(&diff) {
                self.error_code(
                    DiagnosticCode::BranchOutOfRange,
                    format!("Branch target out of range ({diff} bytes)"),
                    &expr.span,
                );
            }
            self.emit_bytes(&[op, diff as u8]);
            return;
        }

        // The size of an instruction has to be known when it is first seen, so a forward
        // reference gets the absolute form even if it turns out to be a zero-page address.
        // KickAssembler also treats negative constants as zero-page operands.
        let fits_zp = self.pass.forward_zp || !forward && num.is_some_and(|n| n <= 0xff);
        let Some(mode) = choose_mode(self.pass.cpu, &lower, syntax, force, fits_zp) else {
            self.error_code(
                DiagnosticCode::InvalidAddressingMode,
                format!("Invalid addressing mode for '{lower}'"),
                span,
            );
            return;
        };
        match self.pass.cpu.opcode(&lower, mode) {
            Some(op) => {
                let implicit_zp = self.pass.forward_zp
                    && force.is_none()
                    && matches!(
                        mode,
                        AddrMode::ZeroPage | AddrMode::ZeroPageX | AddrMode::ZeroPageY
                    );
                if (mode == AddrMode::IndirectY || implicit_zp)
                    && self.pass.phase == Phase::Emit
                    && !self.pass.expects_error
                    && self.messages.warnings.len() < MAX_DIAGNOSTICS
                    && num.is_some_and(|n| n > 0xff)
                {
                    let warning = Diagnostic::warning(
                        if implicit_zp{"Forward .zp expression exceeds $ff. Using only the low byte as in KickAssembler"}else{"Pointer outside zero page. Using only the low byte for (addr),y"},
                        expr.span.clone(),
                    )
                    .with_code(DiagnosticCode::PointerTruncated);
                    if !self.messages.warnings.contains(&warning) {
                        self.messages.warnings.push(warning);
                    }
                }
                self.emit_bytes(mega::prefix(self.pass.cpu, &lower, mode));
                self.emit_byte(op);
                let width = if self.pass.cpu == Cpu::Mega
                    && lower == "phw"
                    && mode == AddrMode::Immediate
                {
                    2
                } else {
                    mode.operand_size()
                };
                self.emit_number(num.unwrap_or(0), width);
            }
            None => self.error_code(
                DiagnosticCode::InvalidAddressingMode,
                format!("Invalid addressing mode {mode:?} for '{lower}'"),
                span,
            ),
        }
    }
}

pub(super) fn split_cmd_arg(arg: &CmdArgAst) -> (OperandType, &Expr) {
    match arg {
        CmdArgAst::Extended(mode, e) => (OperandType::Fixed(*mode), e),
        CmdArgAst::Immediate(e) => (OperandType::Immediate, e),
        CmdArgAst::Absolute(e) | CmdArgAst::Dynamic(e) => (OperandType::Absolute, e),
        CmdArgAst::AbsoluteX(e) => (OperandType::AbsoluteX, e),
        CmdArgAst::AbsoluteY(e) => (OperandType::AbsoluteY, e),
        CmdArgAst::Indirect(e) => (OperandType::Indirect, e),
        CmdArgAst::IndirectX(e) => (OperandType::IndirectX, e),
        CmdArgAst::IndirectY(e) => (OperandType::IndirectY, e),
    }
}

fn choose_mode(
    cpu: Cpu,
    mnemonic: &str,
    syntax: OperandType,
    force: Option<ForceMode>,
    fits_zp: bool,
) -> Option<AddrMode> {
    match force {
        Some(ForceMode::Indexed(mode)) => return Some(mode),
        Some(ForceMode::Imm) => return Some(AddrMode::Immediate),
        _ => {}
    }
    let (zp, abs) = match syntax {
        OperandType::Immediate => {
            return (force != Some(ForceMode::Zp)).then_some(AddrMode::Immediate)
        }
        OperandType::Indirect
            if matches!(cpu, Cpu::Cmos65c02 | Cpu::Mega)
                && (force == Some(ForceMode::Zp)
                    || force.is_none()
                        && fits_zp
                        && cpu.opcode(mnemonic, AddrMode::ZeroPageIndirect).is_some()) =>
        {
            return Some(AddrMode::ZeroPageIndirect)
        }
        OperandType::Indirect => {
            return (force != Some(ForceMode::Zp)).then_some(AddrMode::Indirect)
        }
        // KickAssembler sizes (addr,x) but always takes the low byte of (addr),y.
        OperandType::IndirectX
            if cpu.opcode(mnemonic, AddrMode::AbsoluteIndirectX).is_some()
                && force != Some(ForceMode::Zp) =>
        {
            return Some(AddrMode::AbsoluteIndirectX)
        }
        OperandType::IndirectX => {
            let short = force == Some(ForceMode::Zp) || (force.is_none() && fits_zp);
            return short.then_some(AddrMode::IndirectX);
        }
        OperandType::IndirectY => {
            return (force != Some(ForceMode::Zp)).then_some(AddrMode::IndirectY)
        }
        OperandType::AbsoluteX => (AddrMode::ZeroPageX, AddrMode::AbsoluteX),
        OperandType::AbsoluteY => (AddrMode::ZeroPageY, AddrMode::AbsoluteY),
        OperandType::Fixed(mode) => return Some(mode),
        OperandType::None => return Some(AddrMode::Implied),
        OperandType::Other => return None,
        OperandType::Absolute => (AddrMode::ZeroPage, AddrMode::Absolute),
    };
    let short = force == Some(ForceMode::Zp)
        || (force.is_none() && fits_zp && cpu.opcode(mnemonic, zp).is_some());
    Some(if short { zp } else { abs })
}
