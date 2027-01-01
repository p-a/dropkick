use super::calls::CallLabel;
use super::numeric_loop::{self, NumericLoop, Outcome};
use super::parameters::ParameterContext;
use super::*;

impl<'a> ExecCtx<'a> {
    pub(super) fn exec_stmts(&mut self, stmts: &[Stmt]) {
        let mut previous = None;
        for s in stmts {
            if self.stop_running() {
                break;
            }
            self.exec_stmt(s, previous);
            previous = match &s.kind {
                StmtKind::LabelAssign {
                    name,
                    root,
                    body: None,
                    ..
                }
                | StmtKind::Label { name, root } => Some((name, *root)),
                _ => None,
            };
        }
    }

    fn exec_stmt(&mut self, stmt: &Stmt, previous: Option<(&Name, bool)>) {
        let outer = self.lines.enter_statement(stmt.span.clone());
        // Function statements contribute to the calling expression. Macro
        // arguments are evaluated independently and forwarded to the body.
        if self.strict_kickass && self.pass.function_depth == 0 {
            let outer_deps = std::mem::take(&mut self.pass.dependencies);
            self.exec_statement_body(stmt, previous);
            let deps = std::mem::replace(&mut self.pass.dependencies, outer_deps);
            if deps.later && !matches!(stmt.kind, StmtKind::MacroCall { .. }) {
                if let Some(name) = deps.unlocked {
                    self.error_code(DiagnosticCode::LockedCollection,
                        format!("Unlocked collection '{name}' used across passes. Lock it with .lock() or .define before use"),
                        &stmt.span);
                }
            }
        } else {
            self.exec_statement_body(stmt, previous);
        }
        self.lines.leave_statement(outer);
    }

    fn exec_statement_body(&mut self, stmt: &Stmt, previous: Option<(&Name, bool)>) {
        self.check_memory();
        if self.pass.eval_depth >= MAX_EVAL_DEPTH {
            self.fatal("Statements and expressions are nested too deeply");
            return;
        }
        self.nested(|ctx| ctx.exec_stmt_kind(stmt, previous));
    }

