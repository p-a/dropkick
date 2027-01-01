use super::stdlib::is_builtin;
use super::*;
use std::borrow::Cow;

/// Longer argument lists are not kept for later calls.
const MAX_KEPT_ARGUMENTS: usize = 8;

impl<'a> ExecCtx<'a> {
    /// Side-effecting operations must not use a substitute path or key on failure.
    pub(super) fn checked_text(&mut self, value: &Value, span: &SourceSpan) -> Option<String> {
        value
            .try_script_string()
            .map_err(|message| self.error_code(DiagnosticCode::TypeMismatch, message, span))
            .ok()
    }

    /// Like `checked_text`, without a copy of a value that is a text already.
    pub(super) fn key_text<'v>(
        &mut self,
        value: &'v Value,
        span: &SourceSpan,
    ) -> Option<Cow<'v, str>> {
        match value {
            Value::String(text) => Some(Cow::Borrowed(text)),
            _ => self.checked_text(value, span).map(Cow::Owned),
        }
    }

    pub(super) fn script_text(&mut self, value: &Value, span: &SourceSpan) -> String {
        self.checked_text(value, span).unwrap_or_default()
    }

    pub(super) fn eval_text(&mut self, expr: &Expr) -> String {
        let value = self.eval_expr(expr);
        self.script_text(&value, &expr.span)
    }

    pub(super) fn condition(&mut self, expr: &Expr, first_pass: bool) -> Option<bool> {
        let (value, forward) = self.eval_tracked(expr);
        if self.strict_kickass && first_pass && forward {
            self.error_code(
                DiagnosticCode::Syntax,
                "Condition must be known on the first pass",
                &expr.span,
            );
            return None;
        }
        self.boolean(&value, &expr.span)
    }
    fn boolean(&mut self, value: &Value, span: &SourceSpan) -> Option<bool> {
        if self.strict_kickass && !value.is_unresolved() && !matches!(value, Value::Bool(_)) {
            self.error_code(
                DiagnosticCode::TypeMismatch,
                "Expected a boolean condition",
                span,
            );
            return None;
        }
        value.is_truthy()
    }
    /// Evaluate an expression that must be a number. Reports anything else as an error;
    /// `None` means the caller has no usable value in this pass.
    pub(super) fn eval_number(&mut self, expr: &Expr, what: &str) -> Option<i64> {
        let v = self.eval_expr(expr);
        self.number_from(&v, what, &expr.span)
    }

    pub(super) fn number_from(&mut self, v: &Value, what: &str, span: &SourceSpan) -> Option<i64> {
        if v.is_unresolved() {
            self.pass.convergence.unresolved += 1;
            return None;
        }
        let n = v.as_i64();
        if n.is_none() {
            self.error_code(
                DiagnosticCode::TypeMismatch,
                format!("{what} must be a number, found {}", v.type_name()),
                span,
            );
        }
        n
    }

    pub(super) fn eval_address(&mut self, expr: &Expr, what: &str) -> Option<u32> {
        let n = self.eval_number(expr, what)?;
        self.address_from(n, what, &expr.span)
    }

    pub(super) fn address_from(&mut self, n: i64, what: &str, span: &SourceSpan) -> Option<u32> {
        if (0..=MAX_ADDRESS).contains(&n) {
            Some(n as u32)
        } else {
            self.error_code(
                DiagnosticCode::InvalidAddress,
                format!("{what} must be between 0 and ${MAX_ADDRESS:x}, found {n}"),
                span,
            );
            None
        }
    }

    /// Evaluate an expression and tell whether it depends on a forward reference.
    pub(super) fn eval_tracked(&mut self, expr: &Expr) -> (Value, bool) {
        let outer = std::mem::take(&mut self.pass.forward);
        let value = self.eval_expr(expr);
        let forward = self.pass.forward;
        self.pass.forward |= outer;
        (value, forward)
    }

    /// Evaluate a call argument, which may end up inside a container.
    fn eval_arg(&mut self, expr: &Expr) -> Value {
        let (value, forward) = self.eval_tracked(expr);
        wrap_forward(value, forward)
    }

    /// Unwrap a container element, noting whether it depends on a forward reference.
    pub(super) fn read_element(&mut self, value: Value) -> Value {
        match value {
            Value::Forward(inner) => {
                self.pass.forward = true;
                *inner
            }
            value => value,
        }
    }

    pub(super) fn eval_expr(&mut self, expr: &Expr) -> Value {
        match &expr.kind {
            ExprKind::Int(v) => Value::Number(*v as f64),
            ExprKind::Float(v) => Value::Number(*v),
            ExprKind::StringLit(s) => self.text(s.clone()),
            ExprKind::CharLit(c) => {
                Value::character(c.encode_utf16(&mut [0; 2])[0], self.memory.encoding)
            }
            ExprKind::Bool(b) => Value::Bool(*b),
            ExprKind::Pc => Value::int(
                self.pass
                    .data_pc
                    .unwrap_or_else(|| self.memory.logical_pc()),
            ),
            ExprKind::Ident { name, root } => match self.lookup_value(name, *root) {
                Some(v) => v,
                None => self.fail_code(
                    DiagnosticCode::UnknownSymbol,
                    format!("Unknown symbol '{name}'"),
                    &expr.span,
                ),
            },
            ExprKind::MultiLabelRef { name, offset } => {
                self.eval_multilabel(name, *offset, &expr.span)
            }
            _ => {
                if self.pass.aborted {
                    return Value::Unresolved;
                }
                if self.pass.eval_depth >= MAX_EVAL_DEPTH {
                    self.fatal("Statements and expressions are nested too deeply");
                    return Value::Unresolved;
                }
                self.pass.eval_depth += 1;
                let value = with_stack(|| self.eval_compound(expr));
                self.pass.eval_depth -= 1;
                value
            }
        }
    }

    fn eval_compound(&mut self, expr: &Expr) -> Value {
        match &expr.kind {
            ExprKind::Unary { op, expr: inner } => {
                let v = self.eval_expr(inner);
                self.eval_unary(*op, v, &expr.span)
            }
            ExprKind::Binary { op, left, right } => {
                let lv = self.eval_expr(left);
                // Short-circuit logical ops
                match (
                    op,
                    if matches!(op, BinaryOp::LogAnd | BinaryOp::LogOr) {
                        self.boolean(&lv, &left.span)
                    } else {
                        None
                    },
                ) {
                    (BinaryOp::LogAnd | BinaryOp::LogOr, None) => return Value::Unresolved,
                    (BinaryOp::LogAnd, Some(false)) => return Value::Bool(false),
                    (BinaryOp::LogOr, Some(true)) => return Value::Bool(true),
                    _ => {}
                }
                let rv = self.eval_expr(right);
                self.eval_binary(*op, lv, rv, &expr.span)
            }
            ExprKind::Ternary {
                cond,
                then_expr,
                else_expr,
            } => match self.condition(cond, false) {
                Some(true) => self.eval_expr(then_expr),
                Some(false) => self.eval_expr(else_expr),
                None => Value::Unresolved,
            },
            ExprKind::Assign { op, target, value } => {
                self.eval_assign(*op, target, value, &expr.span)
            }
            ExprKind::IncDec {
                target,
                inc,
                prefix,
            } => self.eval_inc_dec(target, *inc, *prefix, &expr.span),
            ExprKind::Member { object, field } => {
                // Walk arbitrarily deep scope chains (`outer.inner.leaf`) where intermediate
                // scopes may also be numeric labels!
                let obj = match self.try_resolve_scope_chain(object) {
                    Some(scope) => self.scope_ref(scope),
                    None => self.eval_expr(object),
                };
                self.eval_member(&obj, field, &expr.span)
            }
            ExprKind::Call { callee, args } => self.eval_call(callee, args, &expr.span),
            // Leaves are handled by `eval_expr`
            _ => self.eval_expr(expr),
        }
    }

    fn eval_multilabel(&mut self, name: &str, offset: i32, span: &SourceSpan) -> Value {
        let want = offset.unsigned_abs() as usize - 1;
        let is_match = |e: &&MultiLabelEntry, scope: ScopeId| e.scope == scope && e.name == name;
        let mut scope_opt = Some(self.multilabel_owner_scope(self.names.current_scope));
        while let Some(scope) = scope_opt {
            let found = if offset < 0 {
                self.pass
                    .multilabels
                    .iter()
                    .rev()
                    .filter(|e| is_match(e, scope))
                    .nth(want)
            } else {
                self.previous
                    .multilabels
                    .get(self.pass.multilabels.len()..)
                    .unwrap_or_default()
                    .iter()
                    .filter(|e| is_match(e, scope))
                    .nth(want)
            };
            if let Some(entry) = found {
                let pc = entry.pc;
                self.pass.forward |= offset > 0;
                self.pass.dependencies.later |= offset > 0;
                return Value::int(pc);
            }
            scope_opt = self.names.scopes[scope]
                .parent
                .map(|p| self.multilabel_owner_scope(p));
        }
        let direction = if offset < 0 { "backward" } else { "forward" };
        self.fail_code(
            DiagnosticCode::UnknownSymbol,
            format!("Unresolved {direction} multi-label '!{name}'"),
            span,
        )
    }

    fn eval_unary(&mut self, op: UnaryOp, v: Value, span: &SourceSpan) -> Value {
        if v.is_unresolved() {
            return Value::Unresolved;
        }
        let result = match op {
            UnaryOp::Neg => v.as_f64().map(|n| Value::Number(-n)),
            UnaryOp::Pos => v.as_f64().map(Value::Number),
            UnaryOp::BitNot => v.as_i64().map(|n| Value::int(!n)),
            UnaryOp::LogNot => self.boolean(&v, span).map(|b| Value::Bool(!b)),
            UnaryOp::LowByte => v.as_i64().map(|n| Value::int(n & 0xff)),
            UnaryOp::HighByte => v.as_i64().map(|n| Value::int((n >> 8) & 0xff)),
        };
        result.unwrap_or_else(|| {
            let symbol = match op {
                UnaryOp::Neg => "-",
                UnaryOp::Pos => "+",
                UnaryOp::BitNot => "~",
                UnaryOp::LogNot => "!",
                UnaryOp::LowByte => "<",
                UnaryOp::HighByte => ">",
            };
            self.fail_code(
                DiagnosticCode::TypeMismatch,
                format!("Cannot apply '{symbol}' to {}", v.type_name()),
                span,
            )
        })
    }

    fn eval_binary(&mut self, op: BinaryOp, lv: Value, rv: Value, span: &SourceSpan) -> Value {
        if lv.is_unresolved() || rv.is_unresolved() {
            return Value::Unresolved;
        }
        match op {
            BinaryOp::Eq | BinaryOp::Ne => {
                use crate::value::Change;
                let result = lv.script_compare(&rv);
                if result == Change::LimitExceeded {
                    self.fatal("Comparison exceeds resource limit");
                    return Value::Null;
                }
                return Value::Bool((result == Change::Unchanged) == matches!(op, BinaryOp::Eq));
            }
            // The left side did not decide the result, so the right side does
            BinaryOp::LogAnd | BinaryOp::LogOr => {
                return self
                    .boolean(&rv, span)
                    .map_or(Value::Unresolved, Value::Bool)
            }
            BinaryOp::Add if matches!(lv, Value::String(_)) || matches!(rv, Value::String(_)) => {
                let text_len = |v: &Value| match v {
                    Value::String(s) => s.len(),
                    _ => 0,
                };
                if text_len(&lv) + text_len(&rv) > MAX_STRING_LEN {
                    return self.string_too_long(span);
                }
                if lv.has_raw_units() || rv.has_raw_units() {
                    let (mut units, right) = match (lv.script_units(), rv.script_units()) {
                        (Ok(l), Ok(r)) => (l, r),
                        (Err(msg), _) | (_, Err(msg)) => {
                            return self.fail_code(DiagnosticCode::TypeMismatch, msg, span)
                        }
                    };
                    units.extend(right);
                    return self.text_units(units, span);
                }
                let left = match lv {
                    Value::String(s) => s,
                    other => self.script_text(&other, span).into(),
                };
                let text = match &rv {
                    Value::String(right) => left.append(right),
                    Value::Number(n) => left.append_number(*n),
                    other => left.append(&self.script_text(other, span)),
                };
                drop(rv);
                if text.len() > MAX_STRING_LEN {
                    return self.string_too_long(span);
                }
                self.check_memory();
                return Value::String(text);
            }
            _ => {}
        }
        if let Some(value) = self.geometric_op(&lv, op, &rv) {
            return value;
        }
        let (Some(a), Some(b)) = (lv.as_f64(), rv.as_f64()) else {
            return self.fail_code(
                DiagnosticCode::TypeMismatch,
                format!(
                    "Cannot apply '{}' to {} and {}",
                    op.symbol(),
                    lv.type_name(),
                    rv.type_name()
                ),
                span,
            );
        };
        let (ia, ib) = (a as i64, b as i64);
        match op {
            BinaryOp::Add => Value::Number(a + b),
            BinaryOp::Sub => Value::Number(a - b),
            BinaryOp::Mul => Value::Number(a * b),
            BinaryOp::Div => Value::Number(a / b),
            BinaryOp::Mod if b == 0.0 => {
                self.fail_code(DiagnosticCode::Arithmetic, "Modulo by zero", span)
            }
            BinaryOp::Mod => Value::Number(a % b),
            BinaryOp::Shl => Value::int(ia.wrapping_shl(ib as u32)),
            BinaryOp::Shr => Value::int(ia.wrapping_shr(ib as u32)),
            BinaryOp::BitAnd => Value::int(ia & ib),
            BinaryOp::BitOr => Value::int(ia | ib),
            BinaryOp::BitXor => Value::int(ia ^ ib),
            BinaryOp::Lt => Value::Bool(a < b),
            BinaryOp::Le => Value::Bool(a <= b),
            BinaryOp::Gt => Value::Bool(a > b),
            BinaryOp::Ge => Value::Bool(a >= b),
            BinaryOp::Eq | BinaryOp::Ne | BinaryOp::LogAnd | BinaryOp::LogOr => Value::Unresolved,
        }
    }

    fn eval_assign(
        &mut self,
        op: AssignOp,
        target: &Expr,
        value: &Expr,
        span: &SourceSpan,
    ) -> Value {
        let (rv, mut forward) = match self.eval_append(op, target, value) {
            Some(result) => result,
            None => self.eval_tracked(value),
        };
        match &target.kind {
            ExprKind::Ident { name, root } => {
                let Some(scope) = self.assignable_scope(name, *root, span) else {
                    return Value::Unresolved;
                };
                let new = match op.binary_op() {
                    None => rv,
                    Some(op) => {
                        let var = &self.names.scopes[scope].vars[name];
                        forward |= var.forward;
                        let cur = var.value.clone();
                        self.eval_in_place(op, target, cur, rv, span)
                    }
                };
                self.pass.forward |= forward;
                let var = Variable::new(new.clone(), forward);
                if let Some(slot) = self.names.scopes[scope].vars.get_mut(name) {
                    *slot = var;
                }
                new
            }
            ExprKind::Member { object, field } => {
                let obj = self.eval_expr(object);
                if obj.is_unresolved() || rv.is_unresolved() {
                    return Value::Unresolved;
                }
                let Value::StructInstance(fields) = obj else {
                    return self.fail_code(
                        DiagnosticCode::InvalidAssignment,
                        "Invalid member assignment target",
                        span,
                    );
                };
                let Some(slot) = fields.slot(field) else {
                    return self.fail_code(
                        DiagnosticCode::UnknownMember,
                        format!("Struct '{}' has no field '{field}'", fields.name()),
                        span,
                    );
                };
                let new = match op.binary_op() {
                    None => rv,
                    Some(op) => {
                        let cur = fields.get(slot);
                        forward |= matches!(cur, Value::Forward(_));
                        let cur = self.read_element(cur);
                        self.eval_binary(op, cur, rv, span)
                    }
                };
                self.pass.forward |= forward;
                if !new.is_unresolved() {
                    fields.set(slot, wrap_forward(new.clone(), forward));
                }
                new
            }
            _ => self.fail_code(
                DiagnosticCode::InvalidAssignment,
                "Invalid assignment target",
                span,
            ),
        }
    }

    /// `name = name + value`, which is how scripts build text.
    fn eval_append(&mut self, op: AssignOp, target: &Expr, value: &Expr) -> Option<(Value, bool)> {
        let ExprKind::Ident { name, root } = &target.kind else {
            return None;
        };
        let ExprKind::Binary {
            op: add,
            left,
            right,
        } = &value.kind
        else {
            return None;
        };
        let same =
            matches!(&left.kind, ExprKind::Ident { name: n, root: r } if (n, r) == (name, root));
        // At the depth limit the usual path reports the error
        if op.binary_op().is_some()
            || *add != BinaryOp::Add
            || !same
            || self.pass.aborted
            || self.pass.eval_depth >= MAX_EVAL_DEPTH
        {
            return None;
        }
        let outer = std::mem::take(&mut self.pass.forward);
        self.pass.eval_depth += 1;
        let lv = self.eval_expr(left);
        let rv = self.eval_expr(right);
        let value = self.eval_in_place(*add, target, lv, rv, &value.span);
        self.pass.eval_depth -= 1;
        let forward = self.pass.forward;
        self.pass.forward |= outer;
        Some((value, forward))
    }

    /// `current op value`, where `current` is the value of `target` and the result replaces it.
    /// Copying long text for each addition would make building it quadratic.
    fn eval_in_place(
        &mut self,
        op: BinaryOp,
        target: &Expr,
        current: Value,
        value: Value,
        span: &SourceSpan,
    ) -> Value {
        let _held = match &target.kind {
            // Text with raw units is rebuilt instead of extended
            ExprKind::Ident { name, root } if op == BinaryOp::Add && !value.has_raw_units() => {
                self.take_text(name, *root, &current)
            }
            _ => None,
        };
        self.eval_binary(op, current, value, span)
    }

    fn eval_inc_dec(&mut self, target: &Expr, inc: bool, prefix: bool, span: &SourceSpan) -> Value {
        let ExprKind::Ident { name, root } = &target.kind else {
            return self.fail_code(
                DiagnosticCode::InvalidAssignment,
                "Invalid target for ++/--",
                span,
            );
        };
        let Some(scope) = self.assignable_scope(name, *root, span) else {
            return Value::Unresolved;
        };
        let Some(var) = self.names.scopes[scope].vars.get_mut(name) else {
            return Value::Unresolved;
        };
        self.pass.forward |= var.forward;
        if var.value.is_unresolved() {
            return Value::Unresolved;
        }
        let Some(old) = var.value.as_f64() else {
            return self.fail_code(
                DiagnosticCode::TypeMismatch,
                format!("Variable '{name}' is not numeric for ++/--"),
                span,
            );
        };
        let new = if inc { old + 1.0 } else { old - 1.0 };
        var.value = Value::Number(new);
        Value::Number(if prefix { new } else { old })
    }

    /// Resolve a dotted chain like `outer` or `outer.inner` directly to its scope,
    /// even if intermediate names also exist as numeric labels.
    pub(super) fn try_resolve_scope_chain(&self, expr: &Expr) -> Option<ScopeId> {
        match &expr.kind {
            ExprKind::Ident { name, root } => self
                .scope_chain(*root)
                .find_map(|id| self.live_child(id, name)),
            ExprKind::Member { object, field } => {
                self.live_child(self.try_resolve_scope_chain(object)?, field)
            }
            _ => None,
        }
    }

    fn eval_member(&mut self, obj: &Value, field: &Name, span: &SourceSpan) -> Value {
        match obj {
            Value::Unresolved => Value::Unresolved,
            Value::ScopeRef(id, serial)
                if self
                    .names
                    .scopes
                    .get(ScopeId(*id))
                    .is_none_or(|s| s.serial != *serial) =>
            {
                self.fail_code(
                    DiagnosticCode::ExpiredScope,
                    "This scope belongs to a function that has ended",
                    span,
                )
            }
            Value::ScopeRef(id, _) => match self.scope_member(ScopeId(*id), field) {
                Some(v) => v,
                None => self.fail_code(
                    DiagnosticCode::UnknownMember,
                    format!("Unknown member '{field}'"),
                    span,
                ),
            },
            Value::Sid(sid) => match field.as_str() {
                "location" => Value::int(sid.location as i64),
                "init" => Value::int(sid.init as i64),
                "play" => Value::int(sid.play as i64),
                "songs" => Value::int(sid.songs as i64),
                "startSong" => Value::int(sid.start_song as i64),
                "size" => Value::int(sid.data.len() as i64),
                "name" => self.text(sid.name.clone()),
                "author" => self.text(sid.author.clone()),
                "copyright" => self.text(sid.copyright.clone()),
                "header" => self.text(sid.header.clone()),
                "version" => Value::int(sid.version as i64),
                "flags" => Value::int(sid.flags as i64),
                "speed" => Value::int(sid.speed as i64),
                "startpage" => Value::int(sid.startpage as i64),
                "pagelength" => Value::int(sid.pagelength as i64),
                _ => self.fail_code(
                    DiagnosticCode::UnknownMember,
                    format!("Unknown SID property '{field}'"),
                    span,
                ),
            },
            Value::Picture(pic) => match field.as_str() {
                "width" => Value::int(pic.width as i64),
                "height" => Value::int(pic.height as i64),
                _ => self.fail_code(
                    DiagnosticCode::UnknownMember,
                    format!("Unknown Picture property '{field}'"),
                    span,
                ),
            },
            Value::StructInstance(fields) => match fields.slot(field) {
                Some(slot) => self.read_element(fields.get(slot)),
                None => self.fail_code(
                    DiagnosticCode::UnknownMember,
                    format!("Struct '{}' has no field '{field}'", fields.name()),
                    span,
                ),
            },
            _ => self.fail_code(
                DiagnosticCode::UnknownMember,
                format!("Cannot access member '{field}' on {}", obj.type_name()),
                span,
            ),
        }
    }

    fn eval_call(&mut self, callee: &Expr, args: &[Expr], span: &SourceSpan) -> Value {
        match &callee.kind {
            ExprKind::Member { object, field } => {
                // Namespace-qualified call `Ns.func(args...)` or `A.B.func(args...)`
                if let Some(scope) = self.try_resolve_scope_chain(object) {
                    if self.strict_kickass {
                        return self.fail_code(
                            DiagnosticCode::UnknownFunction,
                            format!("Unknown function : {field}"),
                            span,
                        );
                    }
                    return self.with_args(args, |ctx, vals| {
                        ctx.call_user_function(scope, false, field, vals, span)
                            .unwrap_or_else(|| {
                                ctx.fail_code(
                                    DiagnosticCode::UnknownFunction,
                                    format!("Unknown function '{field}'"),
                                    span,
                                )
                            })
                    });
                }
                // A pseudocommand knows its operand syntax before the address resolves.
                let outer = self.pass.forward;
                let obj = self.eval_expr(object);
                if field.as_str() == "getType" && matches!(obj, Value::CmdArg { .. }) {
                    self.pass.forward = outer;
                }
                self.with_args(args, |ctx, vals| {
                    ctx.eval_method_call(obj, field, vals, span)
                })
            }
            ExprKind::Ident { name, root } => {
                let start = self.lookup_start(*root);
                self.with_args(args, |ctx, vals| {
                    ctx.call_user_function(start, true, name, vals, span)
                        .unwrap_or_else(|| ctx.eval_builtin_call(name, vals, span))
                })
            }
            _ => self.fail_code(DiagnosticCode::TypeMismatch, "Invalid call target", span),
        }
    }

    /// Evaluate the arguments for `call`. Their list is used again by later calls.
    fn with_args(
        &mut self,
        args: &[Expr],
        call: impl FnOnce(&mut Self, &mut Vec<Value>) -> Value,
    ) -> Value {
        let mut values = self.argument_lists.pop().unwrap_or_default();
        values.reserve_exact(args.len());
        values.extend(args.iter().map(|arg| self.eval_arg(arg)));
        let result = call(self, &mut values);
        values.clear();
        if (1..=MAX_KEPT_ARGUMENTS).contains(&values.capacity()) {
            self.argument_lists.push(values);
        }
        result
    }

    /// Call a script function or struct constructor visible in `scopes`.
    /// Leaves the arguments alone when there is none by that name.
    fn call_user_function(
        &mut self,
        start: ScopeId,
        outer: bool,
        name: &Name,
        args: &mut Vec<Value>,
        span: &SourceSpan,
    ) -> Option<Value> {
        if let Some(f) = self.function_from(start, outer, name, Some(args.len())) {
            return Some(self.invoke_user_function(&f, args, span));
        }
        let layout = self
            .scopes_from(start, outer)
            .find_map(|id| self.struct_in(id, name));
        if let Some(layout) = layout {
            return Some(self.construct_struct(name, layout, args, span));
        }
        if self.function_from(start, outer, name, None).is_some() && !is_builtin(name) {
            let msg = format!("Function '{name}' does not take {} argument(s)", args.len());
            return Some(self.fail_code(DiagnosticCode::InvalidArgumentCount, msg, span));
        }
        None
    }

    fn function_from(
        &self,
        start: ScopeId,
        outer: bool,
        name: &Name,
        arity: Option<usize>,
    ) -> Option<Rc<Routine>> {
        self.scopes_from(start, outer)
            .find_map(|id| self.routine_in(id, RoutineKind::Function, name, arity))
    }

    fn construct_struct(
        &mut self,
        name: &Name,
        layout: Rc<StructLayout>,
        args: &mut Vec<Value>,
        span: &SourceSpan,
    ) -> Value {
        if args.iter().any(Value::is_unresolved) {
            return Value::Unresolved;
        }
        let expected = layout.names().len();
        if !args.is_empty() && args.len() != expected {
            return self.fail_code(
                DiagnosticCode::InvalidArgumentCount,
                format!(
                    "Struct '{name}' has {expected} field(s), found {} argument(s)",
                    args.len()
                ),
                span,
            );
        }
        let data = StructData::new(name, layout, std::mem::take(args));
        self.containers.track_struct(&data);
        self.check_memory();
        Value::StructInstance(data)
    }

    fn invoke_user_function(
        &mut self,
        f: &Routine,
        args: &mut Vec<Value>,
        span: &SourceSpan,
    ) -> Value {
        if self.pass.call_sites.len() >= MAX_CALL_DEPTH {
            self.stop_pass(
                format!("Maximum function recursion depth ({MAX_CALL_DEPTH}) exceeded"),
                span,
            );
            return Value::Unresolved;
        }
        self.tick();
        let saved_ret = self.pass.return_value.take();
        let saved_span = self.lines.stmt_span.clone();
        self.pass.call_sites.push(span.clone());
        self.pass.function_depth += 1;
        let result = self.in_transient_scope(f.def_scope, |ctx, frame| {
            for (param, value) in f.params.iter().zip(args.drain(..)) {
                ctx.declare_var(frame, param, Variable::new(value, false), span);
            }
            ctx.exec_stmts(&f.body);
            match ctx.pass.return_value.take() {
                Some(Value::ScopeRef(id, _)) if id >= frame.0 => ctx.fail_code(
                    DiagnosticCode::ExpiredScope,
                    "A function cannot return one of its own scopes",
                    span,
                ),
                Some(v) => v,
                None => Value::Null,
            }
        });
        self.pass.function_depth -= 1;
        self.pass.call_sites.pop();
        self.lines.stmt_span = saved_span;
        self.pass.return_value = saved_ret;
        result
    }
}
