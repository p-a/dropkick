//! Reuse numeric slots for straight-line script loop bodies. Conditions, steps,
//! iteration limits and pass ordering still belong to exec_loop. Any expression
//! with side effects, nonnumeric inputs or a forward reference uses exec_stmts.
use super::*;

struct Binding<'a> {
    name: &'a Name,
    owner: Option<ScopeId>,
    writable: bool,
    written: bool,
}

enum Op {
    Load(usize),
    Literal(f64),
    Binary(BinaryOp),
    Store(usize),
}

#[derive(Default)]
pub(super) struct LoopBody<'a> {
    bindings: Vec<Binding<'a>>,
    ops: Vec<Op>,
    slots: Vec<f64>,
    stack: Vec<f64>,
}

impl<'a> LoopBody<'a> {
    pub(super) fn prepare(ctx: &ExecCtx, body: &'a [Stmt]) -> Option<Self> {
        // Keep planning work bounded and leave function-local scopes alone.
        if body.is_empty()
            || body.len() > 64
            || ctx.names.transient_base.is_some()
            || ctx.pass.eval_depth + 20 >= MAX_EVAL_DEPTH
        {
            return None;
        }
        let mut plan = Self::default();
        for stmt in body {
            let slot = match &stmt.kind {
                StmtKind::ConstDecl {
                    name,
                    root: false,
                    value,
                }
                | StmtKind::VarDecl {
                    name,
                    root: false,
                    value: Some(value),
                } => {
                    plan.expr(ctx, value, 0)?;
                    // Includes reads before declaration and self references.
                    if plan.bindings.iter().any(|b| b.name == name) {
                        return None;
                    }
                    plan.bindings.push(Binding {
                        name,
                        owner: None,
                        written: false,
                        writable: matches!(stmt.kind, StmtKind::VarDecl { .. }),
                    });
                    plan.bindings.len() - 1
                }
                StmtKind::Eval { expr } => {
                    let slot = match &expr.kind {
                        ExprKind::Assign { op, target, value } => {
                            let slot = plan.slot(ctx, target)?;
                            if let Some(op) = op.binary_op() {
                                plan.ops.push(Op::Load(slot));
                                plan.expr(ctx, value, 0)?;
                                plan.binary(op)?;
                            } else {
                                plan.expr(ctx, value, 0)?;
                            }
                            slot
                        }
                        ExprKind::IncDec { target, inc, .. } => {
                            let slot = plan.slot(ctx, target)?;
                            plan.ops.push(Op::Load(slot));
                            plan.ops.push(Op::Literal(1.0));
                            plan.ops.push(Op::Binary(if *inc {
                                BinaryOp::Add
                            } else {
                                BinaryOp::Sub
                            }));
                            slot
                        }
                        _ => return None,
                    };
                    if !plan.bindings[slot].writable {
                        return None;
                    }
                    plan.bindings[slot].written = true;
                    slot
                }
                _ => return None,
            };
            plan.ops.push(Op::Store(slot));
        }
        plan.slots.resize(plan.bindings.len(), 0.0);
        Some(plan)
    }

    fn slot(&mut self, ctx: &ExecCtx, expr: &'a Expr) -> Option<usize> {
        let ExprKind::Ident { name, root: false } = &expr.kind else {
            return None;
        };
        if let Some(slot) = self.bindings.iter().position(|b| b.name == name) {
            return Some(slot);
        }
        for id in ctx.scope_chain(false) {
            let scope = &ctx.names.scopes[id];
            if scope.vars.contains_key(name) {
                self.bindings.push(Binding {
                    name,
                    owner: Some(id),
                    writable: true,
                    written: false,
                });
                return Some(self.bindings.len() - 1);
            }
            if scope.symbols.contains_key(name) || scope.children.contains_key(name) {
                break;
            }
        }
        None
    }

    fn binary(&mut self, op: BinaryOp) -> Option<()> {
        if !matches!(
            op,
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div
        ) {
            return None;
        }
        self.ops.push(Op::Binary(op));
        Some(())
    }

    fn expr(&mut self, ctx: &ExecCtx, expr: &'a Expr, depth: usize) -> Option<()> {
        if depth > 16 || self.ops.len() > 256 {
            return None;
        }
        match &expr.kind {
            ExprKind::Int(n) => self.ops.push(Op::Literal(*n as f64)),
            ExprKind::Float(n) => self.ops.push(Op::Literal(*n)),
            ExprKind::Ident { .. } => {
                let slot = self.slot(ctx, expr)?;
                self.ops.push(Op::Load(slot));
            }
            ExprKind::Binary { op, left, right } => {
                self.expr(ctx, left, depth + 1)?;
                self.expr(ctx, right, depth + 1)?;
                self.binary(*op)?;
            }
            _ => return None,
        }
        Some(())
    }

    pub(super) fn run(&mut self, ctx: &mut ExecCtx) -> bool {
        // Preserve any bindings retained at this position during a previous pass.
        if ctx
            .names
            .anon_scopes
            .contains_key(&(ctx.names.current_scope, ctx.pass.anon_scope_seq + 1))
        {
            return false;
        }
        // Reload after each loop condition and step. Bail out before any writes
        // if one of them changed a binding's type or dependencies.
        for (binding, slot) in self.bindings.iter().zip(&mut self.slots) {
            if let Some(id) = binding.owner {
                let Some(var) = ctx.names.scopes[id].vars.get(binding.name) else {
                    return false;
                };
                let Value::Number(n) = var.value else {
                    return false;
                };
                if var.forward {
                    return false;
                }
                *slot = n;
            }
        }
        for op in &self.ops {
            match *op {
                Op::Load(i) => self.stack.push(self.slots[i]),
                Op::Literal(n) => self.stack.push(n),
                Op::Binary(op) => {
                    let rhs = self.stack.pop().unwrap();
                    let lhs = self.stack.last_mut().unwrap();
                    *lhs = match op {
                        BinaryOp::Add => *lhs + rhs,
                        BinaryOp::Sub => *lhs - rhs,
                        BinaryOp::Mul => *lhs * rhs,
                        BinaryOp::Div => *lhs / rhs,
                        _ => unreachable!(),
                    };
                }
                Op::Store(i) => self.slots[i] = self.stack.pop().unwrap(),
            }
        }
        for (binding, slot) in self.bindings.iter().zip(&self.slots) {
            if let Some(id) = binding.owner.filter(|_| binding.written) {
                ctx.names.scopes[id]
                    .vars
                    .get_mut(binding.name)
                    .unwrap()
                    .value = Value::Number(*slot);
            }
        }
        true
    }
}
