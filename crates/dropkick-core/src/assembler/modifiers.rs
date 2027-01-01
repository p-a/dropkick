use super::*;

// A Rust callback can inspect types and block boundaries even when the
// flattened payload and command-line argument strings are identical.
#[derive(Hash, PartialEq, Eq)]
enum ArgumentKey {
    Number(u64),
    Bool(bool),
    String(String),
}

#[derive(Hash, PartialEq, Eq)]
struct BlockKey {
    name: String,
    start: u32,
    bytes: Vec<u8>,
    is_virtual: bool,
    span: SourceSpan,
}

#[derive(Hash, PartialEq, Eq)]
pub(super) struct ModifierKey {
    name: String,
    address: u32,
    blocks: Vec<BlockKey>,
    args: Vec<ArgumentKey>,
}

impl ModifierKey {
    fn new(input: &ModifierInput<'_>) -> Self {
        Self {
            name: input.name.to_string(),
            address: input.start_addr,
            // Block order and contents also determine the flattened bytes.
            blocks: input
                .blocks
                .iter()
                .map(|b| BlockKey {
                    name: b.name.clone(),
                    start: b.start,
                    bytes: b.bytes.clone(),
                    is_virtual: b.is_virtual,
                    span: b.span.clone(),
                })
                .collect(),
            args: input
                .args
                .iter()
                .map(|arg| match arg {
                    ModifierArg::Number(n) => ArgumentKey::Number(n.to_bits()),
                    ModifierArg::Bool(b) => ArgumentKey::Bool(*b),
                    ModifierArg::String(s) => ArgumentKey::String(s.clone()),
                })
                .collect(),
        }
    }

    fn retained_bytes(&self) -> usize {
        self.name.len()
            + self
                .blocks
                .iter()
                .map(|b| size_of::<BlockKey>() + b.bytes.len() + b.name.len())
                .sum::<usize>()
            + self
                .args
                .iter()
                .map(|a| {
                    size_of::<ArgumentKey>()
                        + match a {
                            ArgumentKey::String(s) => s.len(),
                            _ => 0,
                        }
                })
                .sum::<usize>()
    }
}

impl<'a> ExecCtx<'a> {
    pub(super) fn exec_plugin(
        &mut self,
        kind: PluginDeclKind,
        name: Option<&String>,
        spec: &Expr,
        span: &SourceSpan,
    ) {
        let spec = self.eval_expr(spec);
        if spec.is_unresolved() {
            self.pass.convergence.unresolved += 1;
            return;
        }
        let Some(spec) = self.checked_text(&spec, span) else {
            return;
        };
        let plugin_spec = match kind {
            PluginDeclKind::Exec => PluginSpec::Exec {
                name: name.cloned().unwrap_or_default(),
                command: spec,
            },
            PluginDeclKind::Wasm | PluginDeclKind::Auto => PluginSpec::Wasm {
                name: name.cloned(),
                path: self.resolve_asset_path(&spec),
            },
        };
        if !self.modifiers.registered.contains(&plugin_spec) {
            match self.plugins.register_plugin(&plugin_spec, self.vfs) {
                Ok(()) => {
                    self.modifiers.registered.insert(plugin_spec);
                    // The next pass can use it from the start
                    self.reject_trial();
                    self.pass.hidden_changes = true;
                }
                Err(e) => self.error_code(DiagnosticCode::PluginLoad, e, span),
            }
        }
    }

    pub(super) fn modifier_arg(&mut self, value: &Value, span: &SourceSpan) -> Option<ModifierArg> {
        match value {
            Value::Forward(inner) => self.modifier_arg(inner, span),
            Value::Number(_) | Value::Bool(_) => Some(ModifierArg::from_value(value)),
            _ => self.checked_text(value, span).map(ModifierArg::String),
        }
    }

    pub(super) fn exec_modify(
        &mut self,
        name: &str,
        args: &[Expr],
        body: &[Stmt],
        span: &SourceSpan,
    ) {
        let values: Vec<Value> = args.iter().map(|a| self.eval_expr(a)).collect();
        let start_pc = self.memory.output.pc;
        let mut blocks = self.capture_blocks(body, "a .modify block");
        if self.strict_kickass {
            blocks.retain(MemoryBlock::has_data);
        }
        if values.iter().any(Value::is_unresolved) {
            self.pass.convergence.unresolved += 1;
            return;
        }

        let Some(mod_args) = values
            .iter()
            .zip(args)
            .map(|(value, arg)| self.modifier_arg(value, &arg.span))
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        let (addr, bytes) = flatten_captured_blocks(&blocks, start_pc);
        let input = ModifierInput {
            name,
            start_addr: addr,
            bytes: &bytes,
            blocks: &blocks,
            args: &mod_args,
        };
        let cache_key = ModifierKey::new(&input);
        if let Some(cached) = self.modifiers.cache.get(&cache_key).cloned() {
            self.emit_bytes(&cached);
            return;
        }
        match self.plugins.run_modifier(&input) {
            Ok(out) => {
                self.emit_bytes(&out);
                self.charge_cache(out.len() + cache_key.retained_bytes());
                self.modifiers.cache.insert(cache_key, out);
            }
            Err(e) => self.error_code(DiagnosticCode::PluginExecution, e, span),
        }
    }
}