    /// Statements that contain others come back here for each level, and the stack of the
    /// WebAssembly build is small. So statements that need much room have their own function.
    fn exec_stmt_kind(&mut self, stmt: &Stmt, previous: Option<(&Name, bool)>) {
        let span = &stmt.span;
        match &stmt.kind {
            StmtKind::Label { name, root } => self.define_label((name, *root), span),
            StmtKind::MultiLabel { name } => {
                self.charge(std::mem::size_of::<MultiLabelEntry>());
                let entry = MultiLabelEntry {
                    scope: self.multilabel_owner_scope(self.names.current_scope),
                    name: name.clone(),
                    pc: self.memory.logical_pc(),
                };
                self.pass.multilabels.push(entry);
            }
            StmtKind::ScopeBlock { label, body } => {
                let saved = self.names.current_scope;
                if let Some((name, root)) = label {
                    let owner = if *root { ScopeId::ROOT } else { saved };
                    self.define_label((name, *root), span);
                    let child = self.named_scope(owner, name, saved);
                    self.in_scope(child, |ctx| ctx.exec_stmts(body));
                } else {
                    self.in_anon_scope(saved, false, |ctx| ctx.exec_stmts(body));
                }
            }
            StmtKind::FileBlock { file, body } => {
                if self.debug_dump && self.pass.phase == Phase::Emit {
                    self.lines.line_file(&Arc::from(file.as_str()));
                }
                self.file_stack.push(file.clone());
                self.in_scope(ScopeId::ROOT, |ctx| ctx.exec_stmts(body));
                self.file_stack.pop();
            }
            StmtKind::FileNamespace { name } => {
                self.names.current_scope = self.named_scope(ScopeId::ROOT, name, ScopeId::ROOT);
            }
            StmtKind::Namespace { name, body } => {
                let saved = self.names.current_scope;
                let ns_id = self.named_scope(saved, name, saved);
                self.in_scope(ns_id, |ctx| ctx.exec_stmts(body));
            }
            StmtKind::ZeroPage(body) => {
                let saved = self.pass.zp_depth.replace(self.pass.call_sites.len());
                self.exec_stmts(body);
                self.pass.zp_depth = saved;
            }
            StmtKind::MemBlock(expr) => {
                let title = self.eval_text(expr);
                let output = &self.memory.output;
                let virtual_block = output
                    .cur_block
                    .is_some_and(|i| output.blocks[i].is_virtual);
                self.start_block(output.pc, title, virtual_block);
            }
            StmtKind::SetPc {
                addr,
                name,
                is_virtual,
            } => self.exec_set_pc(addr, name.as_ref(), *is_virtual, span),
            StmtKind::PseudoPc { addr, body } => self.exec_pseudo_pc(addr, body, span),
            StmtKind::LabelAssign {
                name,
                root,
                value,
                body,
            } => {
                let (v, forward) = self.eval_tracked(value);
                self.define_symbol((name, *root), v, SymbolKind::Assigned, forward, span);
                if let Some(stmts) = body {
                    let saved = self.names.current_scope;
                    let owner = if *root { ScopeId::ROOT } else { saved };
                    let child = self.named_scope(owner, name, saved);
                    self.in_scope(child, |ctx| ctx.exec_stmts(stmts));
                }
            }
            StmtKind::Define { names, body } => self.exec_define(names, body, span),
            StmtKind::ConstDecl { name, root, value } => {
                let (v, forward) = self.eval_tracked(value);
                self.define_symbol((name, *root), v, SymbolKind::Constant, forward, span);
            }
            StmtKind::VarDecl { name, root, value } => {
                let target = if *root {
                    ScopeId::ROOT
                } else {
                    self.names.current_scope
                };
                let (v, forward) = match value {
                    Some(e) => self.eval_tracked(e),
                    None => (Value::Null, false),
                };
                self.declare_var(target, name, Variable::new(v, forward), span);
            }
            StmtKind::Eval { expr } => {
                self.eval_expr(expr);
            }
            StmtKind::Data { kind, values } => {
                self.with_data_pc(|ctx| values.iter().for_each(|expr| ctx.exec_data(*kind, expr)));
            }
            StmtKind::Fill { kind, count, expr } => {
                self.with_data_pc(|ctx| ctx.exec_fill(*kind, count, expr))
            }
            StmtKind::Align { boundary, trail } => self.exec_align(boundary, trail.as_ref()),
            StmtKind::If {
                cond,
                then_body,
                else_body,
            } => {
                let body = match self.condition(cond, true) {
                    Some(true) => Some(then_body),
                    Some(false) => else_body.as_ref(),
                    None => {
                        self.skip_unresolved_condition();
                        None
                    }
                };
                if let Some((name, root)) = previous {
                    let saved = self.names.current_scope;
                    let owner = if root { ScopeId::ROOT } else { saved };
                    let scope = self.named_scope(owner, name, saved);
                    if let Some(body) = body {
                        self.in_scope(scope, |ctx| ctx.exec_stmts(body));
                    }
                } else if let Some(body) = body {
                    self.in_anon_scope(self.names.current_scope, true, |ctx| ctx.exec_stmts(body));
                }
            }
            StmtKind::For {
                inits,
                cond,
                steps,
                body,
            } => self.in_anon_scope(self.names.current_scope, true, |ctx| {
                for init in inits {
                    match init {
                        ForInit::VarDecl(name, expr) => {
                            let (v, forward) = ctx.eval_tracked(expr);
                            let var = Variable::new(v, forward);
                            ctx.declare_var(ctx.names.current_scope, name, var, &expr.span);
                        }
                        ForInit::Expr(expr) => {
                            ctx.eval_expr(expr);
                        }
                    }
                }
                ctx.exec_loop(".for", cond.as_ref(), steps, body, span);
            }),
            StmtKind::While { cond, body } => {
                self.in_anon_scope(self.names.current_scope, true, |ctx| {
                    ctx.exec_loop(".while", Some(cond), &[], body, span)
                });
            }
            StmtKind::FunctionDef {
                name,
                root,
                params,
                body,
            } => self.define_routine(RoutineKind::Function, (name, *root), params, body, span),
            StmtKind::MacroDef {
                name,
                root,
                params,
                body,
            } => self.define_routine(RoutineKind::Macro, (name, *root), params, body, span),
            StmtKind::PseudoCmdDef {
                name,
                root,
                params,
                body,
            } => self.define_routine(
                RoutineKind::PseudoCommand,
                (name, *root),
                params,
                body,
                span,
            ),
            StmtKind::Return { value } => {
                if self.pass.function_depth == 0 {
                    self.error_code(
                        DiagnosticCode::Syntax,
                        ".return can only be used inside a .function",
                        span,
                    );
                    return;
                }
                let v = match value {
                    Some(e) => self.eval_expr(e),
                    None => Value::Null,
                };
                self.pass.return_value = Some(v);
            }
            StmtKind::MacroCall { label, name, args } => {
                self.exec_macro_call(CallLabel::for_call(label, previous), name, args, span)
            }
            StmtKind::Instruction {
                label,
                arg_label,
                mnemonic,
                force,
                force_pseudo,
                args,
            } => {
                if !self.pass.cpu.recognizes(mnemonic) || *force_pseudo {
                    if let Some(p) =
                        self.lookup_routine(RoutineKind::PseudoCommand, mnemonic, false, None)
                    {
                        self.exec_pseudo_command(
                            CallLabel::for_call(label, previous),
                            mnemonic,
                            &p,
                            args,
                            span,
                        );
                        return;
                    }
                }
                // `name (arg)` reads as a pseudocommand call, but accept it for a macro as well
                if !self.strict_kickass && !self.pass.cpu.recognizes(mnemonic) {
                    let macro_args = match args.as_slice() {
                        [CmdArgAst::Indirect(e)] => Some(std::slice::from_ref(e)),
                        _ => None,
                    };
                    if let Some((args, m)) = macro_args.zip(self.lookup_routine(
                        RoutineKind::Macro,
                        mnemonic,
                        false,
                        None,
                    )) {
                        self.call_macro(
                            CallLabel::for_call(label, previous),
                            mnemonic,
                            &m,
                            args,
                            span,
                        );
                        return;
                    }
                }
                let pc = self.memory.output.pc;
                let logical = self.memory.logical_pc();
                self.exec_instruction(
                    label.as_ref(),
                    arg_label.as_ref(),
                    mnemonic,
                    *force,
                    args,
                    span,
                );
                if self.pass.phase == Phase::Emit && self.memory.output.capture.is_none() {
                    if let Some(listing) = self.lines.listing.as_mut() {
                        let output = &self.memory.output;
                        let size = output.pc.saturating_sub(pc) as usize;
                        if let Some(block) = output.cur_block.and_then(|i| output.blocks.get(i)) {
                            if !block.is_virtual
                                && (1..=6).contains(&size)
                                && block.bytes.len() >= size
                            {
                                listing.record(
                                    span,
                                    Instruction {
                                        cpu: self.pass.cpu,
                                        mnemonic: mnemonic.to_lowercase(),
                                        address: logical as u32,
                                        bytes: block.bytes[block.bytes.len() - size..].to_vec(),
                                        count: 1,
                                    },
                                    self.lines.cur_call,
                                );
                            }
                        }
                    }
                }
            }
            StmtKind::ImportData {
                kind,
                path,
                start,
                length,
            } => self.exec_import(*kind, path, start.as_ref(), length.as_ref(), span),
            StmtKind::Encoding { name } => self.exec_encoding(name, span),
            StmtKind::Segment {
                name,
                params,
                block_name,
            } => self.exec_segment(name, params.as_deref(), block_name.as_ref(), span),
            StmtKind::SegmentDef { name, params } => self.exec_segment_def(name, params, span),
            StmtKind::Disk { params, rows } => self.exec_disk(params, rows, span),
            StmtKind::SegmentOut { params } => self.exec_segment_out(params, span),
            StmtKind::FileOut { params } => self.exec_file_out(params, span),
            StmtKind::StructDef { name, layout } => self.define_struct(name, layout, span),
            StmtKind::EnumDef { entries } => self.exec_enum(entries, span),
            StmtKind::Print { expr, now } => self.exec_print(expr, *now),
            StmtKind::Error { expr } => {
                let msg = self.eval_text(expr);
                self.error_code(DiagnosticCode::UserError, msg, span);
                if self.strict_kickass || self.pass.phase == Phase::Emit || self.pass.expects_error
                {
                    self.pass.aborted = true;
                }
            }
            StmtKind::ErrorIf { cond, msg } => {
                if self.condition(cond, false) == Some(true) {
                    let m = self.eval_text(msg);
                    self.error_code(DiagnosticCode::UserError, m, span);
                    if self.strict_kickass
                        || self.pass.phase == Phase::Emit
                        || self.pass.expects_error
                    {
                        self.pass.aborted = true;
                    }
                }
            }
            StmtKind::Assert {
                msg,
                actual,
                expected,
            } => self.exec_assert(msg, actual, expected, span),
            StmtKind::AssertError { msg, target } => self.exec_assert_error(msg, target, span),
            StmtKind::Plugin { kind, name, spec } => {
                self.exec_plugin(*kind, name.as_ref(), spec, span)
            }
            StmtKind::Modify { name, args, body } => self.exec_modify(name, args, body, span),
            StmtKind::Cpu { selection } => self.exec_cpu(selection, span),
            StmtKind::Break { cond } => self.debug_marker(false, cond.iter().map(Some), span),
            StmtKind::Watch { args } => {
                self.debug_marker(true, args.iter().map(Option::as_ref), span)
            }
        }
    }

