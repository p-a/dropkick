use super::*;

impl<'a> ExecCtx<'a> {
    pub(super) fn run_pass(&mut self, stmts: &[Stmt], phase: Phase) {
        self.reset_for_pass(phase);
        self.exec_stmts(stmts);
        self.finish_pass();
    }

    fn reset_for_pass(&mut self, phase: Phase) {
        // Save just the information needed for forward references and convergence.
        self.previous.defined_count = self.pass.convergence.defined_count;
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
        self.resolve_embedded_segments();
        for context::ContainerCheck {
            scope,
            name,
            old,
            span,
        } in std::mem::take(&mut self.pass.convergence.container_checks)
        {
            let change = self
                .names
                .scopes
                .get(scope)
                .and_then(|s| s.symbols.get(&name))
                .map_or(Change::Changed, |s| old.change_from(&s.value));
            self.record_change(change, &name, &span);
        }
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
