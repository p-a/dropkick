//! Run loops that only calculate with numbers as a list of simple operations on registers.
//! Such a loop can read and assign variables, use `.if` and `.return`, call the functions of
//! the math library, read pictures and the fields of structs, and read, set and add numbers in
//! lists. The body of a function that only does the same becomes a part of the plan. Everything
//! else, such as errors, a forward reference or a limit that is reached, is left to `exec_loop`,
//! which then runs that iteration from its start.
use super::context::{extend_path, path_step};
use super::stdlib::{pure_math, MathFunction};
use super::*;
use crate::picture::PictureData;
use crate::value::{ListData, StructData, StructLayout};

/// Run this many iterations first: a plan does not pay for itself in a shorter loop, unless that
/// loop runs again.
const ITERATIONS_BEFORE_PLAN: usize = 4;
/// A shorter loop waits for twice as many after each plan that was of no use, up to this.
const MAX_ITERATIONS_BEFORE_PLAN: usize = 1024;
/// A program can have any number of loops, but only so many can keep their plans.
const MAX_KNOWN_LOOPS: usize = 1024;
const MAX_STATEMENTS: usize = 64;
const MAX_OPS: usize = 512;
/// Nested `.if` bodies, and operators in one expression.
const MAX_DEPTH: usize = 16;
/// Functions that call each other.
const MAX_CALLS: usize = 4;
/// Names in a plan, which are searched one by one.
const MAX_BINDINGS: usize = 256;

/// `a op b` for two numbers. Comparisons give 0 or 1. The caller checks for modulo by zero.
#[inline(always)]
pub(super) fn number_op(op: BinaryOp, a: f64, b: f64) -> f64 {
    let (ia, ib) = (a as i64, b as i64);
    let truth = |is_true: bool| if is_true { 1.0 } else { 0.0 };
    match op {
        BinaryOp::Add => a + b,
        BinaryOp::Sub => a - b,
        BinaryOp::Mul => a * b,
        BinaryOp::Div => a / b,
        BinaryOp::Mod => a % b,
        BinaryOp::Shl => ia.wrapping_shl(ib as u32) as f64,
        BinaryOp::Shr => ia.wrapping_shr(ib as u32) as f64,
        BinaryOp::BitAnd => (ia & ib) as f64,
        BinaryOp::BitOr => (ia | ib) as f64,
        BinaryOp::BitXor => (ia ^ ib) as f64,
        BinaryOp::Eq => truth(a == b),
        BinaryOp::Ne => truth(a != b),
        BinaryOp::Lt => truth(a < b),
        BinaryOp::Le => truth(a <= b),
        BinaryOp::Gt => truth(a > b),
        BinaryOp::Ge => truth(a >= b),
        BinaryOp::LogAnd => truth(a != 0.0 && b != 0.0),
        BinaryOp::LogOr => truth(a != 0.0 || b != 0.0),
    }
}

/// What is known about a loop since it ran before in this pass.
pub(super) struct KnownLoop {
    /// The iterations without a plan since the last attempt to make one.
    iterations: usize,
    /// How many there must be before the next attempt, if no run is long enough by itself.
    wait: usize,
    /// No plan can run it.
    is_unfit: bool,
    plan: Option<Box<NumericLoop>>,
}

/// Decides when a loop that runs gets a plan, and keeps that for the next time.
pub(super) struct Planner {
    id: usize,
    plan: Option<Box<NumericLoop>>,
    /// As in `KnownLoop`, and those of this run alone.
    iterations: usize,
    iterations_now: usize,
    wait: usize,
    is_unfit: bool,
    /// Once for each time the loop runs, as making a plan can be in vain.
    has_tried: bool,
    /// A plan from an earlier run got to the end of the loop or its body.
    was_useful: bool,
    /// The plan did not get to the end. Another may do better next time.
    gave_up: bool,
}

impl Planner {
    pub(super) fn new(ctx: &mut ExecCtx, statement: &SourceSpan) -> Self {
        let id = std::ptr::from_ref(statement) as usize;
        // The loop can run again inside itself, and then needs a plan of its own
        let (iterations, wait, is_unfit, plan) =
            ctx.pass
                .loops
                .get_mut(&id)
                .map_or((0, ITERATIONS_BEFORE_PLAN, false, None), |known| {
                    (
                        known.iterations,
                        known.wait,
                        known.is_unfit,
                        known.plan.take(),
                    )
                });
        let mut planner = Self {
            id,
            plan,
            iterations,
            iterations_now: 0,
            wait,
            is_unfit,
            has_tried: is_unfit,
            was_useful: false,
            gave_up: false,
        };
        if planner.plan.as_ref().is_some_and(|plan| plan.is_whole) {
            planner.can_run(ctx);
        }
        planner
    }

    /// Whether all names in the plan still mean the same. Otherwise another plan may do better,
    /// but not if this one was made for this run of the loop.
    fn can_run(&mut self, ctx: &mut ExecCtx) -> bool {
        let fits = self.plan.as_mut().is_some_and(|plan| plan.rebind(ctx));
        if !fits && !self.has_tried {
            self.plan = None;
            self.wait_longer();
        }
        fits
    }

    fn wait_longer(&mut self) {
        self.wait = (self.wait * 2).min(MAX_ITERATIONS_BEFORE_PLAN);
    }

    /// Make a plan if the loop has run often enough.
    pub(super) fn prepare(
        &mut self,
        ctx: &mut ExecCtx,
        cond: Option<&Expr>,
        steps: &[Expr],
        body: &[Stmt],
    ) {
        let has_waited =
            self.iterations_now >= ITERATIONS_BEFORE_PLAN || self.iterations >= self.wait;
        if self.plan.is_some() || self.has_tried || !has_waited {
            return;
        }
        self.has_tried = true;
        self.iterations = 0;
        // Keep the planning work bounded, and turn down most other loops without any
        self.is_unfit =
            body.len() > MAX_STATEMENTS || !body.iter().all(|stmt| only_calculates(stmt, 0));
        if !self.is_unfit {
            self.plan = NumericLoop::prepare(ctx, cond, steps, body).map(Box::new);
        }
        if self.plan.is_none() {
            self.wait_longer();
        }
    }

    /// Run the rest of the loop, or as much as the plan can. True if the loop is over.
    pub(super) fn run_loop(&mut self, ctx: &mut ExecCtx, iterations: &mut usize) -> bool {
        let Some(plan) = self.plan.as_mut().filter(|plan| plan.is_whole) else {
            return false;
        };
        let outcome = plan.run(ctx, iterations);
        if outcome == Outcome::GaveUp {
            self.plan = None;
            self.wait_longer();
        }
        self.was_useful |= outcome == Outcome::Finished && !self.has_tried;
        outcome == Outcome::Finished
    }

    /// Run the body once if there is a plan for it. Otherwise it has to run without one.
    pub(super) fn run_body(&mut self, ctx: &mut ExecCtx) -> bool {
        // The condition and the steps can have defined other names since the last time
        let is_ready = self.plan.as_ref().is_some_and(|plan| !plan.is_whole) && self.can_run(ctx);
        let plan = self.plan.as_mut().filter(|_| is_ready);
        let outcome = plan.map(|plan| plan.run(ctx, &mut 0));
        let has_run = outcome == Some(Outcome::Finished);
        self.was_useful |= has_run && !self.has_tried;
        self.gave_up |= outcome == Some(Outcome::GaveUp);
        self.iterations += usize::from(!has_run);
        self.iterations_now += usize::from(!has_run);
        has_run
    }