    #[inline(never)]
    fn exec_define(&mut self, names: &[Name], body: &[Stmt], span: &SourceSpan) {
        let mut exported = Vec::new();
        self.in_anon_scope(self.names.current_scope, false, |ctx| {
            ctx.exec_stmts(body);
            let local = ctx.names.current_scope;
            for name in names {
                let outer = std::mem::take(&mut ctx.pass.forward);
                if let Some(value) = ctx.scope_member(local, name) {
                    value.lock_graph(ctx.strict_kickass);
                    exported.push((name, value, ctx.pass.forward));
                } else {
                    ctx.error_code(
                        DiagnosticCode::UnknownSymbol,
                        format!("Define directive doesn't define '{name}'"),
                        span,
                    );
                }
                ctx.pass.forward |= outer;
            }
        });
        for (name, value, forward) in exported {
            self.define_symbol((name, false), value, SymbolKind::Constant, forward, span);
        }
    }

    #[inline(never)]
    fn exec_encoding(&mut self, name: &Expr, span: &SourceSpan) {
        let v = self.eval_expr(name);
        if v.is_unresolved() {
            self.pass.convergence.unresolved += 1;
            return;
        }
        let Some(s) = self.checked_text(&v, &name.span) else {
            return;
        };
        if let Some(enc) = TextEncoding::from_name(&s)
            .filter(|_| !self.strict_kickass || s == s.to_ascii_lowercase())
        {
            self.memory.encoding = enc;
        } else {
            self.error_code(
                DiagnosticCode::UnknownEncoding,
                format!("Unknown encoding '{s}'"),
                span,
            );
        }
    }

