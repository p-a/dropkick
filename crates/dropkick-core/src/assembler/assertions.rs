//! Pass-aware script output and assertion reporting.
use super::*;

fn describe_block((address, bytes): &(u32, Vec<u8>)) -> String {
    let data = bytes
        .iter()
        .take(MAX_MESSAGE_LEN / 3)
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(",");
    format!("{address:04x}:{data}")
}

impl ExecCtx<'_> {
    fn report_line(&mut self, line: String) {
        // Early print output survives pass resets and must count against the build budget.
        let bytes = std::mem::size_of::<String>() + line.len();
        if self.pass.phase == Phase::Trial {
            self.charge_trial(bytes);
        } else {
            self.charge_cache(bytes);
        }
        if !self.pass.trial_failed && !self.budget.fatal {
            self.messages.logs.push(line);
        }
    }

    pub(super) fn exec_print(&mut self, expr: &Expr, now: bool) {
        // Expressions may mutate script state even in passes that don't print.
        let value = self.eval_expr(expr);
        let early = self.strict_kickass && now;
        // Resolution diagnostics are transient. Recheck conversion on the
        // final pass without repeating the early log line.
        if early && self.pass.phase == Phase::Emit {
            self.script_text(&value, &expr.span);
            return;
        }
        if early {
            if self.pass.phase != Phase::Resolve || self.messages.prints_settled {
                return;
            }
        } else if !self.is_recording() {
            return;
        }
        if value.is_unresolved() && early {
            self.pass.convergence.unresolved += 1;
            let string = matches!(&expr.kind,ExprKind::Binary{op:BinaryOp::Add,left,..} if matches!(left.kind,ExprKind::StringLit(_)));
            self.report_line(
                if string {
                    "<<Invalid String>>"
                } else {
                    "<<Invalid Number>>"
                }
                .into(),
            );
        } else {
            let line = self.script_text(&value, &expr.span);
            self.report_line(line);
        }
    }

    pub(super) fn finish_reports(&mut self) {
        if !self.strict_kickass {
            return;
        }
        if self
            .messages
            .errors
            .iter()
            .any(|d| d.code == DiagnosticCode::UserError)
        {
            self.messages.logs.truncate(self.messages.early_logs);
            return;
        }
        let (total, failed) = (self.messages.checks, self.messages.failed_checks);
        if total > 0 {
            let status = if failed == 0 { "failed" } else { "FAILED!" };
            self.report_line(format!("Made {total} asserts , {failed} {status}"));
        }
    }

    fn check_result(&mut self, passed: bool, line: String, span: &SourceSpan, name: String) {
        if let Some(list) = self
            .lines
            .listing
            .as_mut()
            .filter(|l| l.collect_tests && !self.pass.expects_error)
        {
            if list.checks.len() >= 65536 {
                self.error_code(
                    DiagnosticCode::AssertionFailed,
                    "Too many test results",
                    span,
                );
            } else {
                list.checks.push((
                    span.clone(),
                    name.chars().take(256).collect(),
                    passed,
                    line.chars().take(1024).collect(),
                ));
            }
            return;
        }
        if !self.strict_kickass {
            if !passed {
                self.error_code(DiagnosticCode::AssertionFailed, line, span);
            }
            return;
        }
        self.messages.checks += 1;
        if !passed {
            self.messages.failed_checks += 1;
            if self.messages.warnings.len() < MAX_DIAGNOSTICS {
                let warning = Diagnostic::warning(
                    line.chars().take(MAX_MESSAGE_LEN).collect::<String>(),
                    span.clone(),
                )
                .with_code(DiagnosticCode::AssertionFailed);
                self.messages.warnings.push(warning);
            }
        }
        if !self.pass.expects_error {
            self.report_line(line);
        }
    }

    pub(super) fn exec_assert(
        &mut self,
        msg: &Expr,
        actual: &AssertTarget,
        expected: &AssertTarget,
        span: &SourceSpan,
    ) {
        let m = self.eval_text(msg);
        let (passed, line) = match (actual, expected) {
            (AssertTarget::Expr(ae), AssertTarget::Expr(ee)) => {
                let a = self.eval_expr(ae);
                let e = self.eval_expr(ee);
                if !self.is_recording() || a.is_unresolved() || e.is_unresolved() {
                    return;
                }
                let passed = a.eq_val(&e);
                let (a, e) = (
                    self.script_text(&a, &ae.span),
                    self.script_text(&e, &ee.span),
                );
                if passed && !self.strict_kickass {
                    return self.check_result(true, String::new(), span, m);
                }
                let line = if self.strict_kickass {
                    let suffix = if passed {
                        ""
                    } else {
                        " -- ERROR IN ASSERTION!!!"
                    };
                    format!("{m}={a} ({e}){suffix}")
                } else {
                    format!("Assert failed ({m}): got {a}, expected {e}")
                };
                (passed, line)
            }
            (AssertTarget::Block(ab), AssertTarget::Block(eb)) => {
                let a = self.capture_assert_block(ab);
                let e = self.capture_assert_block(eb);
                if !self.is_recording() {
                    return;
                }
                let passed = if self.strict_kickass {
                    a == e
                } else {
                    a.1 == e.1
                };
                if passed && !self.strict_kickass {
                    return self.check_result(true, String::new(), span, m);
                }
                let line = if !self.strict_kickass {
                    format!(
                        "Assert failed ({m}): got {:02x?}, expected {:02x?}",
                        a.1, e.1
                    )
                } else if passed {
                    format!("{m} -- OK. | {}", describe_block(&a))
                } else {
                    format!(
                        "{m} -- FAILED! | {}  -- {}",
                        describe_block(&a),
                        describe_block(&e)
                    )
                };
                (passed, line)
            }
            _ => {
                return self.error_code(
                    DiagnosticCode::AssertionFailed,
                    format!("Assert ({m}) cannot mix expression and code block"),
                    span,
                )
            }
        };
        self.check_result(passed, line, span, m);
    }

    pub(super) fn exec_assert_error(
        &mut self,
        msg: &Expr,
        target: &AssertTarget,
        span: &SourceSpan,
    ) {
        let m = self.eval_text(msg);
        let errors = self.with_expected_error(|ctx| match target {
            AssertTarget::Expr(expr) => {
                ctx.eval_expr(expr);
            }
            AssertTarget::Block(stmts) => {
                ctx.capture_assert_block(stmts);
            }
        });
        if self.budget.fatal {
            self.messages.errors.extend(errors);
            return;
        }
        if !self.is_recording() {
            return;
        }
        let line = match errors.first() {
            Some(err) if self.strict_kickass => format!("{m} -- OK. | {}", err.message),
            Some(_) => return self.check_result(true, String::new(), span, m),
            None if self.strict_kickass && matches!(target, AssertTarget::Block(_)) => {
                format!("{m} -- FAILED!")
            }
            None if self.strict_kickass => format!("{m} -- ERROR IN ASSERTION!"),
            None => format!("AssertError failed ({m}): target did not produce an error"),
        };
        self.check_result(!errors.is_empty(), line, span, m);
    }

    /// Restore the caller's diagnostics and convergence even if the body aborts.
    /// Fatal resource errors always escape the assertion.
    fn with_expected_error(&mut self, run: impl FnOnce(&mut Self)) -> Vec<Diagnostic> {
        // Changes in the body are not reported, but they can change its outcome
        self.reject_trial();
        let errors = std::mem::take(&mut self.messages.errors);
        let convergence = std::mem::take(&mut self.pass.convergence);
        let aborted = std::mem::take(&mut self.pass.aborted);
        let expects_error = std::mem::replace(&mut self.pass.expects_error, true);
        run(self);
        self.pass.expects_error = expects_error;
        self.pass.aborted = aborted || self.budget.fatal;
        let inner = std::mem::replace(&mut self.pass.convergence, convergence);
        self.pass.hidden_changes |= inner.changed || !inner.container_checks.is_empty();
        std::mem::replace(&mut self.messages.errors, errors)
    }
}
