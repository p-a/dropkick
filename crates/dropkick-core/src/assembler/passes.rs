use super::*;

impl<'a> ExecCtx<'a> {
    /// Run the program until its symbols settle, and then for the result. Returns false if a
    /// resource limit stopped it before that.
    pub(super) fn run_passes(&mut self, stmts: &[Stmt], max_passes: usize, can_try: bool) -> bool {
        // Repeat until a pass gives the same symbols as the one before it
        for _ in 0..max_passes {
            // The first pass has nothing to agree with
            let phase = if can_try && self.pass.number > 0 {
                Phase::Trial
            } else {
                Phase::Resolve
            };
            self.run_pass(stmts, phase);
            if self.budget.fatal {
                return false;
            }
            if !self.pass.convergence.changed {
                break;
            }
        }
        // Final output pass (emits diagnostics, .print, .assert, .asserterror)
        if self.pass.phase != Phase::Emit {
            self.run_pass(stmts, Phase::Emit);
        }
        true
    }

    fn run_pass(&mut self, stmts: &[Stmt], phase: Phase) {
        self.reset_for_pass(phase);
        self.exec_stmts(stmts);
        self.finish_pass();
        if phase == Phase::Trial {
            self.finish_trial();
        }
    }

    /// Require a separate final pass if this one is a trial.
    pub(super) fn reject_trial(&mut self) {
        if self.pass.phase == Phase::Trial {
            self.pass.trial_failed = true;
        }
    }

    /// Whether this pass records output for the result.
    pub(super) fn is_recording(&self) -> bool {
        match self.pass.phase {
            Phase::Emit => true,
            Phase::Trial => !self.pass.trial_failed,
            Phase::Bootstrap | Phase::Resolve => false,
        }
    }

    /// Whether this pass agrees with the one before it, as far as it has come.
    fn is_settled(&self) -> bool {
        !self.pass.convergence.changed
            && self.pass.convergence.unresolved == 0
            && self.took_same_path()
    }

    /// On another path a name or a numbered scope of the previous pass may have been in use that
    /// is not there any more.
    fn took_same_path(&self) -> bool {
        self.pass.path == self.previous.path
            && self.pass.anon_scope_seq == self.previous.anon_scope_seq
            && self.names.scopes.count() == self.previous.scope_count
    }

    /// Turn a trial into the final pass, or leave everything as a `Resolve` pass would.
    fn finish_trial(&mut self) {
        if self.is_settled() && !self.pass.trial_failed && !self.pass.aborted && !self.budget.fatal
        {
            self.pass.phase = Phase::Emit;
            self.budget.keep_trial();
            return;
        }
        self.discard_trial_logs();
        self.messages.warnings.clear();
        self.lines.discard();
    }

    pub(super) fn discard_trial_logs(&mut self) {
        self.messages.logs.clear();
        self.budget.discard_trial();
    }

    fn reset_for_pass(&mut self, phase: Phase) {
        // Save just the information needed for forward references and convergence.
        self.previous.defined_count = self.pass.convergence.defined_count;
        self.previous.path = self.pass.path;
        self.previous.anon_scope_seq = self.pass.anon_scope_seq;
        self.previous.scope_count = self.names.scopes.count();
        self.previous.multilabels = std::mem::take(&mut self.pass.multilabels);
        self.pass = context::PassState {
            number: self.pass.number + 1,
            phase,
            cpu: self.initial_cpu,
            random: random::Random::new(self.seed),
            ..Default::default()
        };
        self.names.begin_pass(self.pass.number);
        let vars = HashData::new();
        for (key, value) in &self.cmd_line_vars {
            vars.put(key.clone(), Value::text(value.as_str()));
        }
        self.containers.track_hash(&vars);
        self.names.scopes[ScopeId::ROOT].symbols.insert(
            Name::new("cmdLineVars"),
            Symbol::built_in(Value::Hashtable(vars)),
        );
        self.memory.begin_pass();
        self.budget.begin_pass();
        if phase == Phase::Emit {
            if !self.strict_kickass {
                self.messages.logs.clear();
            }
            self.messages.early_logs = self.messages.logs.len();
        }
    }

