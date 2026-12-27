use super::*;

/// A preceding .label already has a value. An inline call label receives the PC.
#[derive(Clone, Copy)]
pub(super) struct CallLabel<'a> {
    name: &'a str,
    root: bool,
    define: bool,
}

impl<'a> CallLabel<'a> {
    pub(super) fn for_call(
        inline: &'a Option<(String, bool)>,
        previous: Option<(&'a str, bool)>,
    ) -> Option<Self> {
        if let Some((name, root)) = inline {
            Some(Self {
                name,
                root: *root,
                define: true,
            })
        } else {
            previous.map(|(name, root)| Self {
                name,
                root,
                define: false,
            })
        }
    }
}

impl<'a> ExecCtx<'a> {
    pub(super) fn exec_macro_call(
        &mut self,
        label: Option<CallLabel<'_>>,
        name: &Expr,
        args: &[Expr],
        span: &SourceSpan,
    ) {
        let (display, found) = match &name.kind {
            ExprKind::Ident { name, root } => (
                name,
                self.lookup_routine(RoutineKind::Macro, name, *root, None),
            ),
            ExprKind::Member { object, field } => (
                field,
                self.try_resolve_scope_chain(object)
                    .and_then(|id| self.routine_in(id, RoutineKind::Macro, field, None)),
            ),
            _ => {
                self.error_code(DiagnosticCode::UnknownMacro, "Invalid macro name", span);
                return;
            }
        };
        match found {
            Some(m) => self.call_macro(label, display, &m, args, &name.span),
            None => {
                self.pass.convergence.unresolved += 1;
                self.error_code(
                    DiagnosticCode::UnknownMacro,
                    format!("Unknown macro '{display}'"),
                    span,
                );
            }
        }
    }

    pub(super) fn call_macro(
        &mut self,
        label: Option<CallLabel<'_>>,
        name: &str,
        routine: &Routine,
        args: &[Expr],
        span: &SourceSpan,
    ) {
        if args.len() != routine.params.len() {
            self.error_code(
                DiagnosticCode::InvalidArgumentCount,
                format!(
                    "Macro '{name}' expects {} argument(s), found {}",
                    routine.params.len(),
                    args.len()
                ),
                span,
            );
            return;
        }
        let args = args
            .iter()
            .map(|a| {
                let (v, forward) = self.eval_tracked(a);
                Variable::new(v, forward)
            })
            .collect();
        self.call_body(label, routine, args, span);
    }

    pub(super) fn exec_pseudo_command(
        &mut self,
        label: Option<CallLabel<'_>>,
        name: &str,
        routine: &Routine,
        args: &[CmdArgAst],
        span: &SourceSpan,
    ) {
        if args.len() > routine.params.len() {
            self.error_code(
                DiagnosticCode::InvalidArgumentCount,
                format!(
                    "Pseudocommand '{name}' takes at most {} argument(s), found {}",
                    routine.params.len(),
                    args.len()
                ),
                span,
            );
            return;
        }
        let mut values: Vec<Variable> = args.iter().map(|a| self.eval_cmd_arg(a)).collect();
        values.resize_with(routine.params.len(), || {
            Variable::new(
                Value::CmdArg {
                    arg_type: at::NONE,
                    value: Box::new(Value::int(0)),
                },
                false,
            )
        });
        self.call_body(label, routine, values, span);
    }

    /// Run a macro or pseudocommand body in a scope of its own, named after the call's label.
    fn call_body(
        &mut self,
        label: Option<CallLabel<'_>>,
        routine: &Routine,
        args: Vec<Variable>,
        span: &SourceSpan,
    ) {
        if self.pass.call_sites.len() >= MAX_CALL_DEPTH {
            self.stop_pass(
                format!("Maximum macro/function recursion depth ({MAX_CALL_DEPTH}) exceeded"),
                span,
            );
            return;
        }
        self.tick();
        self.pass.call_sites.push(span.clone());
        let outer_call = self.lines.cur_call;
        if self.pass.phase == Phase::Emit && self.memory.output.capture.is_none() {
            self.lines.enter_call(span);
        }
        let body = |ctx: &mut Self| {
            for (param, var) in routine.params.iter().zip(args) {
                ctx.declare_var(ctx.names.current_scope, param, var, span);
            }
            ctx.exec_stmts(&routine.body);
        };
        if let Some(CallLabel { name, root, define }) = label {
            if define {
                // The label starts the statement. A call trace points to the
                // macro name, which can even be on the next line.
                let label_span = self.lines.stmt_span.clone();
                self.define_label((name, root), &label_span);
            }
            let owner = if root {
                ScopeId::ROOT
            } else {
                self.names.current_scope
            };
            let scope = self.named_scope(owner, name, routine.def_scope);
            self.names.scopes[scope].hide_locals = self.strict_kickass;
            self.in_scope(scope, body);
        } else {
            self.in_anon_scope(routine.def_scope, false, body);
        }
        self.pass.call_sites.pop();
        self.lines.cur_call = outer_call;
    }
}