    /// The loop is over.
    pub(super) fn keep(mut self, ctx: &mut ExecCtx) {
        if self.gave_up {
            self.plan = None;
            self.wait_longer();
        } else if self.was_useful {
            self.wait = ITERATIONS_BEFORE_PLAN;
        }
        let loops = &mut ctx.pass.loops;
        if loops.len() >= MAX_KNOWN_LOOPS && !loops.contains_key(&self.id) {
            return;
        }
        if let Some(plan) = &mut self.plan {
            plan.release();
        }
        let known = KnownLoop {
            iterations: self.iterations,
            wait: self.wait,
            is_unfit: self.is_unfit,
            plan: self.plan,
        };
        loops.insert(self.id, known);
    }
}

/// The evaluator checks these limits at every call and expression.
fn has_room_for_calls(ctx: &ExecCtx) -> bool {
    ctx.pass.eval_depth + 4 * MAX_DEPTH * (MAX_CALLS + 1) < MAX_EVAL_DEPTH
        && ctx.pass.call_sites.len() + MAX_CALLS < MAX_CALL_DEPTH
}

/// Whether the statement could be part of a plan, as far as its syntax tells.
fn only_calculates(stmt: &Stmt, depth: usize) -> bool {
    let fits = |body: &Vec<Stmt>| body.iter().all(|s| only_calculates(s, depth + 1));
    match &stmt.kind {
        StmtKind::VarDecl { value: None, .. } => true,
        StmtKind::ConstDecl { value, .. }
        | StmtKind::VarDecl {
            value: Some(value), ..
        }
        | StmtKind::Return { value: Some(value) } => is_calculation(value, 0),
        StmtKind::Eval { expr } => is_assignment(expr) || is_list_change(expr),
        StmtKind::If {
            cond,
            then_body,
            else_body,
        } => {
            depth <= MAX_DEPTH
                && is_calculation(cond, 0)
                && fits(then_body)
                && else_body.as_ref().is_none_or(fits)
        }
        _ => false,
    }
}

fn is_assignment(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Assign { value, .. } => is_calculation(value, 0),
        ExprKind::IncDec { .. } => true,
        _ => false,
    }
}

/// Whether the last statement is a `.return`, in both branches if it is an `.if`.
fn always_returns(body: &[Stmt]) -> bool {
    body.last().is_some_and(|stmt| match &stmt.kind {
        StmtKind::Return { .. } => true,
        StmtKind::If {
            then_body,
            else_body: Some(else_body),
            ..
        } => always_returns(then_body) && always_returns(else_body),
        _ => false,
    })
}

/// `list.add(...)` or `list.set(index, value)`.
fn is_list_change(expr: &Expr) -> bool {
    method_call(expr).is_some_and(|(_, method, args)| {
        matches!((method, args.len()), ("add", 1..) | ("set", 2))
            && args.iter().all(|arg| is_calculation(arg, 0))
    })
}

/// The object, method and arguments of `object.method(...)`.
fn method_call(expr: &Expr) -> Option<(&Expr, &str, &[Expr])> {
    let ExprKind::Call { callee, args } = &expr.kind else {
        return None;
    };
    match &callee.kind {
        ExprKind::Member { object, field } => Some((object, field.as_str(), args)),
        _ => None,
    }
}

fn is_calculation(expr: &Expr, depth: usize) -> bool {
    let fits = |e: &Expr| is_calculation(e, depth + 1);
    depth <= MAX_DEPTH
        && match &expr.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Ident { root: false, .. } => true,
            ExprKind::Unary { expr, .. } => fits(expr),
            ExprKind::Binary { left, right, .. } => fits(left) && fits(right),
            ExprKind::Ternary {
                cond,
                then_expr,
                else_expr,
            } => fits(cond) && fits(then_expr) && fits(else_expr),
            ExprKind::Call { callee, args } => {
                let is_known = match &callee.kind {
                    ExprKind::Member { object, field } => {
                        fits(object) && matches!(field.as_str(), "get" | "size" | "getPixel")
                    }
                    _ => fits(callee),
                };
                is_known && args.iter().all(fits)
            }
            ExprKind::Member { object, .. } => fits(object),
            _ => false,
        }
}

type Register = u16;

/// What a register holds. A boolean is stored as 0 or 1.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Number,
    Bool,
    /// The index in `NumericLoop::lists`, which does not change while the plan runs.
    List,
    /// The same for `NumericLoop::pictures`.
    Picture,
    /// The same for `NumericLoop::structs`.
    Struct,
    /// Nothing: a variable that was declared without a value and has not got one yet.
    Empty,
}

impl Kind {
    fn of(value: &Value) -> Option<(Self, f64)> {
        match value {
            Value::Number(n) => Some((Self::Number, *n)),
            Value::Bool(b) => Some((Self::Bool, f64::from(u8::from(*b)))),
            _ => None,
        }
    }

    fn value(self, n: f64) -> Value {
        match self {
            Self::Number => Value::Number(n),
            Self::Bool => Value::Bool(n != 0.0),
            Self::List | Self::Picture | Self::Struct | Self::Empty => {
                unreachable!("a plan only calculates with numbers and booleans")
            }
        }
    }

    /// Whether a register holds the value itself.
    fn is_scalar(self) -> bool {
        matches!(self, Self::Number | Self::Bool)
    }
}

#[derive(Clone, Copy)]
struct Operand {
    register: Register,
    kind: Kind,
}

struct Binding {
    name: Name,
    operand: Operand,
    /// The scope of a variable that exists outside the loop body.
    owner: Option<ScopeId>,
    is_variable: bool,
    written: bool,
    /// Its `.if` body has not ended.
    visible: bool,
    /// Every iteration looks it up.
    is_noted: bool,
    /// The condition does so, even if there is no iteration.
    in_condition: bool,
    /// A branch has looked it up.
    was_read: bool,
}

/// The function call that is being planned.
struct Call {
    routine: Rc<Routine>,
    /// Where the value goes, and the kind that the first `.return` gave it.
    register: Register,
    kind: Option<Kind>,
    /// A jump from every `.return` to the end of the call.
    returns: Vec<usize>,
}

/// A name that the plan has looked up. It can mean something else when the loop runs again.
struct Use {
    /// Where the search began: in this scope around a function, or else in that of the loop.
    scope: Option<ScopeId>,
    name: Name,
    meaning: Meaning,
}

enum Meaning {
    /// The value of this binding.
    Binding(usize),
    /// Not a scope, so that `name.field` is about a value.
    NoScope,
    /// What a call with this number of arguments calls.
    Function(usize, Rc<Routine>),
    Math(usize, MathFunction),
}

struct LoopList {
    /// `None` while the loop does not run.
    data: Option<Rc<ListData>>,
    written: bool,
}

impl LoopList {
    fn data(&self) -> &ListData {
        match &self.data {
            Some(data) => data,
            None => unreachable!("a loop that runs has its lists"),
        }
    }
}

struct LoopStruct {
    /// `None` while the loop does not run, and for an element of a list also between runs of the plan.
    data: Option<Rc<StructData>>,
    layout: Rc<StructLayout>,
    is_element: bool,
}

/// How to take back a change to a list.
enum Undo {
    Add(u16),
    Set(u16, usize, Value),
}

#[derive(Clone, Copy)]
enum Op {
    Binary(BinaryOp, Register, Register, Register),
    /// Modulo with a divisor that can be zero.
    Modulo(Register, Register, Register),
    Math(MathFunction, Register, Register, Register),
    Negate(Register, Register),
    HighByte(Register, Register),
    Copy(Register, Register),
    /// The size of a list.
    Size(Register, u16),
    /// The element of a list at an index, if it has the expected kind.
    Get(Register, u16, Register, Kind),
    /// List, index and value.
    Set(u16, Register, Register, Kind),
    Add(u16, Register, Kind),
    /// The color at two coordinates in a picture.
    Pixel(Register, u8, Register, Register),
    Width(Register, u8),
    Height(Register, u8),
    /// Use the struct at an index in a list.
    Element(u16, u16, Register),
    /// The field of a struct, if it has the expected kind.
    Field(Register, u16, u16, Kind),
    Jump(u16),
    JumpUnless(Register, u16),
    JumpIf(Register, u16),
    /// Before the condition of each iteration.
    Begin,
    /// The condition holds.
    Enter,
    /// An `.if` body starts.
    /// Enter a branch, or define a constant. Both are a step in `steps`.
    EnterIf(u16),
    Define(u16),
    /// A branch looks up this binding.
    Note(u16),
    Return(Register, Kind),
    /// Count a call of a function.
    Call,
    End,
}

