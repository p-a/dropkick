use super::*;

impl<'a> ExecCtx<'a> {
    /// Report an error. Earlier passes work with incomplete information, so only the final
    /// pass records it.
    pub(super) fn error_code(
        &mut self,
        code: DiagnosticCode,
        msg: impl Into<String>,
        span: &SourceSpan,
    ) {
        self.reject_trial();
        if self.is_recording() {
            self.record(Diagnostic::error(msg, span.clone()).with_code(code));
        }
    }

    /// Report an error in an expression. The result counts as unresolved, so whatever uses it
    /// does not report the same problem again.
    pub(super) fn fail_code(
        &mut self,
        code: DiagnosticCode,
        msg: impl Into<String>,
        span: &SourceSpan,
    ) -> Value {
        self.error_code(code, msg, span);
        Value::Unresolved
    }

    fn record(&mut self, mut diagnostic: Diagnostic) {
        // Preserve the primary location and code for editors. The trace travels
        // with the message through the existing CLI and WASM diagnostics.
        for site in self.pass.call_sites.iter().rev() {
            if diagnostic.message.len() >= MAX_MESSAGE_LEN {
                break;
            }
            diagnostic.message.push_str(&format!("\ncalled at {site}"));
        }
        if let Some((end, _)) = diagnostic.message.char_indices().nth(MAX_MESSAGE_LEN) {
            diagnostic.message.truncate(end);
            diagnostic.message.push_str("...");
        }
        if self.messages.errors.contains(&diagnostic) {
            return;
        }
        if self.messages.errors.len() >= MAX_DIAGNOSTICS {
            self.pass.aborted = true;
            return;
        }
        self.messages.errors.push(diagnostic);
    }

    /// Stop assembling because a resource limit was hit. No later pass is run.
    pub(super) fn fatal(&mut self, msg: impl Into<String>) {
        if !self.budget.fatal {
            self.budget.fatal = true;
            self.messages.errors.push(
                Diagnostic::error(msg, self.lines.stmt_span.clone())
                    .with_code(DiagnosticCode::ResourceLimit),
            );
        }
        self.pass.aborted = true;
    }

    /// Stop this pass. Unlike `fatal`, another pass may still succeed: in an early pass the
    /// cause can be a label that does not have its final value yet.
    pub(super) fn stop_pass(&mut self, msg: impl Into<String>, span: &SourceSpan) {
        self.error_code(DiagnosticCode::ResourceLimit, msg, span);
        self.pass.aborted = true;
    }

    /// A condition cannot be evaluated yet. Inside a function that makes the result unknown;
    /// running on could recurse without end.
    pub(super) fn skip_unresolved_condition(&mut self) {
        self.pass.convergence.unresolved += 1;
        if self.pass.function_depth > 0 {
            self.pass.return_value = Some(Value::Unresolved);
        }
    }

    /// Count one loop iteration or call.
    pub(super) fn tick(&mut self) {
        if !self.budget.tick() {
            self.fatal(format!(
                "Program runs more than {MAX_PASS_ITERATIONS} loop iterations and calls"
            ));
        }
    }

    /// Count memory that stays in use until the end of the pass.
    pub(super) fn charge(&mut self, bytes: usize) {
        self.budget.charge_pass(bytes);
        self.check_memory();
    }

    /// Count memory that only this trial's record needs.
    pub(super) fn charge_trial(&mut self, bytes: usize) {
        if !self.pass.trial_failed {
            self.budget.charge_trial(bytes);
            self.check_memory();
        }
    }

    pub(super) fn check_memory(&mut self) {
        if self.budget.exceeds_memory_limit() {
            if self.budget.has_trial() {
                // Without the record the program may fit, as in any other early pass
                self.pass.trial_failed = true;
                self.discard_trial_logs();
                return self.check_memory();
            }
            self.fatal(format!(
                "Program uses more than {} MiB of memory",
                MAX_MEMORY / (1024 * 1024)
            ));
        }
    }

    pub(super) fn text_units(&mut self, units: Vec<u16>, span: &SourceSpan) -> Value {
        let text = crate::value::Text::from_units(units);
        if text.len() > MAX_STRING_LEN {
            return self.string_too_long(span);
        }
        self.check_memory();
        Value::String(text)
    }
    pub(super) fn new_string(&mut self, s: String, span: &SourceSpan) -> Value {
        if s.len() > MAX_STRING_LEN {
            return self.string_too_long(span);
        }
        self.text(s)
    }

    pub(super) fn text(&mut self, s: String) -> Value {
        let value = Value::text(s);
        self.check_memory();
        value
    }

    /// Count memory that stays in use until the end of the build.
    pub(super) fn charge_cache(&mut self, bytes: usize) {
        self.budget.charge_cache(bytes);
        self.check_memory();
    }

    pub(super) fn string_too_long(&mut self, span: &SourceSpan) -> Value {
        self.fail_code(
            DiagnosticCode::ResourceLimit,
            format!("String is longer than {MAX_STRING_LEN} bytes"),
            span,
        )
    }

    pub(super) fn stop_running(&self) -> bool {
        self.pass.return_value.is_some() || self.pass.aborted
    }
}