    #[inline(never)]
    fn exec_segment(
        &mut self,
        name: &str,
        params: Option<&[(String, Expr)]>,
        block_name: Option<&Expr>,
        span: &SourceSpan,
    ) {
        if let Some(params) = params {
            let params = self.eval_segment_params(params, ParameterContext::Segment);
            self.define_segment(name, params, span);
        }
        self.switch_segment(name, span);
        if let Some(expr) = block_name {
            let title = self.eval_text(expr);
            let is_virtual = self.memory.segments.get(name).is_some_and(|s| s.is_virtual);
            self.start_block(self.memory.output.pc, title, is_virtual);
        }
    }

    #[inline(never)]
    fn exec_segment_def(&mut self, name: &str, params: &[(String, Expr)], span: &SourceSpan) {
        let params = self.eval_segment_params(params, ParameterContext::Segment);
        self.define_segment(name, params, span);
    }

    #[inline(never)]
    fn exec_segment_out(&mut self, params: &[(String, Expr)], span: &SourceSpan) {
        let spec = self.eval_segment_params(params, ParameterContext::File);
        if spec.name.is_some() || spec.format.is_some() {
            self.error_code(DiagnosticCode::UnknownParameter, "Unknown parameter", span);
            return;
        }
        let index = self.pass.embedded.len();
        self.charge(std::mem::size_of::<(String, SegmentParams, SourceSpan)>());
        self.pass
            .embedded
            .push((self.memory.current_segment.clone(), spec, span.clone()));
        if let Some(data) = self.previous.embedded.get(index).cloned() {
            self.emit_bytes(&data);
        }
    }

    #[inline(never)]
    fn exec_file_out(&mut self, params: &[(String, Expr)], span: &SourceSpan) {
        let p = self.eval_segment_params(params, ParameterContext::File);
        let Some(name) = p.name else {
            self.error_code(
                DiagnosticCode::MissingParameter,
                ".file directive requires a 'name' parameter",
                span,
            );
            return;
        };
        let format = p.format.unwrap_or_else(|| {
            if name.to_ascii_lowercase().ends_with(".bin") {
                OutputFormat::Bin
            } else {
                OutputFormat::Prg
            }
        });
        self.memory.file_outputs.push(FileOutSpec {
            imports: p.imports,
            name,
            segments: p.segments,
            format,
            rules: p.rules,
            span: span.clone(),
        });
    }