    /// Compare what this pass produced with the previous pass. When nothing changed,
    /// another pass would give the same result again.
    fn finish_pass(&mut self) {
        self.memory.flush_active_segment();
        if self.pass.multilabels != self.previous.multilabels
            || self.pass.convergence.defined_count != self.previous.defined_count
        {
            self.pass.convergence.changed = true;
        }
        let ends: HashMap<String, u32> = self
            .memory
            .segments
            .iter()
            .map(|(name, seg)| (name.clone(), seg.pc))
            .collect();
        if self.previous.uses_start_after && ends != self.previous.segment_ends {
            self.pass.convergence.changed = true;
        }
        self.previous.segment_ends = ends;
        if !self.is_settled() {
            // Before segments are copied, so that their line tables are not
            self.reject_trial();
        }
        self.resolve_embedded_segments();
        self.pass.hidden_changes |= !self.took_same_path();
        for context::ContainerCheck {
            scope,
            name,
            old,
            at_definition,
            span,
        } in std::mem::take(&mut self.pass.convergence.container_checks)
        {
            let new = self
                .names
                .scopes
                .get(scope)
                .and_then(|s| s.symbols.get(&name))
                .map(|s| &s.value);
            let change = match (at_definition, new) {
                (None, Some(new)) => old.change_from(new),
                (Some(defined), Some(new)) => match (defined, old.is_same_matrix(new)) {
                    (Change::Unchanged, is_same) => {
                        if !is_same {
                            // Settled, but the script filled it differently
                            self.reject_trial();
                        }
                        Change::Unchanged
                    }
                    (_, true) if !self.pass.hidden_changes => Change::Unchanged,
                    (defined, _) => defined,
                },
                (_, None) => Change::Changed,
            };
            self.record_change(change, &name, &span);
        }
        // Internal convergence checks may continue after forward references settle.
        if self.pass.convergence.unresolved == 0 {
            self.messages.prints_settled = true;
        }
    }

    /// The output is only right if the final pass agrees with the pass before it.
    pub(super) fn report_unsettled(&mut self, max_passes: usize) {
        if self.pass.convergence.changed {
            let (what, span) = match self.pass.convergence.first_changed.take() {
                Some((name, span)) => (format!("'{name}' keeps changing"), span),
                None => (
                    "the addresses keep changing".to_string(),
                    self.lines.stmt_span.clone(),
                ),
            };
            self.error_code(
                DiagnosticCode::NonConvergent,
                format!(
                    "The program did not settle after {max_passes} passes: {what}. \
                     Something depends on its own size or address"
                ),
                &span,
            );
        } else if self.pass.convergence.unresolved > 0 {
            let span = self.lines.stmt_span.clone();
            self.error_code(
                DiagnosticCode::UnknownSymbol,
                "The program contains a value that cannot be resolved",
                &span,
            );
        }
    }

    pub(super) fn record_change(&mut self, change: Change, name: &str, span: &SourceSpan) {
        match change {
            Change::Unchanged => (),
            Change::Changed => self.mark_changed(name, span),
            Change::LimitExceeded => self.error_code(
                DiagnosticCode::ResourceLimit,
                format!("Comparison limit exceeded while checking symbol '{name}' across passes"),
                span,
            ),
        }
    }

    pub(super) fn mark_changed(&mut self, name: &str, span: &SourceSpan) {
        self.pass.convergence.changed = true;
        if self.pass.convergence.first_changed.is_none() {
            self.pass.convergence.first_changed = Some((name.to_string(), span.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lexer::lex_source, MemoryFileProvider};

    /// How many passes a program takes, and whether the last one is a final pass.
    fn passes(source: &str) -> (usize, bool) {
        let mut files = MemoryFileProvider::new();
        files.add_text("main.asm", source);
        let mut errors = Vec::new();
        let items = Preprocessor::new(&files, vec![], vec![]).process_file("main.asm");
        let mut parser = Parser::new(lex_source(&items, &mut errors, false));
        let stmts = parser.parse_program();
        assert!(errors.is_empty() && parser.diagnostics.is_empty());
        let mut host = NoopPluginHost;
        let mut ctx = ExecCtx::new(&files, &mut host, "main.asm", vec![]);
        ctx.run_passes(&stmts, 20, true);
        (ctx.pass.number, ctx.pass.phase == Phase::Emit)
    }

    #[test]
    fn a_settled_trial_is_the_final_pass() {
        assert_eq!(passes(".const a = 1\n.byte a\n.print a"), (2, true));
        assert_eq!(passes("jmp end\nnop\nend: rts"), (2, true));
        assert_eq!(passes(".assert \"z\", { nop }, { nop }\nend:"), (2, true));
    }

    #[test]
    fn other_trials_are_repeated() {
        // The second pass still learns something
        assert_eq!(
            passes(".label a = b\n.label b = c\n.label c = 1"),
            (4, true)
        );
        // Errors are only reported by a real final pass
        assert_eq!(passes("end: .error \"x\""), (3, true));
        assert_eq!(
            passes("end: .asserterror \"x\", { .error \"y\" }"),
            (3, true)
        );
        assert_eq!(passes("end: .byte missing"), (3, true));
        assert_eq!(passes("end: .assert \"x\", 1, 2"), (3, true));
    }
}
