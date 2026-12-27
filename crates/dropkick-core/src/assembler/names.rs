//! Name resolution for -noeval. Do not execute user expressions, load assets,
//! invoke plugins or expand loops. Labels are visible before their declaration,
//! while variables and constants enter scope at the declaration.
use super::*;

pub(super) fn check(auto: &[Stmt], source: &[Stmt], diagnostics: &mut Vec<Diagnostic>) {
    let mut builtins = Scope::new(None, false);
    populate_builtin_constants(&mut builtins);
    let mut root = Names::default();
    root.values.extend(builtins.symbols.into_keys());
    root.values.insert("cmdLineVars".into());
    root.collect(auto);
    root.collect(source);
    root.exports(source);
    let mut resolver = Resolver {
        scopes: vec![root],
        diagnostics,
    };
    resolver.statements(source);
}

#[derive(Default)]
struct Names {
    values: HashSet<String>,
    functions: HashMap<String, HashSet<usize>>,
    macros: HashMap<String, HashSet<usize>>,
    commands: HashSet<String>,
    multi: HashMap<String, (usize, usize)>,
    namespaces: HashMap<String, Names>,
}

// A second .filenamespace starts a sibling, not another nesting level.
fn file_sections(body: &[Stmt]) -> impl Iterator<Item = (Option<&str>, &[Stmt])> {
    body.chunk_by(|_, next| !matches!(next.kind, StmtKind::FileNamespace { .. }))
        .map(|part| match &part[0].kind {
            StmtKind::FileNamespace { name } => (Some(name.as_str()), &part[1..]),
            _ => (None, part),
        })
}

impl Names {
    fn collect(&mut self, body: &[Stmt]) {
        for (name, part) in file_sections(body) {
            if let Some(name) = name {
                self.namespace(name, part);
            } else {
                self.collect_local(part);
            }
        }
    }

    fn collect_local(&mut self, body: &[Stmt]) {
        use StmtKind::*;
        for stmt in body {
            match &stmt.kind {
                Namespace { name, body } => self.namespace(name, body),
                Label { name, .. } | LabelAssign { name, .. } => {
                    self.values.insert(name.clone());
                }
                MultiLabel { name } => {
                    self.multi.entry(name.clone()).or_default().0 += 1;
                }
                MacroCall { label, .. } | ScopeBlock { label, .. } => self.label(label),
                Instruction {
                    label, arg_label, ..
                } => {
                    self.label(label);
                    self.label(arg_label);
                }
                FunctionDef { name, params, .. } => {
                    self.functions
                        .entry(name.clone())
                        .or_default()
                        .insert(params.len());
                }
                StructDef { name, fields } => {
                    self.functions
                        .entry(name.clone())
                        .or_default()
                        .extend([0, fields.len()]);
                }
                MacroDef { name, params, .. } => {
                    self.macros
                        .entry(name.clone())
                        .or_default()
                        .insert(params.len());
                }
                PseudoCmdDef { name, .. } => {
                    self.commands.insert(name.clone());
                }
                FileBlock { body, .. }
                | ZeroPage(body)
                | PseudoPc { body, .. }
                | Modify { body, .. } => with_stack(|| self.collect(body)),
                _ => {}
            }
        }
    }
    fn namespace(&mut self, name: &str, body: &[Stmt]) {
        self.values.insert(name.to_owned());
        let child = self.namespaces.entry(name.to_owned()).or_default();
        with_stack(|| child.collect(body));
    }

    /// Root-qualified declarations escape even multiple nested namespaces.
    fn exports(&mut self, body: &[Stmt]) {
        use StmtKind::*;
        for stmt in body {
            match &stmt.kind {
                Label { name, root: true }
                | LabelAssign {
                    name, root: true, ..
                } => {
                    self.values.insert(name.clone());
                }
                FunctionDef {
                    name,
                    params,
                    root: true,
                    ..
                } => {
                    self.functions
                        .entry(name.clone())
                        .or_default()
                        .insert(params.len());
                }
                MacroDef {
                    name,
                    params,
                    root: true,
                    ..
                } => {
                    self.macros
                        .entry(name.clone())
                        .or_default()
                        .insert(params.len());
                }
                Namespace { body, .. }
                | FileBlock { body, .. }
                | ScopeBlock { body, .. }
                | ZeroPage(body)
                | PseudoPc { body, .. } => with_stack(|| self.exports(body)),
                _ => {}
            }
        }
    }

    fn label(&mut self, label: &Option<(String, bool)>) {
        if let Some((name, _)) = label {
            self.values.insert(name.clone());
        }
    }
}

struct Resolver<'a> {
    scopes: Vec<Names>,
    diagnostics: &'a mut Vec<Diagnostic>,
}