    #[inline(never)]
    fn exec_cpu(&mut self, selection: &Expr, span: &SourceSpan) {
        let ExprKind::Ident { name, root: false } = &selection.kind else {
            self.error_code(DiagnosticCode::Syntax, "CPU must be an identifier", span);
            return;
        };
        if let Some(cpu) = Cpu::named(name).filter(|cpu| !self.strict_kickass || *cpu != Cpu::Mega)
        {
            self.pass.cpu = cpu;
        } else {
            self.error_code(
                DiagnosticCode::Syntax,
                format!("Invalid CPU name '{name}'"),
                span,
            );
        }
    }

    fn exec_loop(
        &mut self,
        what: &str,
        cond: Option<&Expr>,
        steps: &[Expr],
        body: &[Stmt],
        span: &SourceSpan,
    ) {
        let loop_scope = self.names.current_scope;
        let outer_iteration = self.lines.iteration;
        let mut iterations = 0usize;
        let mut plan = None;
        while !self.stop_running() {
            if let Some(whole) = plan.as_mut().filter(|p: &&mut NumericLoop| p.is_whole) {
                match whole.run(self, &mut iterations) {
                    Outcome::Finished => break,
                    Outcome::Skipped => {}
                    Outcome::GaveUp => plan = None,
                }
            }
            self.lines.next_iteration();
            match cond.map_or(Some(true), |c| self.condition(c, true)) {
                Some(true) => {}
                Some(false) => break,
                None => {
                    self.skip_unresolved_condition();
                    break;
                }
            }
            iterations += 1;
            if iterations > MAX_LOOP_ITERATIONS {
                self.stop_pass(
                    format!("{what} loop runs more than {MAX_LOOP_ITERATIONS} iterations"),
                    span,
                );
                break;
            }
            self.tick();
            if self.stop_running() {
                break;
            }
            if iterations == numeric_loop::ITERATIONS_BEFORE_PLAN {
                plan = NumericLoop::prepare(self, cond, steps, body);
            }
            let has_run = plan
                .as_mut()
                .filter(|p| !p.is_whole)
                .is_some_and(|p| p.run(self, &mut 0) == Outcome::Finished);
            if !has_run {
                self.in_anon_scope(loop_scope, true, |ctx| ctx.exec_stmts(body));
            }
            if self.stop_running() {
                break;
            }
            for step in steps {
                self.eval_expr(step);
            }
        }
        self.lines.iteration = outer_iteration;
    }

    fn exec_enum(&mut self, entries: &[(Name, Option<Expr>)], span: &SourceSpan) {
        let mut next = (Some(0i64), false);
        for (name, expr) in entries {
            if let Some(e) = expr {
                let (v, forward) = self.eval_tracked(e);
                next = (self.number_from(&v, "An .enum value", &e.span), forward);
            }
            if let (Some(n), forward) = next {
                self.define_symbol(
                    (name, false),
                    Value::int(n),
                    SymbolKind::Constant,
                    forward,
                    span,
                );
                next.0 = Some(n + 1);
            }
        }
    }

    fn exec_import(
        &mut self,
        kind: ImportDataKind,
        path: &Expr,
        start: Option<&Expr>,
        length: Option<&Expr>,
        span: &SourceSpan,
    ) {
        let path = self.eval_expr(path);
        let start = match start {
            Some(e) => self.eval_number(e, "The .import start"),
            None => Some(0),
        };
        let length = match length {
            Some(e) => self.eval_number(e, "The .import length").map(Some),
            None => Some(None),
        };
        let (false, Some(start), Some(length)) = (path.is_unresolved(), start, length) else {
            return;
        };
        let Some(path) = self.checked_text(&path, span) else {
            return;
        };
        let resolved = self.resolve_asset_path(&path);
        let mut bytes = match self.vfs.read_bytes(&resolved) {
            Ok(bytes) => bytes,
            Err(e) => {
                self.error_code(DiagnosticCode::FileRead, e, span);
                return;
            }
        };
        if kind == ImportDataKind::C64 && bytes.len() >= 2 {
            bytes.drain(..2);
        }
        if kind == ImportDataKind::Text {
            bytes = self
                .memory
                .encoding
                .encode_str(&String::from_utf8_lossy(&bytes));
        }
        let rest = usize::try_from(start)
            .ok()
            .map(|s| bytes.get(s..).unwrap_or(&[]));
        let slice = match (rest, length.map(usize::try_from)) {
            (Some(rest), None) => Some(rest),
            (Some(rest), Some(Ok(len))) => rest.get(..len),
            _ => None,
        };
        match slice {
            Some(slice) => self.emit_bytes(slice),
            None => self.error_code(
                DiagnosticCode::ImportRange,
                format!(
                    "The .import range is outside the file ({} bytes)",
                    bytes.len()
                ),
                span,
            ),
        }
    }
}