/// The part of a loop that a plan cannot run.
enum Misfit {
    Body,
    /// The condition or a step.
    Control,
}

#[derive(PartialEq, Eq)]
enum Outcome {
    Finished,
    /// Nothing was done. `exec_loop` has to run the next iteration.
    Skipped,
    /// As `Skipped`, and do not use the plan again.
    GaveUp,
}

struct NumericLoop {
    uses: Vec<Use>,
    bindings: Vec<Binding>,
    registers: Vec<f64>,
    lists: Vec<LoopList>,
    pictures: Vec<Rc<PictureData>>,
    structs: Vec<LoopStruct>,
    /// What the plan adds to the path of the pass. The first is the scope of the body.
    steps: Vec<u64>,
    ops: Vec<Op>,
    /// The first binding of the scope that is being planned.
    scope_start: usize,
    /// The bindings in the order they are looked up, and the first one of this scope.
    lookups: Vec<u16>,
    lookup_start: usize,
    /// How many branches around the current operation may not run.
    branches: usize,
    /// The calls around the current operation, and how many the whole plan has.
    calls: Vec<Call>,
    call_count: usize,
    /// The plan covers the condition and the steps as well, and runs until the loop ends.
    is_whole: bool,
    /// What the constants in the body take if all of them exist at the same time.
    constant_bytes: usize,
    /// An operation can fail, and then the iteration is undone.
    can_fail: bool,
    /// The loop is in a function, where it can use `.return`.
    in_function: bool,
    /// What comes after this point in the loop may not run, because of a `.return`.
    may_have_returned: bool,
    in_condition: bool,
    /// Since it began to run this time, the loop has looked up all names that it always does.
    has_noted: bool,
    /// The registers have the current values of the variables.
    is_loaded: bool,
    /// The registers at the start of the iteration, if it can fail.
    saved: Vec<f64>,
    /// The changes to lists in this iteration.
    undo: Vec<Undo>,
}

impl NumericLoop {
    fn prepare(
        ctx: &mut ExecCtx,
        cond: Option<&Expr>,
        steps: &[Expr],
        body: &[Stmt],
    ) -> Option<Self> {
        if !has_room_for_calls(ctx) {
            return None;
        }
        if cond.is_none_or(|c| is_calculation(c, 0)) && steps.iter().all(is_assignment) {
            let mut plan = Self::new(ctx, true);
            match plan.whole_loop(ctx, cond, steps, body) {
                Ok(()) => return plan.finish(),
                Err(Misfit::Body) => return None,
                Err(Misfit::Control) => {}
            }
        }
        let mut plan = Self::new(ctx, false);
        plan.statements(ctx, body, 0)?;
        plan.finish()
    }

    fn new(ctx: &ExecCtx, is_whole: bool) -> Self {
        Self {
            uses: Vec::with_capacity(8),
            bindings: Vec::with_capacity(8),
            registers: Vec::with_capacity(32),
            lists: Vec::new(),
            pictures: Vec::new(),
            structs: Vec::new(),
            steps: vec![path_step(None, &ctx.lines.stmt_span)],
            ops: Vec::with_capacity(32),
            scope_start: 0,
            lookups: Vec::with_capacity(32),
            lookup_start: 0,
            branches: 0,
            calls: Vec::new(),
            call_count: 0,
            is_whole,
            constant_bytes: 0,
            can_fail: false,
            in_function: ctx.pass.function_depth > 0,
            may_have_returned: false,
            in_condition: false,
            has_noted: false,
            is_loaded: false,
            saved: Vec::new(),
            undo: Vec::new(),
        }
    }

    fn whole_loop(
        &mut self,
        ctx: &mut ExecCtx,
        cond: Option<&Expr>,
        steps: &[Expr],
        body: &[Stmt],
    ) -> Result<(), Misfit> {
        self.ops.push(Op::Begin);
        self.in_condition = true;
        let exit = cond
            .map(|cond| self.condition(ctx, cond, 0).ok_or(Misfit::Control))
            .transpose()?;
        self.in_condition = false;
        self.ops.push(Op::Enter);
        self.statements(ctx, body, 0).ok_or(Misfit::Body)?;
        steps
            .iter()
            .try_for_each(|step| self.assignment(ctx, step))
            .ok_or(Misfit::Control)?;
        self.ops.push(Op::Jump(0));
        if let Some(exit) = exit {
            self.land(exit);
        }
        Ok(())
    }

    fn finish(mut self) -> Option<Self> {
        self.ops.push(Op::End);
        self.release_elements();
        (self.ops.len() <= MAX_OPS).then_some(self)
    }