impl Resolver<'_> {
    fn missing(&mut self, code: DiagnosticCode, what: &str, name: &str, span: &SourceSpan) {
        if self.diagnostics.len() < MAX_DIAGNOSTICS {
            self.diagnostics.push(
                Diagnostic::error(format!("Unknown {what} '{name}'"), span.clone()).with_code(code),
            );
        }
    }

    fn expr(&mut self, e: &Expr) {
        use ExprKind::*;
        with_stack(|| match &e.kind {
            Ident { name, root } => {
                if !self.visible(*root, |scope| scope.values.contains(name)) {
                    self.missing(DiagnosticCode::UnknownSymbol, "symbol", name, &e.span);
                }
            }
            MultiLabelRef { name, offset } => {
                let found = self.scopes.iter().rev().find_map(|s| s.multi.get(name));
                let available = found.map_or(0, |(total, seen)| {
                    if *offset > 0 {
                        total.saturating_sub(*seen)
                    } else {
                        *seen
                    }
                });
                if available < offset.unsigned_abs() as usize {
                    self.missing(
                        DiagnosticCode::UnknownSymbol,
                        "symbol",
                        &format!(
                            "!{name}{}",
                            if *offset > 0 { "+" } else { "-" }
                                .repeat(offset.unsigned_abs() as usize)
                        ),
                        &e.span,
                    );
                }
            }
            Unary { expr, .. } | IncDec { target: expr, .. } | Member { object: expr, .. } => {
                self.expr(expr)
            }
            Binary { left, right, .. }
            | Assign {
                target: left,
                value: right,
                ..
            } => {
                self.expr(left);
                self.expr(right);
            }
            Ternary {
                cond,
                then_expr,
                else_expr,
            } => {
                self.expr(cond);
                self.expr(then_expr);
                self.expr(else_expr);
            }
            Call { callee, args } => {
                if let Ident { name, root } = &callee.kind {
                    self.check_call(name, *root, args.len(), false, &callee.span);
                } else {
                    self.expr(callee);
                }
                self.expressions(args);
            }
            Int(_) | Float(_) | Bool(_) | StringLit(_) | CharLit(_) | Pc => {}
        });
    }

    fn check_call(
        &mut self,
        name: &str,
        root: bool,
        arity: usize,
        is_macro: bool,
        span: &SourceSpan,
    ) {
        let mut known = false;
        if !is_macro {
            match stdlib::builtin_arity(name, arity) {
                Some(true) => return,
                Some(false) => known = true,
                None => {}
            }
        }
        let accepts = self.visible(root, |scope| {
            let entries = if is_macro {
                &scope.macros
            } else {
                &scope.functions
            };
            if let Some(arities) = entries.get(name) {
                known = true;
                return arities.contains(&arity);
            }
            false
        });
        if accepts {
            return;
        }
        let (code, kind) = if is_macro {
            (DiagnosticCode::UnknownMacro, "macro")
        } else {
            (DiagnosticCode::UnknownFunction, "function")
        };
        if !known {
            self.missing(code, kind, name, span);
        } else if self.diagnostics.len() < MAX_DIAGNOSTICS {
            self.diagnostics.push(
                Diagnostic::error(
                    format!("Invalid number of arguments for {kind} '{name}'"),
                    span.clone(),
                )
                .with_code(DiagnosticCode::InvalidArgumentCount),
            );
        }
    }

    fn visible(&self, root: bool, mut lookup: impl FnMut(&Names) -> bool) -> bool {
        if root {
            lookup(&self.scopes[0])
        } else {
            self.scopes.iter().rev().any(lookup)
        }
    }
    fn expressions<'a>(&mut self, exprs: impl IntoIterator<Item = &'a Expr>) {
        for e in exprs {
            self.expr(e);
        }
    }
    fn block(&mut self, body: &[Stmt], params: &[String]) {
        let mut local = Names::default();
        local.collect(body);
        local.values.extend(params.iter().cloned());
        self.scopes.push(local);
        self.statements(body);
        self.scopes.pop();
    }
    fn bind(&mut self, name: &str, root: bool) {
        let index = if root { 0 } else { self.scopes.len() - 1 };
        self.scopes[index].values.insert(name.to_owned());
    }
    fn statements(&mut self, body: &[Stmt]) {
        for (name, part) in file_sections(body) {
            if let Some(name) = name {
                with_stack(|| self.namespace(name, part));
            } else {
                for stmt in part {
                    with_stack(|| self.statement(stmt));
                }
            }
        }
    }
    fn namespace(&mut self, name: &str, body: &[Stmt]) {
        let names = self
            .scopes
            .last_mut()
            .unwrap()
            .namespaces
            .remove(name)
            .unwrap_or_default();
        self.scopes.push(names);
        self.statements(body);
        let names = self.scopes.pop().unwrap();
        self.scopes
            .last_mut()
            .unwrap()
            .namespaces
            .insert(name.to_owned(), names);
    }
    fn statement(&mut self, stmt: &Stmt) {
        use StmtKind::*;
        match &stmt.kind {
            MultiLabel { name } => {
                self.scopes
                    .last_mut()
                    .unwrap()
                    .multi
                    .entry(name.clone())
                    .or_default()
                    .1 += 1;
            }
            Label { .. } | StructDef { .. } | Cpu { .. } | FileNamespace { .. } => {}
            Namespace { name, body } => self.namespace(name, body),
            ScopeBlock { body, .. } => self.block(body, &[]),
            FileBlock { body, .. } | ZeroPage(body) => self.statements(body),
            SetPc { addr, name, .. } => {
                self.expr(addr);
                self.expressions(name);
            }
            PseudoPc { addr, body } => {
                self.expr(addr);
                self.statements(body);
            }
            Instruction { mnemonic, args, .. } => {
                if ![
                    super::Cpu::Mos6502,
                    super::Cpu::Dtv,
                    super::Cpu::Cmos65c02,
                    super::Cpu::Mega,
                ]
                .iter()
                .any(|cpu| cpu.recognizes(mnemonic))
                    && !self.visible(false, |scope| scope.commands.contains(mnemonic))
                {
                    self.missing(
                        DiagnosticCode::UnknownInstruction,
                        "instruction or pseudocommand",
                        mnemonic,
                        &stmt.span,
                    );
                }
                self.expressions(args.iter().map(|arg| instructions::split_cmd_arg(arg).1));
            }
            MacroCall { name, args, .. } => {
                if let ExprKind::Ident { name: id, root } = &name.kind {
                    self.check_call(id, *root, args.len(), true, &name.span);
                } else {
                    self.expr(name);
                }
                self.expressions(args);
            }
            Data { values, .. } => self.expressions(values),
            Fill { count, expr, .. } => {
                self.expr(count);
                self.scopes.push(Names::default());
                self.bind("i", false);
                self.expressions(expr);
                self.scopes.pop();
            }
            Align { boundary, trail } => {
                self.expr(boundary);
                self.expressions(trail);
            }
            LabelAssign { value, body, .. } => {
                self.expr(value);
                if let Some(body) = body {
                    self.block(body, &[]);
                }
            }
            ConstDecl { name, root, value } => {
                self.expr(value);
                self.bind(name, *root);
            }
            VarDecl { name, root, value } => {
                self.expressions(value);
                self.bind(name, *root);
            }
            Eval { expr }
            | Print { expr, .. }
            | Error { expr }
            | Encoding { name: expr }
            | MemBlock(expr)
            | Plugin { spec: expr, .. } => self.expr(expr),
            If {
                cond,
                then_body,
                else_body,
            } => {
                self.expr(cond);
                self.block(then_body, &[]);
                if let Some(body) = else_body {
                    self.block(body, &[]);
                }
            }
            For {
                inits,
                cond,
                steps,
                body,
            } => {
                self.scopes.push(Names::default());
                for init in inits {
                    match init {
                        ForInit::VarDecl(name, value) => {
                            self.expr(value);
                            self.bind(name, false);
                        }
                        ForInit::Expr(expr) => self.expr(expr),
                    }
                }
                self.expressions(cond);
                self.expressions(steps);
                self.block(body, &[]);
                self.scopes.pop();
            }
            While { cond, body } => {
                self.expr(cond);
                self.block(body, &[]);
            }
            MacroDef { params, body, .. }
            | FunctionDef { params, body, .. }
            | PseudoCmdDef { params, body, .. } => self.block(body, params),
            Return { value } => self.expressions(value),
            ImportData {
                path,
                start,
                length,
                ..
            } => {
                self.expr(path);
                self.expressions(start);
                self.expressions(length);
            }
            Segment {
                params, block_name, ..
            } => {
                self.expressions(params.iter().flatten().map(|(_, e)| e));
                self.expressions(block_name);
            }
            SegmentDef { params, .. } | SegmentOut { params } | FileOut { params } => {
                self.expressions(params.iter().map(|(_, e)| e))
            }
            Disk { params, rows } => {
                self.expressions(params.iter().chain(rows.iter().flatten()).map(|(_, e)| e))
            }
            EnumDef { entries } => {
                for (name, value) in entries {
                    self.expressions(value);
                    self.bind(name, false);
                }
            }
            ErrorIf { cond, msg } => {
                self.expr(cond);
                self.expr(msg);
            }
            Assert {
                msg,
                actual,
                expected,
            } => {
                self.expr(msg);
                for target in [actual, expected] {
                    match target {
                        AssertTarget::Expr(e) => self.expr(e),
                        AssertTarget::Block(body) => self.block(body, &[]),
                    }
                }
            }
            // An expected-error target may intentionally reference an unknown name.
            AssertError { msg, .. } => self.expr(msg),
            Modify { args, body, .. } => {
                self.expressions(args);
                self.statements(body);
            }
            Define { names, body } => {
                self.block(body, &[]);
                for name in names {
                    self.bind(name, false);
                }
            }
            Break { cond } => self.expressions(cond),
            Watch { args } => self.expressions(args.iter().flatten()),
        }
    }
}