    /// The statements of one scope.
    fn statements(&mut self, ctx: &mut ExecCtx, body: &[Stmt], depth: usize) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        let outer_start = std::mem::replace(&mut self.scope_start, self.bindings.len());
        let outer_lookup = std::mem::replace(&mut self.lookup_start, self.lookups.len());
        for stmt in body {
            if self.ops.len() > MAX_OPS {
                return None;
            }
            match &stmt.kind {
                StmtKind::ConstDecl {
                    name,
                    root: false,
                    value,
                } => {
                    self.declare(ctx, name, Some(value), false)?;
                    self.step(Op::Define, Some(name), &stmt.span);
                }
                StmtKind::VarDecl {
                    name,
                    root: false,
                    value,
                } => self.declare(ctx, name, value.as_ref(), true)?,
                StmtKind::Eval { expr } => match method_call(expr) {
                    Some((list, method, args)) => self.change_list(ctx, list, method, args)?,
                    None => self.assignment(ctx, expr)?,
                },
                StmtKind::If {
                    cond,
                    then_body,
                    else_body,
                } => {
                    let otherwise = self.condition(ctx, cond, 0)?;
                    let empty: Vec<usize> = (0..self.bindings.len())
                        .filter(|&i| self.bindings[i].operand.kind == Kind::Empty)
                        .collect();
                    self.branches += 1;
                    self.step(Op::EnterIf, None, &stmt.span);
                    self.statements(ctx, then_body, depth + 1)?;
                    let after_then: Vec<Kind> = empty
                        .iter()
                        .map(|&i| std::mem::replace(self.kind_mut(i), Kind::Empty))
                        .collect();
                    if let Some(body) = else_body {
                        let end = self.jump(Op::Jump);
                        self.land(otherwise);
                        self.step(Op::EnterIf, None, &stmt.span);
                        self.statements(ctx, body, depth + 1)?;
                        self.land(end);
                    } else {
                        self.land(otherwise);
                    }
                    self.branches -= 1;
                    // Both ways to the next statement must have given the variable a value
                    if !always_returns(then_body) {
                        let else_returns = else_body.as_deref().is_some_and(always_returns);
                        for (&i, then_kind) in empty.iter().zip(after_then) {
                            let kind = self.kind_mut(i);
                            if else_returns {
                                *kind = then_kind;
                            } else if *kind != then_kind {
                                *kind = Kind::Empty;
                            }
                        }
                    }
                }
                StmtKind::Return { value: Some(value) } => {
                    let result = self.expr(ctx, value, 0)?;
                    if !self.calls.is_empty() {
                        self.return_from_call(result)?;
                    } else if self.in_function {
                        self.ops.push(Op::Return(result.register, result.kind));
                        self.may_have_returned = true;
                    } else {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        // Variables from outside stay usable: they are loaded before the loop runs
        self.bindings[self.scope_start..]
            .iter_mut()
            .filter(|b| b.is_local())
            .for_each(|b| b.visible = false);
        self.scope_start = outer_start;
        self.lookup_start = outer_lookup;
        Some(())
    }

    fn declare(
        &mut self,
        ctx: &mut ExecCtx,
        name: &Name,
        value: Option<&Expr>,
        is_variable: bool,
    ) -> Option<()> {
        let value = match value {
            Some(value) if is_variable => Some(self.value(ctx, value, 0)?),
            Some(value) => Some(self.expr(ctx, value, 0)?),
            None => None,
        };
        // Includes reads before the declaration, which mean another variable
        if self.find(name).is_some() {
            return None;
        }
        // Such a constant may have to be kept for the next pass
        let is_used = || {
            let looked_up = self.lookups[self.lookup_start..]
                .iter()
                .map(|&index| &self.bindings[usize::from(index)]);
            self.bindings[self.scope_start..]
                .iter()
                .chain(looked_up)
                .any(|b| b.name == *name)
        };
        if !is_variable && is_used() {
            return None;
        }
        if !is_variable {
            self.constant_bytes += scopes::symbol_bytes(name);
        }
        let operand = match value {
            Some(value) => self.copy(value)?,
            None => self.literal(0.0, Kind::Empty)?,
        };
        self.bind(Binding {
            name: name.clone(),
            operand,
            owner: None,
            is_variable,
            written: true,
            visible: true,
            is_noted: false,
            in_condition: false,
            was_read: false,
        })?;
        Some(())
    }

    fn assignment(&mut self, ctx: &mut ExecCtx, expr: &Expr) -> Option<()> {
        let (target, op, value) = match &expr.kind {
            ExprKind::Assign { op, target, value } => (target, op.binary_op(), Some(value)),
            ExprKind::IncDec { target, inc, .. } => (
                target,
                Some(if *inc { BinaryOp::Add } else { BinaryOp::Sub }),
                None,
            ),
            _ => return None,
        };
        let index = self.binding(ctx, target)?;
        let binding = &mut self.bindings[index];
        let may_change = binding.operand.kind.is_scalar() || binding.operand.kind == Kind::Empty;
        if !binding.is_variable || !may_change {
            return None;
        }
        // `x + f()` has read `x` before the function changes it, but a plan would use the new value
        if !self.calls.is_empty() && binding.owner.is_some() {
            return None;
        }
        binding.written = true;
        let old = binding.operand;
        let mut new = match value {
            Some(value) => self.expr(ctx, value, 0)?,
            None => self.literal(1.0, Kind::Number)?,
        };
        if let Some(op) = op {
            new = self.binary(op, old, new)?;
        } else if old.kind == Kind::Empty {
            *self.kind_mut(index) = new.kind;
        }
        if new.kind != self.bindings[index].operand.kind {
            return None;
        }
        self.store(old.register, new);
        Some(())
    }

    fn kind_mut(&mut self, binding: usize) -> &mut Kind {
        &mut self.bindings[binding].operand.kind
    }

    fn find(&self, name: &Name) -> Option<usize> {
        self.bindings
            .iter()
            .position(|b| b.visible && b.name == *name)
    }

    /// The binding of a variable, constant or label that has its value now.
    fn binding(&mut self, ctx: &mut ExecCtx, expr: &Expr) -> Option<usize> {
        let ExprKind::Ident { name, root: false } = &expr.kind else {
            return None;
        };
        if let Some(index) = self.find(name) {
            self.note(index);
            return Some(index);
        }
        let (owner, value) = self.look_up(ctx, name)?;
        // A function and the loop can use the same variable, under names of their own
        let known = |b: &Binding| owner.is_some() && b.owner == owner && b.name == *name;
        if let Some(index) = self.bindings.iter().position(known) {
            self.add_use(name, Meaning::Binding(index));
            self.note(index);
            return Some(index);
        }
        let (kind, value) = match value {
            // In strict mode, reading a list can be an error. A step outside the plan can replace a
            // list, and the plan must not keep the old one in memory.
            Value::List(list) if !ctx.strict_kickass && self.is_whole => {
                self.lists.push(LoopList {
                    data: Some(list.clone()),
                    written: false,
                });
                (Kind::List, (self.lists.len() - 1) as f64)
            }
            Value::StructInstance(data) if !ctx.strict_kickass && self.is_whole => {
                (Kind::Struct, f64::from(self.add_struct(data, false)?))
            }
            Value::Picture(picture) if self.pictures.len() <= usize::from(u8::MAX) => {
                self.pictures.push(picture.clone());
                (Kind::Picture, (self.pictures.len() - 1) as f64)
            }
            value => Kind::of(value)?,
        };
        let register = self.register(value)?;
        let index = self.bind(Binding {
            name: name.clone(),
            operand: Operand { register, kind },
            owner,
            is_variable: owner.is_some(),
            written: false,
            visible: true,
            is_noted: false,
            in_condition: false,
            was_read: false,
        })?;
        self.add_use(name, Meaning::Binding(index));
        self.note(index);
        Some(index)
    }

    /// The value of a name from outside the loop body, and the scope it is in if it is a variable.
    fn look_up<'c>(&self, ctx: &'c ExecCtx, name: &Name) -> Option<(Option<ScopeId>, &'c Value)> {
        ctx.scope_chain(false).find_map(|id| {
            let scope = &ctx.names.scopes[id];
            if let Some(var) = scope.vars.get(name) {
                return Some(Some((Some(id), &var.value)));
            }
            if let Some(symbol) = scope.symbols.get(name) {
                // A step outside the plan can declare a variable with the name of a built-in constant
                let is_known = !symbol.forward
                    && (symbol.defined_pass == ctx.pass.number
                        || (symbol.defined_pass == 0 && self.is_whole));
                return Some(is_known.then_some((None, &symbol.value)));
            }
            scope.children.contains_key(name).then_some(None)
        })?
    }

    fn add_use(&mut self, name: &Name, meaning: Meaning) {
        let scope = self.calls.last().map(|call| call.routine.def_scope);
        self.uses.push(Use {
            scope,
            name: name.clone(),
            meaning,
        });
    }

    /// Get ready for another run of the plan. False if a name no longer means the same.
    fn rebind(&mut self, ctx: &mut ExecCtx) -> bool {
        if !has_room_for_calls(ctx) || self.in_function != (ctx.pass.function_depth > 0) {
            return false;
        }
        self.has_noted = false;
        self.is_loaded = true;
        let mut is_bound = [false; MAX_BINDINGS];
        let loop_scope = ctx.names.current_scope;
        let uses = std::mem::take(&mut self.uses);
        let is_same = uses.iter().all(|used| {
            ctx.names.current_scope = used.scope.unwrap_or(loop_scope);
            self.means_the_same(ctx, used, &mut is_bound)
        });
        ctx.names.current_scope = loop_scope;
        self.uses = uses;
        is_same
    }

    fn means_the_same(
        &mut self,
        ctx: &ExecCtx,
        used: &Use,
        is_bound: &mut [bool; MAX_BINDINGS],
    ) -> bool {
        let name = &used.name;
        match &used.meaning {
            Meaning::NoScope => ctx.visible_scope(name, false).is_none(),
            Meaning::Function(args, routine) => ctx
                .function_from(ctx.names.current_scope, true, name, Some(*args))
                .is_some_and(|found| Rc::ptr_eq(&found, routine)),
            Meaning::Math(args, function) => {
                ctx.visible_math_function(name, *args) == Some(*function)
            }
            &Meaning::Binding(index) => {
                let Some((owner, value)) = self.look_up(ctx, name) else {
                    return false;
                };
                if is_bound[index] {
                    return self.bindings[index].owner == owner;
                }
                // Two variables must not have become one
                let is_taken = || {
                    self.bindings
                        .iter()
                        .zip(is_bound.iter())
                        .any(|(b, &is_bound)| is_bound && b.owner == owner && b.name == *name)
                };
                if owner.is_some() != self.bindings[index].is_variable
                    || (owner.is_some() && is_taken())
                    || !self.load(index, value)
                {
                    return false;
                }
                let is_forward = |id| ctx.names.scopes[id].vars[name].forward;
                self.is_loaded &= !owner.is_some_and(is_forward);
                self.bindings[index].owner = owner;
                is_bound[index] = true;
                true
            }
        }
    }

    /// Put the value of a binding in its register. False if it is of another kind than before.
    fn load(&mut self, binding: usize, value: &Value) -> bool {
        let Operand { register, kind } = self.bindings[binding].operand;
        let register = &mut self.registers[usize::from(register)];
        match (kind, value) {
            (Kind::List, Value::List(list)) => {
                self.lists[*register as usize].data = Some(list.clone());
            }
            (Kind::Struct, Value::StructInstance(data))
                if Rc::ptr_eq(data.layout(), &self.structs[*register as usize].layout) =>
            {
                self.structs[*register as usize].data = Some(data.clone());
            }
            (Kind::Picture, Value::Picture(picture)) => {
                self.pictures[*register as usize] = picture.clone();
            }
            _ => match Kind::of(value) {
                Some((found, n)) if found == kind => *register = n,
                _ => return false,
            },
        }
        true
    }

    /// Lists and structs count towards the memory limit, so a plan that is kept must not hold them.
    /// Pictures stay in memory anyway.
    fn release(&mut self) {
        self.lists.iter_mut().for_each(|list| list.data = None);
        self.structs.iter_mut().for_each(|s| s.data = None);
    }

    fn add_struct(&mut self, data: &Rc<StructData>, is_element: bool) -> Option<u16> {
        let index = u16::try_from(self.structs.len()).ok()?;
        self.structs.push(LoopStruct {
            data: Some(data.clone()),
            layout: data.layout().clone(),
            is_element,
        });
        Some(index)
    }

    /// The plan must not keep a struct that is no longer in its list.
    fn release_elements(&mut self) {
        self.structs
            .iter_mut()
            .filter(|s| s.is_element)
            .for_each(|s| s.data = None);
    }

    fn bind(&mut self, binding: Binding) -> Option<usize> {
        let index = self.bindings.len();
        self.bindings.push(binding);
        (index < MAX_BINDINGS).then_some(index)
    }

    /// A lookup can make a constant that is defined later visible to the next pass. `run` notes those
    /// that every iteration does, and an operation the others.
    fn note(&mut self, index: usize) {
        let binding = &mut self.bindings[index];
        self.lookups.push(index as u16);
        if binding.is_noted {
            return;
        }
        if self.branches == 0 && !self.may_have_returned {
            binding.is_noted = true;
            binding.in_condition = self.in_condition;
        } else {
            self.ops.push(Op::Note(index as u16));
        }
    }

    fn register(&mut self, value: f64) -> Option<Register> {
        let index = Register::try_from(self.registers.len()).ok()?;
        self.registers.push(value);
        Some(index)
    }

    fn literal(&mut self, value: f64, kind: Kind) -> Option<Operand> {
        let register = self.register(value)?;
        Some(Operand { register, kind })
    }

    /// The operand of a new variable with this value.
    fn copy(&mut self, value: Operand) -> Option<Operand> {
        // A register that says which list, picture or struct it is does not change
        if !value.kind.is_scalar() {
            return Some(value);
        }
        let to = self.literal(0.0, value.kind)?;
        self.store(to.register, value);
        Some(to)
    }

    /// Put `value` in the register `to`.
    fn store(&mut self, to: Register, value: Operand) {
        // An operation that has just calculated the value can store it right there, unless that
        // was an assignment. The value of `&&`, `||` and `?:` has several sources.
        let is_variable = self
            .bindings
            .iter()
            .any(|b| b.operand.register == value.register);
        match self.ops.last_mut() {
            Some(
                Op::Binary(_, result, ..)
                | Op::Modulo(result, ..)
                | Op::Math(_, result, ..)
                | Op::Negate(result, _)
                | Op::HighByte(result, _),
            ) if *result == value.register && !is_variable => *result = to,
            _ => self.ops.push(Op::Copy(to, value.register)),
        }
    }

    /// Add a jump whose target `land` fills in.
    fn jump(&mut self, op: impl FnOnce(u16) -> Op) -> usize {
        self.ops.push(op(0));
        self.ops.len() - 1
    }

    /// Let the jump go to the next operation.
    fn land(&mut self, jump: usize) {
        // Too long a plan is dropped in the end
        let here = self.ops.len() as u16;
        if let Some(Op::Jump(to) | Op::JumpUnless(_, to) | Op::JumpIf(_, to)) =
            self.ops.get_mut(jump)
        {
            *to = here;
        }
    }

    /// Jump away if the condition does not hold.
    fn condition(&mut self, ctx: &mut ExecCtx, expr: &Expr, depth: usize) -> Option<usize> {
        let value = self.expr(ctx, expr, depth)?;
        let truth = self.truth(ctx, value)?;
        Some(self.jump(|to| Op::JumpUnless(truth.register, to)))
    }

    fn truth(&mut self, ctx: &ExecCtx, value: Operand) -> Option<Operand> {
        match value.kind {
            Kind::List | Kind::Picture | Kind::Struct | Kind::Empty => None,
            Kind::Bool => Some(value),
            Kind::Number if ctx.strict_kickass => None,
            Kind::Number => {
                let zero = self.literal(0.0, Kind::Number)?;
                self.binary(BinaryOp::Ne, value, zero)
            }
        }
    }

    fn binary(&mut self, op: BinaryOp, a: Operand, b: Operand) -> Option<Operand> {
        use BinaryOp::*;
        let kind = match op {
            Eq | Ne if a.kind == b.kind => Kind::Bool,
            _ if a.kind != Kind::Number || b.kind != Kind::Number => return None,
            Lt | Le | Gt | Ge => Kind::Bool,
            Add | Sub | Mul | Div | Mod | Shl | Shr | BitAnd | BitOr | BitXor => Kind::Number,
            Eq | Ne | LogAnd | LogOr => return None,
        };
        let register = self.register(0.0)?;
        self.ops.push(if op == Mod {
            self.can_fail = true;
            Op::Modulo(register, a.register, b.register)
        } else {
            Op::Binary(op, register, a.register, b.register)
        });
        Some(Operand { register, kind })
    }

    /// The value of an expression, which can also be a list, a picture or a struct.
    fn value(&mut self, ctx: &mut ExecCtx, expr: &Expr, depth: usize) -> Option<Operand> {
        match (&expr.kind, method_call(expr)) {
            (ExprKind::Ident { .. }, _) => self
                .binding(ctx, expr)
                .map(|index| self.bindings[index].operand)
                .filter(|operand| operand.kind != Kind::Empty),
            (_, Some((list, "get", args))) => self.read_list(ctx, list, "get", args, depth),
            _ => self.expr(ctx, expr, depth),
        }
    }

    /// The number or boolean that is the value of an expression.
    fn expr(&mut self, ctx: &mut ExecCtx, expr: &Expr, depth: usize) -> Option<Operand> {
        if depth > MAX_DEPTH || self.ops.len() > MAX_OPS {
            return None;
        }
        let depth = depth + 1;
        match &expr.kind {
            ExprKind::Int(n) => self.literal(*n as f64, Kind::Number),
            ExprKind::Float(n) => self.literal(*n, Kind::Number),
            ExprKind::Bool(b) => self.literal(f64::from(u8::from(*b)), Kind::Bool),
            ExprKind::Ident { .. } => self
                .value(ctx, expr, depth)
                .filter(|operand| operand.kind.is_scalar()),
            ExprKind::Unary { op, expr: inner } => {
                let value = self.expr(ctx, inner, depth)?;
                self.unary(ctx, *op, value)
            }
            ExprKind::Binary { op, left, right }
                if matches!(op, BinaryOp::LogAnd | BinaryOp::LogOr) =>
            {
                let result = self.literal(0.0, Kind::Bool)?;
                let left = self.expr(ctx, left, depth)?;
                let left = self.truth(ctx, left)?;
                self.ops.push(Op::Copy(result.register, left.register));
                let end = self.jump(|to| match op {
                    BinaryOp::LogAnd => Op::JumpUnless(result.register, to),
                    _ => Op::JumpIf(result.register, to),
                });
                self.branches += 1;
                let right = self.expr(ctx, right, depth)?;
                self.branches -= 1;
                let right = self.truth(ctx, right)?;
                self.ops.push(Op::Copy(result.register, right.register));
                self.land(end);
                Some(result)
            }
            ExprKind::Binary { op, left, right } => {
                let left = self.expr(ctx, left, depth)?;
                let right = self.expr(ctx, right, depth)?;
                self.binary(*op, left, right)
            }
            ExprKind::Ternary {
                cond,
                then_expr,
                else_expr,
            } => {
                let register = self.register(0.0)?;
                let otherwise = self.condition(ctx, cond, depth)?;
                self.branches += 1;
                let first = self.expr(ctx, then_expr, depth)?;
                self.ops.push(Op::Copy(register, first.register));
                let end = self.jump(Op::Jump);
                self.land(otherwise);
                let second = self.expr(ctx, else_expr, depth)?;
                self.branches -= 1;
                self.ops.push(Op::Copy(register, second.register));
                self.land(end);
                let kind = first.kind;
                (kind == second.kind).then_some(Operand { register, kind })
            }
            ExprKind::Call { callee, args } => match method_call(expr) {
                Some((object, "getPixel", args)) => self.pixel(ctx, object, args, depth),
                Some((list, method, args)) => self
                    .read_list(ctx, list, method, args, depth)
                    .filter(|operand| operand.kind.is_scalar()),
                None => self.call(ctx, callee, args, depth),
            },
            ExprKind::Member { object, field } => {
                let object = self.object(ctx, object, depth)?;
                self.member(object, field)
            }
            _ => None,
        }
    }

    /// The object of a method call or a field.
    fn object(&mut self, ctx: &mut ExecCtx, expr: &Expr, depth: usize) -> Option<Operand> {
        // A scope of that name goes first, also one further out
        if ctx.try_resolve_scope_chain(expr).is_some() {
            return None;
        }
        if let ExprKind::Ident { name, .. } = &expr.kind {
            self.add_use(name, Meaning::NoScope);
        }
        self.value(ctx, expr, depth)
    }

    /// The list, picture or struct that the operand stands for.
    fn index(&self, object: Operand, wanted: Kind) -> Option<u16> {
        (object.kind == wanted).then(|| self.registers[usize::from(object.register)] as u16)
    }

    fn member(&mut self, object: Operand, field: &Name) -> Option<Operand> {
        let register = self.register(0.0)?;
        if let Some(index) = self.index(object, Kind::Struct) {
            let data = self.structs[usize::from(index)].data.as_ref()?;
            let slot = data.slot(field)?;
            let (kind, _) = Kind::of(&data.fields()[slot])?;
            self.can_fail = true;
            self.ops
                .push(Op::Field(register, index, u16::try_from(slot).ok()?, kind));
            return Some(Operand { register, kind });
        }
        let picture = self.index(object, Kind::Picture)? as u8;
        self.ops.push(match field.as_str() {
            "width" => Op::Width(register, picture),
            "height" => Op::Height(register, picture),
            _ => return None,
        });
        let kind = Kind::Number;
        Some(Operand { register, kind })
    }

    fn pixel(
        &mut self,
        ctx: &mut ExecCtx,
        picture: &Expr,
        args: &[Expr],
        depth: usize,
    ) -> Option<Operand> {
        let picture = self.object(ctx, picture, depth)?;
        let picture = self.index(picture, Kind::Picture)? as u8;
        let [x, y] = args else {
            return None;
        };
        let (x, y) = (self.expr(ctx, x, depth)?, self.expr(ctx, y, depth)?);
        if x.kind != Kind::Number || y.kind != Kind::Number {
            return None;
        }
        self.can_fail = true;
        let register = self.register(0.0)?;
        self.ops
            .push(Op::Pixel(register, picture, x.register, y.register));
        let kind = Kind::Number;
        Some(Operand { register, kind })
    }

    fn read_list(
        &mut self,
        ctx: &mut ExecCtx,
        list: &Expr,
        method: &str,
        args: &[Expr],
        depth: usize,
    ) -> Option<Operand> {
        let list = self.object(ctx, list, depth)?;
        let list = self.index(list, Kind::List)?;
        let register = self.register(0.0)?;
        let (op, kind) = match (method, args) {
            ("size", []) => (Op::Size(register, list), Kind::Number),
            ("get", [index]) => {
                let index = self.expr(ctx, index, depth)?;
                if index.kind != Kind::Number {
                    return None;
                }
                self.can_fail = true;
                // Most lists hold values of one kind
                let first = self.lists[usize::from(list)]
                    .data()
                    .borrow()
                    .first()
                    .cloned();
                if let Some(Value::StructInstance(data)) = &first {
                    let element = self.add_struct(data, true)?;
                    self.ops.push(Op::Element(element, list, index.register));
                    return self.literal(f64::from(element), Kind::Struct);
                }
                let kind = first.map_or(Some((Kind::Number, 0.0)), |v| Kind::of(&v))?.0;
                (Op::Get(register, list, index.register, kind), kind)
            }
            _ => return None,
        };
        self.ops.push(op);
        Some(Operand { register, kind })
    }

    fn change_list(
        &mut self,
        ctx: &mut ExecCtx,
        list: &Expr,
        method: &str,
        args: &[Expr],
    ) -> Option<()> {
        let list = self.object(ctx, list, 0)?;
        let list = self.index(list, Kind::List)?;
        self.lists[usize::from(list)].written = true;
        self.can_fail = true;
        // All arguments are evaluated before the list changes
        let values: Vec<Operand> = args
            .iter()
            .map(|arg| self.expr(ctx, arg, 0))
            .collect::<Option<_>>()?;
        match (method, &values[..]) {
            ("set", [index, value]) if index.kind == Kind::Number => {
                let op = Op::Set(list, index.register, value.register, value.kind);
                self.ops.push(op);
            }
            ("add", [_, ..]) => {
                let add = |value: &Operand| Op::Add(list, value.register, value.kind);
                self.ops.extend(values.iter().map(add));
            }
            _ => return None,
        }
        Some(())
    }

    fn unary(&mut self, ctx: &ExecCtx, op: UnaryOp, value: Operand) -> Option<Operand> {
        if op == UnaryOp::LogNot {
            let value = self.truth(ctx, value)?;
            let no = self.literal(0.0, Kind::Bool)?;
            return self.binary(BinaryOp::Eq, value, no);
        }
        if value.kind != Kind::Number {
            return None;
        }
        let (op, other) = match op {
            UnaryOp::Pos => return Some(value),
            UnaryOp::Neg | UnaryOp::HighByte => {
                let register = self.register(0.0)?;
                self.ops.push(if op == UnaryOp::Neg {
                    Op::Negate(register, value.register)
                } else {
                    Op::HighByte(register, value.register)
                });
                let kind = Kind::Number;
                return Some(Operand { register, kind });
            }
            UnaryOp::BitNot => (BinaryOp::BitXor, -1.0),
            UnaryOp::LowByte => (BinaryOp::BitAnd, 255.0),
            UnaryOp::LogNot => return None,
        };
        let other = self.literal(other, Kind::Number)?;
        self.binary(op, value, other)
    }

    fn call(
        &mut self,
        ctx: &mut ExecCtx,
        callee: &Expr,
        args: &[Expr],
        depth: usize,
    ) -> Option<Operand> {
        let ExprKind::Ident { name, root: false } = &callee.kind else {
            return None;
        };
        let start = ctx.lookup_start(false);
        if let Some(routine) = ctx.function_from(start, true, name, Some(args.len())) {
            self.add_use(name, Meaning::Function(args.len(), routine.clone()));
            return self.call_function(ctx, routine, args, depth);
        }
        let function = ctx.visible_math_function(name, args.len())?;
        self.add_use(name, Meaning::Math(args.len(), function));
        let mut operands = [0; 2];
        for (arg, operand) in args.iter().zip(&mut operands) {
            let value = self.expr(ctx, arg, depth)?;
            if value.kind != Kind::Number {
                return None;
            }
            *operand = value.register;
        }
        match function {
            MathFunction::Random => return None,
            MathFunction::Mod => self.can_fail = true,
            _ => {}
        }
        let register = self.register(0.0)?;
        self.ops
            .push(Op::Math(function, register, operands[0], operands[1]));
        Some(Operand {
            register,
            kind: Kind::Number,
        })
    }

    /// Make the body of a function a part of the plan.
    fn call_function(
        &mut self,
        ctx: &mut ExecCtx,
        routine: Rc<Routine>,
        args: &[Expr],
        depth: usize,
    ) -> Option<Operand> {
        if self.calls.len() == MAX_CALLS
            || self.calls.iter().any(|c| Rc::ptr_eq(&c.routine, &routine))
            || routine.body.len() > MAX_STATEMENTS
            || routine.params.len() > MAX_BINDINGS
            || !always_returns(&routine.body)
            || !routine.body.iter().all(|stmt| only_calculates(stmt, 0))
        {
            return None;
        }
        let values: Vec<Operand> = args
            .iter()
            .map(|arg| self.value(ctx, arg, depth))
            .collect::<Option<_>>()?;
        self.ops.push(Op::Call);
        self.call_count += 1;

        // The function sees its parameters and what is around its definition
        let first = self.bindings.len();
        let hidden: Vec<usize> = (0..first).filter(|&i| self.bindings[i].visible).collect();
        hidden
            .iter()
            .for_each(|&i| self.bindings[i].visible = false);
        // A `.return` or an error can have ended the function early so far
        self.branches += 1;
        let scope = std::mem::replace(&mut ctx.names.current_scope, routine.def_scope);
        let result = self.function_body(ctx, routine, &values);
        ctx.names.current_scope = scope;
        self.branches -= 1;
        self.bindings[first..]
            .iter_mut()
            .for_each(|b| b.visible = false);
        hidden.iter().for_each(|&i| self.bindings[i].visible = true);
        result
    }

    fn function_body(
        &mut self,
        ctx: &mut ExecCtx,
        routine: Rc<Routine>,
        args: &[Operand],
    ) -> Option<Operand> {
        for (name, &value) in routine.params.iter().zip(args) {
            if self.find(name).is_some() {
                return None;
            }
            let operand = self.copy(value)?;
            self.bind(Binding {
                name: name.clone(),
                operand,
                owner: None,
                is_variable: true,
                written: true,
                visible: true,
                is_noted: false,
                in_condition: false,
                was_read: false,
            })?;
        }
        let register = self.register(0.0)?;
        self.calls.push(Call {
            routine: routine.clone(),
            register,
            kind: None,
            returns: Vec::new(),
        });
        self.statements(ctx, &routine.body, 0)?;
        let call = self.calls.pop()?;
        // The only `.return` is the last operation already
        if call.returns.len() == 1 && call.returns[0] + 1 == self.ops.len() {
            self.ops.pop();
        }
        call.returns.iter().for_each(|&jump| self.land(jump));
        Some(Operand {
            register,
            kind: call.kind?,
        })
    }

    fn return_from_call(&mut self, value: Operand) -> Option<()> {
        let call = self.calls.last_mut()?;
        if *call.kind.get_or_insert(value.kind) != value.kind {
            return None;
        }
        let register = call.register;
        self.store(register, value);
        let jump = self.jump(Op::Jump);
        self.calls.last_mut()?.returns.push(jump);
        Some(())
    }

    /// Scopes in a function are gone when it ends, and are not counted.
    fn step(&mut self, op: fn(u16) -> Op, name: Option<&Name>, span: &SourceSpan) {
        if self.calls.is_empty() {
            self.ops.push(op(self.steps.len() as u16));
            self.steps.push(path_step(name, span));
        }
    }

    /// Run the whole loop, or the body once. `iterations` counts those of this loop so far.
    fn run(&mut self, ctx: &mut ExecCtx, iterations: &mut usize) -> Outcome {
        // Only the first time after `rebind`: then other statements can change the variables
        let is_loaded = std::mem::take(&mut self.is_loaded);
        // The plan makes no scopes or symbols, so near a limit it could run where they don't fit
        if ctx.names.scopes.count() + 2 * MAX_DEPTH * (MAX_CALLS + 1) >= MAX_SCOPES
            || !ctx.budget.has_memory_for(self.constant_bytes)
        {
            return Outcome::Skipped;
        }
        // Statements that ran without the plan may have changed the variables. Bail out before any
        // writes if a variable got another type or depends on a later definition.
        let is_loaded = is_loaded
            || (0..self.bindings.len()).all(|index| {
                let binding = &self.bindings[index];
                let Some(id) = binding.owner else {
                    return true;
                };
                let var = ctx.names.scopes[id].vars.get(&binding.name);
                var.is_some_and(|var| !var.forward && self.load(index, &var.value))
            });
        if !is_loaded {
            return Outcome::Skipped;
        }
        let can_use = |list: &LoopList| {
            list.data
                .as_ref()
                .is_some_and(|data| !data.depends_on_later() && !(list.written && data.is_locked()))
        };
        if !self.lists.iter().all(can_use) {
            return Outcome::Skipped;
        }
        // Calls count as iterations of the pass
        let left = ctx.budget.iterations_left();
        if self.call_count > left {
            return Outcome::Skipped;
        }
        let limit = MAX_LOOP_ITERATIONS.saturating_sub(*iterations);
        let keeps_scopes = ctx.names.transient_base.is_none();
        let first_scope = ctx.pass.anon_scope_seq;
        // Bindings of the previous pass at this position must be kept
        let is_kept = |ctx: &ExecCtx, scopes: usize| {
            keeps_scopes
                && ctx
                    .names
                    .anon_scopes
                    .contains_key(&(ctx.names.current_scope, first_scope + scopes + 1))
        };
        // Count anonymous scopes, so that later ones get the same number in every pass
        let (mut entered, mut scopes, mut called) = (0, 0, 0);
        let mut path = ctx.pass.path;
        if !self.is_whole {
            if is_kept(ctx, 0) {
                return Outcome::Skipped;
            }
            scopes = 1;
            path = extend_path(path, first_scope + 1, self.steps[0]);
            self.save();
        }
        let mut before = (0, 0, 0, ctx.pass.path);
        let mut next = 0;
        let mut returned = None;
        let outcome = loop {
            let op = self.ops[next];
            next += 1;
            let registers = &mut self.registers[..];
            let get = |registers: &[f64], r: Register| registers[usize::from(r)];
            match op {
                Op::Binary(op, to, a, b) => {
                    registers[usize::from(to)] =
                        number_op(op, get(registers, a), get(registers, b));
                }
                Op::Modulo(to, a, b) => {
                    let divisor = get(registers, b);
                    if divisor == 0.0 {
                        break Outcome::GaveUp;
                    }
                    registers[usize::from(to)] =
                        number_op(BinaryOp::Mod, get(registers, a), divisor);
                }
                Op::Math(function, to, a, b) => {
                    let result = pure_math(function, get(registers, a), get(registers, b));
                    let Some(result) = result else {
                        break Outcome::GaveUp;
                    };
                    registers[usize::from(to)] = result;
                }
                Op::Negate(to, from) => registers[usize::from(to)] = -get(registers, from),
                Op::HighByte(to, from) => {
                    // In one step: a shifted value can have more digits than a register holds
                    let byte = (get(registers, from) as i64 >> 8) & 255;
                    registers[usize::from(to)] = byte as f64;
                }
                Op::Copy(to, from) => registers[usize::from(to)] = get(registers, from),
                Op::Size(to, list) => {
                    let size = self.lists[usize::from(list)].data().borrow().len();
                    registers[usize::from(to)] = size as f64;
                }
                Op::Get(to, list, index, kind) => {
                    let items = self.lists[usize::from(list)].data().borrow();
                    let item = usize::try_from(get(registers, index) as i64)
                        .ok()
                        .and_then(|i| items.get(i))
                        .and_then(Kind::of);
                    match item {
                        Some((found, n)) if found == kind => registers[usize::from(to)] = n,
                        _ => break Outcome::GaveUp,
                    }
                }
                Op::Set(list, index, value, kind) => {
                    let value = kind.value(get(registers, value));
                    let mut items = self.lists[usize::from(list)].data().borrow_mut();
                    let index = usize::try_from(get(registers, index) as i64).ok();
                    let Some((index, item)) = index.and_then(|i| Some((i, items.get_mut(i)?)))
                    else {
                        break Outcome::GaveUp;
                    };
                    let old = std::mem::replace(item, value);
                    self.undo.push(Undo::Set(list, index, old));
                }
                Op::Add(list, value, kind) => {
                    let data = self.lists[usize::from(list)].data();
                    if data.borrow().len() >= MAX_LIST_SIZE {
                        break Outcome::GaveUp;
                    }
                    data.grow(1);
                    if !ctx.budget.has_memory_for(self.constant_bytes) {
                        data.shrink();
                        break Outcome::GaveUp;
                    }
                    data.borrow_mut().push(kind.value(get(registers, value)));
                    self.undo.push(Undo::Add(list));
                }
                Op::Pixel(to, picture, x, y) => {
                    let (x, y) = (get(registers, x) as i64, get(registers, y) as i64);
                    let Ok(color) = self.pictures[usize::from(picture)].get_pixel(x, y) else {
                        break Outcome::GaveUp;
                    };
                    registers[usize::from(to)] = f64::from(color);
                }
                Op::Width(to, picture) => {
                    registers[usize::from(to)] = self.pictures[usize::from(picture)].width as f64;
                }
                Op::Height(to, picture) => {
                    registers[usize::from(to)] = self.pictures[usize::from(picture)].height as f64;
                }
                Op::Element(to, list, index) => {
                    let items = self.lists[usize::from(list)].data().borrow();
                    let item = usize::try_from(get(registers, index) as i64)
                        .ok()
                        .and_then(|i| items.get(i));
                    let element = &mut self.structs[usize::from(to)];
                    match item {
                        Some(Value::StructInstance(data))
                            if Rc::ptr_eq(data.layout(), &element.layout) =>
                        {
                            element.data = Some(data.clone());
                        }
                        _ => break Outcome::GaveUp,
                    }
                }
                Op::Field(to, data, slot, kind) => {
                    let field = self.structs[usize::from(data)]
                        .data
                        .as_ref()
                        .and_then(|data| Kind::of(&data.fields()[usize::from(slot)]));
                    match field {
                        Some((found, n)) if found == kind => registers[usize::from(to)] = n,
                        _ => break Outcome::GaveUp,
                    }
                }
                Op::Jump(to) => next = usize::from(to),
                Op::JumpUnless(value, to) => {
                    if get(registers, value) == 0.0 {
                        next = usize::from(to);
                    }
                }
                Op::JumpIf(value, to) => {
                    if get(registers, value) != 0.0 {
                        next = usize::from(to);
                    }
                }
                Op::Begin => {
                    let is_over = entered == limit || entered + called + self.call_count >= left;
                    if is_over || is_kept(ctx, scopes) {
                        break Outcome::Skipped;
                    }
                    before = (entered, scopes, called, path);
                    self.save();
                }
                Op::Enter => {
                    entered += 1;
                    scopes += 1;
                    path = extend_path(path, first_scope + scopes, self.steps[0]);
                }
                Op::EnterIf(step) => {
                    scopes += 1;
                    path = extend_path(path, first_scope + scopes, self.steps[usize::from(step)]);
                }
                Op::Define(step) => {
                    path = extend_path(path, first_scope + scopes, self.steps[usize::from(step)]);
                }
                Op::Call => called += 1,
                Op::Note(index) => self.bindings[usize::from(index)].was_read = true,
                Op::Return(value, kind) => {
                    returned = Some(kind.value(get(registers, value)));
                    break Outcome::Finished;
                }
                Op::End => break Outcome::Finished,
            }
        };
        if outcome == Outcome::GaveUp {
            (entered, scopes, called, path) = before;
            self.registers.copy_from_slice(&self.saved);
            self.undo_changes();
        }
        self.undo.clear();
        self.release_elements();
        for binding in self.bindings.iter().filter(|b| b.written) {
            if let Some(var) = binding
                .owner
                .and_then(|id| ctx.names.scopes[id].vars.get_mut(&binding.name))
            {
                let Operand { register, kind } = binding.operand;
                var.value = kind.value(self.registers[usize::from(register)]);
            }
        }
        let has_run = entered > 0 || (!self.is_whole && outcome == Outcome::Finished);
        let is_over = outcome == Outcome::Finished;
        for binding in &mut self.bindings {
            let is_first = !self.has_noted
                && binding.is_noted
                && (has_run || (is_over && binding.in_condition));
            if std::mem::take(&mut binding.was_read) || is_first {
                ctx.note_lookup(&binding.name, false);
            }
        }
        self.has_noted |= has_run;
        ctx.budget.add_iterations(entered + called);
        *iterations += entered;
        if keeps_scopes {
            ctx.pass.anon_scope_seq += scopes;
            ctx.pass.path = path;
        }
        if returned.is_some() {
            ctx.pass.return_value = returned;
        }
        outcome
    }

    fn save(&mut self) {
        if self.can_fail {
            self.saved.clear();
            self.saved.extend_from_slice(&self.registers);
        }
        self.undo.clear();
    }

    fn undo_changes(&mut self) {
        for change in self.undo.drain(..).rev() {
            match change {
                Undo::Add(list) => {
                    let data = self.lists[usize::from(list)].data();
                    data.borrow_mut().pop();
                    data.shrink();
                }
                Undo::Set(list, index, old) => {
                    self.lists[usize::from(list)].data().borrow_mut()[index] = old;
                }
            }
        }
    }
}

impl Binding {
    /// Declared in the loop body.
    fn is_local(&self) -> bool {
        self.owner.is_none() && self.written
    }
}
