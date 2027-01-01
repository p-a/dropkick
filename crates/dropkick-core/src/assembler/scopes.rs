use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SymbolKind {
    Constant,
    Label,
    Operand,
    Assigned,
}

pub(super) fn symbol_bytes(name: &str) -> usize {
    name.len() + std::mem::size_of::<Symbol>()
}

/// Tables with room for more variables are not kept.
const MAX_SPARE_VARS: usize = 7;

/// Only the scope allocator can change the set of valid indices.
pub(super) struct Scopes {
    entries: Vec<Scope>,
}

impl Scopes {
    pub(super) fn count(&self) -> usize {
        self.entries.len()
    }
}

impl Default for Scopes {
    fn default() -> Self {
        let mut root = Scope::new(None, false);
        populate_builtin_constants(&mut root);
        Self {
            entries: vec![root],
        }
    }
}

impl Scopes {
    pub(super) fn get(&self, id: ScopeId) -> Option<&Scope> {
        self.entries.get(id.0)
    }
}

impl std::ops::Index<ScopeId> for Scopes {
    type Output = Scope;
    fn index(&self, id: ScopeId) -> &Scope {
        &self.entries[id.0]
    }
}

impl std::ops::IndexMut<ScopeId> for Scopes {
    fn index_mut(&mut self, id: ScopeId) -> &mut Scope {
        &mut self.entries[id.0]
    }
}

impl<'a> ExecCtx<'a> {
    fn push_scope(&mut self, parent: ScopeId) -> ScopeId {
        if self.names.scopes.entries.len() >= MAX_SCOPES {
            self.fatal(format!("More than {MAX_SCOPES} label scopes"));
        }
        self.names.push(parent, self.pass.number)
    }

    /// A scope whose variables are gone when it ends, so its table can be used again.
    fn push_short_scope(&mut self, parent: ScopeId) -> ScopeId {
        let id = self.push_scope(parent);
        self.names.scopes[id].vars = std::mem::take(&mut self.names.spare_vars);
        id
    }

    /// Get or create the scope `owner.name`, resolving outer names through `parent`.
    pub(super) fn named_scope(&mut self, owner: ScopeId, name: &Name, parent: ScopeId) -> ScopeId {
        self.pass.note_path(Some(name), &self.lines.stmt_span);
        if let Some(&id) = self.names.scopes[owner].children.get(name) {
            self.names.scopes[id].parent = Some(parent);
            self.names.scopes[id].last_pass = self.pass.number;
            return id;
        }
        let depth = self.names.scopes[owner].named_depth + 1;
        if depth > MAX_NAMED_DEPTH {
            self.fatal(format!(
                "Named scopes are nested more than {MAX_NAMED_DEPTH} deep"
            ));
        }
        let id = self.push_scope(parent);
        self.names.scopes[id].named_depth = depth;
        self.names.scopes[owner].children.insert(name.clone(), id);
        self.names.uses_mut(name).scope = true;
        if self.names.transient_base.is_some_and(|base| owner.0 < base) {
            self.names.transient_links.push((owner, name.clone()));
        }
        id
    }

    pub(super) fn in_scope(&mut self, scope: ScopeId, run: impl FnOnce(&mut Self)) {
        let saved = std::mem::replace(&mut self.names.current_scope, scope);
        run(self);
        self.names.current_scope = saved;
    }

    /// Only keep anonymous scopes needed for later lookups or passes. A loop
    /// can have more iterations than the maximum number of live scopes.
    pub(super) fn in_anon_scope(
        &mut self,
        parent: ScopeId,
        transparent: bool,
        run: impl FnOnce(&mut Self),
    ) {
        let mut key = None;
        let mut existing = None;
        if self.names.transient_base.is_none() {
            self.pass.anon_scope_seq += 1;
            self.pass.note_path(None, &self.lines.stmt_span);
            key = Some((parent, self.pass.anon_scope_seq));
            existing = self
                .names
                .anon_scopes
                .get(&(parent, self.pass.anon_scope_seq))
                .copied();
        }
        let id = existing.unwrap_or_else(|| self.push_short_scope(parent));
        self.names.scopes[id].last_pass = self.pass.number;
        self.names.scopes[id].is_transparent = transparent;
        self.names.scopes[id].local_constants = existing.is_none() && key.is_some();
        let named_depth = self.names.scopes[parent].named_depth;
        self.names.scopes[id].named_depth = named_depth;
        let first_label = self.pass.multilabels.len();
        self.in_scope(id, run);

        let scope = &self.names.scopes[id];
        let scope_is_pinned = scope.is_pinned;
        let in_use = scope_is_pinned
            || (!scope.is_transient
                && ((!scope.symbols.is_empty() && !scope.local_constants)
                    || !scope.children.is_empty()
                    || scope.defs.is_some()))
            || self
                .pass
                .multilabels
                .get(first_label..)
                .is_some_and(|new| new.iter().any(|l| l.scope == id));
        if !in_use && existing.is_none() && id.0 + 1 == self.names.scopes.entries.len() {
            if scope.local_constants && !scope.symbols.is_empty() {
                let bytes = scope.symbols.keys().map(|name| symbol_bytes(name)).sum();
                self.budget.release_pass(bytes);
            }
            if let Some(scope) = self.names.scopes.entries.pop() {
                self.names.keep_vars(scope.vars);
            }
            return;
        }
        let vars = &mut self.names.scopes[id].vars;
        if scope_is_pinned {
            vars.shrink_to_fit();
        } else {
            let vars = std::mem::take(vars);
            self.names.keep_vars(vars);
        }
        if let (Some(key), None) = (key, existing) {
            self.names.anon_scopes.insert(key, id);
        }
    }

    /// Run in a scope that is thrown away afterwards together with everything created inside it.
    pub(super) fn in_transient_scope<R>(
        &mut self,
        parent: ScopeId,
        run: impl FnOnce(&mut Self, ScopeId) -> R,
    ) -> R {
        let base = self.names.scopes.entries.len();
        let saved_base = self.names.transient_base.replace(base);
        let saved_links = self.names.transient_links.len();
        let saved_labels = self.pass.multilabels.len();
        let saved_scope = self.names.current_scope;
        let frame = self.push_short_scope(parent);
        self.names.current_scope = frame;
        let result = run(self, frame);
        self.names.current_scope = saved_scope;
        for (owner, name) in self.names.transient_links.split_off(saved_links) {
            self.names.scopes[owner].children.remove(&name);
        }
        self.pass.multilabels.truncate(saved_labels);
        let vars = std::mem::take(&mut self.names.scopes[frame].vars);
        self.names.keep_vars(vars);
        self.names.scopes.entries.truncate(base);
        self.names.transient_base = saved_base;
        result
    }

    /// Walk up past transparent control-flow scopes (`.for`, `.while`, `.if { ... }`)
    /// to find the owning scope for multi-label (`!label:` / `!label+` / `!label-`) resolution.
    pub(super) fn multilabel_owner_scope(&self, mut scope_id: ScopeId) -> ScopeId {
        while self.names.scopes[scope_id].is_transparent {
            if let Some(p) = self.names.scopes[scope_id].parent {
                scope_id = p;
            } else {
                break;
            }
        }
        scope_id
    }

    /// Whether something defined in `defined_pass` is visible now: built in, already defined in
    /// this pass, or defined in the previous one (a forward reference). Anything older belongs
    /// to a branch that is no longer taken.
    fn is_live(&self, defined_pass: usize) -> bool {
        defined_pass == 0 || defined_pass + 1 >= self.pass.number
    }

    fn is_declared_in(&self, scope_id: ScopeId, name: &Name) -> bool {
        let scope = &self.names.scopes[scope_id];
        scope.vars.contains_key(name)
            || scope
                .symbols
                .get(name)
                .is_some_and(|s| s.defined_pass == self.pass.number && self.pass.number > 0)
    }

    pub(super) fn define_label(&mut self, (name, root): (&Name, bool), span: &SourceSpan) {
        let pc = self.memory.logical_pc();
        self.define_symbol((name, root), Value::int(pc), SymbolKind::Label, false, span);
    }

    pub(super) fn define_symbol(
        &mut self,
        (name, root): (&Name, bool),
        value: Value,
        kind: SymbolKind,
        forward: bool,
        span: &SourceSpan,
    ) {
        let scope_id = if root {
            ScopeId::ROOT
        } else {
            self.names.current_scope
        };
        if value.is_unresolved() {
            self.pass.convergence.unresolved += 1;
            return;
        }
        if self.is_declared_in(scope_id, name) {
            self.error_code(
                DiagnosticCode::DuplicateSymbol,
                format!("The symbol '{name}' is already defined"),
                span,
            );
            return;
        }
        if !self.names.scopes[scope_id].is_transient {
            self.pass.note_path(Some(name), span);
            self.charge(symbol_bytes(name));
        }
        let is_const = kind == SymbolKind::Constant;
        // A lookup after entry but before this declaration may need the
        // previous pass's value, even if it found a name in an outer scope.
        // Keep the entire scope in that case, just as we do for labels.
        let scope = &mut self.names.scopes[scope_id];
        if !is_const
            || self
                .pass
                .last_lookup
                .get(name.index())
                .is_some_and(|&next| next > scope.serial)
        {
            scope.local_constants = false;
        }
        let local = scope.local_constants;
        if !local
            && self.pass.phase == Phase::Emit
            && !self.pass.expects_error
            && !self.names.scopes[scope_id].is_transient
        {
            if let Some(listing) = self.lines.listing.as_mut() {
                listing
                    .pending
                    .entry(scope_id)
                    .or_default()
                    .insert(name.to_string(), span.clone());
            }
        }
        if self.debug_dump
            && self.pass.phase == Phase::Emit
            && !is_const
            && !self.pass.expects_error
        {
            if let Some(addr) = value.as_i64() {
                self.record_label(name, addr, span, kind, root);
            }
        }
        let forward = forward && !value.is_container();
        let symbol = Symbol {
            pass_stable: value.pass_stable(),
            zero_page: !is_const && self.pass.zp_depth == Some(self.pass.call_sites.len()),
            value,
            is_const,
            forward,
            defined_pass: self.pass.number,
        };
        let symbols = &mut self.names.scopes[scope_id].symbols;
        let old = match symbols.get_mut(name) {
            Some(slot) => Some(std::mem::replace(slot, symbol)),
            None => symbols.insert(name.clone(), symbol),
        };
        if let Some(built_in) = old.as_ref().filter(|s| s.defined_pass == 0) {
            self.names
                .shadowed_symbols
                .push((name.clone(), built_in.value.clone()));
        }
        if local || self.names.scopes[scope_id].is_transient {
            return;
        }
        let value = &self.names.scopes[scope_id].symbols[name].value;
        let is_matrix = matches!(value, Value::Matrix(_));
        if matches!(value, Value::CmdArg { .. }) {
            // Compared here, although the script can still change it in this pass
            self.reject_trial();
        }
        self.pass.convergence.defined_count += 1;
        match old {
            Some(old) if old.defined_pass > 0 && old.defined_pass + 1 == self.pass.number => {
                if old.value.is_container() {
                    self.pass
                        .convergence
                        .container_checks
                        .push(context::ContainerCheck {
                            scope: scope_id,
                            name: name.clone(),
                            old: old.value,
                            at_definition: None,
                            span: span.clone(),
                        });
                } else if old.forward != forward {
                    self.mark_changed(name, span);
                } else {
                    let value = &self.names.scopes[scope_id].symbols[name].value;
                    let change = old.value.change_from(value);
                    self.pass.hidden_changes |= old.value.sign_differs(value);
                    if is_matrix
                        && matches!(old.value, Value::Matrix(_))
                        && !self.pass.hidden_changes
                    {
                        // The script can still fill the new matrix
                        self.pass
                            .convergence
                            .container_checks
                            .push(context::ContainerCheck {
                                scope: scope_id,
                                name: name.clone(),
                                old: old.value,
                                at_definition: Some(change),
                                span: span.clone(),
                            });
                    } else {
                        self.record_change(change, name, span);
                    }
                }
            }
            _ => self.mark_changed(name, span),
        }
    }

    pub(super) fn declare_var(
        &mut self,
        scope_id: ScopeId,
        name: &Name,
        var: Variable,
        span: &SourceSpan,
    ) {
        if self.is_declared_in(scope_id, name) {
            self.error_code(
                DiagnosticCode::DuplicateSymbol,
                format!("The symbol '{name}' is already defined"),
                span,
            );
            return;
        }
        self.names.scopes[scope_id].vars.insert(name.clone(), var);
    }

    pub(super) fn define_routine(
        &mut self,
        kind: RoutineKind,
        (name, root): (&Name, bool),
        params: &Rc<Vec<Name>>,
        body: &Rc<Vec<Stmt>>,
        span: &SourceSpan,
    ) {
        let target = if root {
            ScopeId::ROOT
        } else {
            self.names.current_scope
        };
        if target != self.names.current_scope {
            if self.names.transient_base.is_some() {
                self.error_code(
                    DiagnosticCode::InvalidAssignment,
                    format!("Cannot define '@{name}' inside a function"),
                    span,
                );
                return;
            }
            // The body can use the variables of all scopes around it
            let mut around = Some(self.names.current_scope);
            while let Some(id) = around {
                self.names.scopes[id].is_pinned = true;
                around = self.names.scopes[id].parent;
            }
        }
        if kind == RoutineKind::Function {
            self.names.uses_mut(name).function = true;
        }
        let pass = self.pass.number;
        let table = self.names.scopes[target]
            .defs
            .get_or_insert_with(Default::default)
            .table_mut(kind);
        let known = table.entry(name.clone()).or_default();
        let previous = known
            .iter()
            .position(|r| kind.conflicts(r, params))
            .map(|i| known.remove(i));
        if let Some(previous) = previous
            .clone()
            .filter(|r| r.defined_pass == pass && pass > 0)
        {
            known.push(previous);
            self.error_code(
                DiagnosticCode::DuplicateSymbol,
                format!("The {} '{name}' is already defined", kind.describe()),
                span,
            );
            return;
        }
        known.push(Rc::new(Routine {
            params: params.clone(),
            body: body.clone(),
            def_scope: self.names.current_scope,
            defined_pass: pass,
        }));
        if let Some(built_in) = previous.clone().filter(|r| r.defined_pass == 0 && pass > 0) {
            self.names
                .shadowed_routines
                .push((kind, name.clone(), built_in));
        }
        if !self.names.scopes[target].is_transient {
            self.pass.note_path(Some(name), span);
            self.pass.convergence.defined_count += 1;
            let is_same = |r: Rc<Routine>| {
                r.defined_pass > 0
                    && r.defined_pass + 1 == pass
                    && r.def_scope == self.names.current_scope
                    && Rc::ptr_eq(&r.body, body)
            };
            if !previous.is_some_and(is_same) {
                self.mark_changed(name, span);
            }
        }
    }

    pub(super) fn define_struct(
        &mut self,
        name: &Name,
        layout: &Rc<StructLayout>,
        span: &SourceSpan,
    ) {
        self.names.uses_mut(name).structure = true;
        let pass = self.pass.number;
        let scope = &mut self.names.scopes[self.names.current_scope];
        let is_transient = scope.is_transient;
        let old = scope
            .defs
            .get_or_insert_with(Default::default)
            .structs
            .insert(
                name.clone(),
                StructType {
                    layout: layout.clone(),
                    defined_pass: pass,
                },
            )
            .map(|s| (s.defined_pass, Rc::ptr_eq(&s.layout, layout)));
        if old.is_some_and(|(defined, _)| defined == pass) {
            // The new layout is in use all the same
            self.pass.hidden_changes = true;
            self.error_code(
                DiagnosticCode::DuplicateSymbol,
                format!("The struct '{name}' is already defined"),
                span,
            );
        } else if !is_transient {
            self.pass.note_path(Some(name), span);
            self.pass.convergence.defined_count += 1;
            if old.is_none_or(|(defined, is_same)| defined + 1 != pass || !is_same) {
                self.mark_changed(name, span);
            }
        }
    }

    /// The enclosing scopes to search for a name, innermost first.
    pub(super) fn scope_chain(
        &self,
        root_only: bool,
    ) -> impl Iterator<Item = ScopeId> + use<'_, 'a> {
        self.scopes_from(self.lookup_start(root_only), true)
    }

    /// Where the search for a name begins: at the root for `@name`.
    pub(super) fn lookup_start(&self, root_only: bool) -> ScopeId {
        if root_only {
            ScopeId::ROOT
        } else {
            self.names.current_scope
        }
    }

    /// `start`, followed by the scopes around it if `outer` is set.
    pub(super) fn scopes_from(
        &self,
        start: ScopeId,
        outer: bool,
    ) -> impl Iterator<Item = ScopeId> + use<'_, 'a> {
        std::iter::successors(Some(start), move |&id| {
            self.names.scopes[id].parent.filter(|_| outer)
        })
    }

    /// Look up a variable, label or named scope directly inside `scope_id`.
    pub(super) fn scope_member(&mut self, scope_id: ScopeId, name: &Name) -> Option<Value> {
        self.find_member(scope_id, name)?
    }

    /// Like `scope_member`, but tells a name that is missing (`None`) from one that must not be
    /// used yet (`Some(None)`), which hides the same name in outer scopes.
    fn find_member(&mut self, scope_id: ScopeId, name: &Name) -> Option<Option<Value>> {
        let scope = self.names.scopes.get(scope_id)?;
        let (value, forward, stable) = if let Some(var) = scope.vars.get(name) {
            (var.value.clone(), var.forward, var.pass_stable)
        } else if let Some(symbol) = scope
            .symbols
            .get(name)
            .filter(|s| self.is_live(s.defined_pass))
        {
            let later = symbol.defined_pass > 0 && symbol.defined_pass != self.pass.number;
            if self.strict_kickass && later && symbol.is_const {
                return Some(None);
            }
            self.pass.forward_zp |= later && symbol.zero_page;
            // The value defined in this pass may turn out equal, but not the same
            if later && self.pass.phase == Phase::Trial && !symbol.value.equal_is_same() {
                self.pass.trial_failed = true;
            }
            self.pass.hidden_changes |= later && symbol.value.equal_may_hide_change();
            (
                symbol.value.clone(),
                symbol.forward || later,
                symbol.pass_stable,
            )
        } else {
            (
                self.scope_ref(self.live_child(scope_id, name)?),
                false,
                true,
            )
        };
        if self.strict_kickass {
            self.pass.dependencies.read(name, stable, forward);
        }
        self.pass.forward |= forward;
        Some(Some(value))
    }

    pub(super) fn scope_ref(&self, id: ScopeId) -> Value {
        Value::ScopeRef(id.0, self.names.scopes[id].serial)
    }

    pub(super) fn live_child(&self, scope_id: ScopeId, name: &Name) -> Option<ScopeId> {
        if !self.names.uses(name).scope {
            return None;
        }
        let id = *self.names.scopes.get(scope_id)?.children.get(name)?;
        self.is_live(self.names.scopes.get(id)?.last_pass)
            .then_some(id)
    }

    pub(super) fn note_lookup(&mut self, name: &Name, root_only: bool) {
        if root_only || self.pass.anon_scope_seq == 0 {
            return;
        }
        let next = self.names.next_serial;
        let index = name.index();
        if index >= self.pass.last_lookup.len() {
            self.pass.last_lookup.resize(index + 64, 0);
        }
        self.pass.last_lookup[index] = next;
    }

    pub(super) fn lookup_value(&mut self, name: &Name, root_only: bool) -> Option<Value> {
        self.note_lookup(name, root_only);
        let may_be_scope = self.names.uses(name).scope;
        let mut next = Some(self.lookup_start(root_only));
        while let Some(id) = next {
            let scope = &self.names.scopes[id];
            next = scope.parent;
            // Most scopes on the way have a few variables and nothing else
            if scope.symbols.is_empty() && !may_be_scope && !scope.vars.contains_key(name) {
                continue;
            }
            if let Some(found) = self.find_member(id, name) {
                return found;
            }
        }
        None
    }

    /// What `name` gives if it is plainly a variable that does not depend on a forward reference.
    /// Anything else is for `lookup_value`. Call `note_lookup` if the value is used.
    pub(super) fn plain_variable(&self, name: &Name, root_only: bool) -> Option<&Value> {
        if self.strict_kickass || self.names.uses(name).scope {
            return None;
        }
        let mut id = self.lookup_start(root_only);
        loop {
            let scope = &self.names.scopes[id];
            if let Some(var) = scope.vars.get(name) {
                return (!var.forward).then_some(&var.value);
            }
            if !scope.symbols.is_empty() {
                return None;
            }
            id = scope.parent?;
        }
    }

    /// The nearest scope with a variable, constant or label `name`, and whether it is a variable.
    fn assignment_owner(&self, name: &Name, root: bool) -> Option<(ScopeId, bool)> {
        self.scope_chain(root).find_map(|id| {
            let scope = &self.names.scopes[id];
            if scope.vars.contains_key(name) {
                return Some((id, true));
            }
            scope
                .symbols
                .get(name)
                .filter(|s| self.is_live(s.defined_pass))
                .map(|_| (id, false))
        })
    }

    /// Take `text` out of the variable `name` if only the two of them share it, so that an
    /// assignment that is about to replace the variable can extend the text in place. Its size
    /// counts towards the memory limit until the result is dropped, as if it were copied.
    pub(super) fn take_text(&mut self, name: &Name, root: bool, text: &Value) -> Option<Footprint> {
        let Value::String(text) = text else {
            return None;
        };
        let (owner, _) = self.assignment_owner(name, root)?;
        let var = self.names.scopes[owner].vars.get_mut(name)?;
        if !matches!(&var.value, Value::String(own) if own.is_only_shared_with(text)) {
            return None;
        }
        var.value = Value::Null;
        Some(Footprint::new(text.len()))
    }

    /// The scope whose variable `name` an assignment would change.
    pub(super) fn assignable_scope(
        &mut self,
        name: &Name,
        root: bool,
        span: &SourceSpan,
    ) -> Option<ScopeId> {
        self.note_lookup(name, root);
        match self.assignment_owner(name, root) {
            Some((id, true)) => Some(id),
            Some((_, false)) => {
                self.error_code(
                    DiagnosticCode::InvalidAssignment,
                    format!("Cannot assign to constant or label '{name}'"),
                    span,
                );
                None
            }
            None => {
                self.error_code(
                    DiagnosticCode::UnknownSymbol,
                    format!("Unknown symbol '{name}'"),
                    span,
                );
                None
            }
        }
    }

    pub(super) fn routine_in(
        &self,
        scope_id: ScopeId,
        kind: RoutineKind,
        name: &Name,
        arity: Option<usize>,
    ) -> Option<Rc<Routine>> {
        self.names
            .scopes
            .get(scope_id)?
            .defs
            .as_ref()?
            .table(kind)
            .get(name)?
            .iter()
            .find(|r| self.is_live(r.defined_pass) && arity.is_none_or(|n| r.params.len() == n))
            .cloned()
    }

    pub(super) fn lookup_routine(
        &self,
        kind: RoutineKind,
        name: &Name,
        root_only: bool,
        arity: Option<usize>,
    ) -> Option<Rc<Routine>> {
        self.scope_chain(root_only)
            .find_map(|id| self.routine_in(id, kind, name, arity))
    }

    pub(super) fn struct_in(&self, scope_id: ScopeId, name: &Name) -> Option<Rc<StructLayout>> {
        self.names
            .scopes
            .get(scope_id)?
            .defs
            .as_ref()?
            .structs
            .get(name)
            .filter(|s| self.is_live(s.defined_pass))
            .map(|s| s.layout.clone())
    }
}

/// Labels and named scopes that exist in the final pass.
pub(super) fn build_symbol_tree(scopes: &Scopes, scope_id: ScopeId, pass: usize) -> SymbolScope {
    let scope = &scopes[scope_id];
    if scope.hide_locals {
        return SymbolScope::default();
    }
    SymbolScope {
        labels: scope
            .symbols
            .iter()
            .filter(|(_, s)| !s.is_const && s.defined_pass == pass)
            .filter_map(|(name, s)| Some((name.to_string(), s.value.as_i64()?)))
            .collect(),
        children: scope
            .children
            .iter()
            .filter(|(_, &id)| scopes[id].last_pass == pass)
            .map(|(name, &id)| {
                let child = with_stack(|| build_symbol_tree(scopes, id, pass));
                (name.to_string(), child)
            })
            .collect(),
    }
}

impl context::ScopeState {
    pub(super) fn begin_pass(&mut self, pass: usize) {
        self.current_scope = ScopeId::ROOT;
        self.restore_builtins(pass);
        // Clear mutable `.var`s across all scopes while preserving symbols and named child scopes
        self.scopes
            .entries
            .iter_mut()
            .for_each(|scope| scope.vars.clear());
    }

    /// Bring back built-ins whose replacement is no longer defined.
    fn restore_builtins(&mut self, pass: usize) {
        let oldest_live = pass.saturating_sub(1);
        let root = &mut self.scopes[ScopeId::ROOT];
        self.shadowed_symbols.retain(|(name, value)| {
            let replaced = root
                .symbols
                .get(name)
                .is_some_and(|s| s.defined_pass >= oldest_live);
            if !replaced {
                root.symbols
                    .insert(name.clone(), Symbol::built_in(value.clone()));
            }
            replaced
        });
        self.shadowed_routines.retain(|(kind, name, built_in)| {
            let known = root
                .defs
                .get_or_insert_with(Default::default)
                .table_mut(*kind)
                .entry(name.clone())
                .or_default();
            let replaced = known
                .iter()
                .any(|r| r.defined_pass >= oldest_live && kind.conflicts(r, &built_in.params));
            if !replaced {
                known.retain(|r| !kind.conflicts(r, &built_in.params));
                known.push(built_in.clone());
            }
            replaced
        });
    }

    pub(super) fn uses(&self, name: &Name) -> NameUses {
        self.uses.get(name.index()).copied().unwrap_or_default()
    }

    pub(super) fn uses_mut(&mut self, name: &Name) -> &mut NameUses {
        let index = name.index();
        if index >= self.uses.len() {
            self.uses.resize(index + 64, NameUses::default());
        }
        &mut self.uses[index]
    }

    fn keep_vars(&mut self, mut vars: NameMap<Variable>) {
        vars.drain().for_each(|(_, var)| var.value.recycle());
        if vars.capacity() <= MAX_SPARE_VARS {
            self.spare_vars = vars;
        }
    }

    fn push(&mut self, parent: ScopeId, pass: usize) -> ScopeId {
        let mut scope = Scope::new(Some(parent), self.transient_base.is_some());
        scope.last_pass = pass;
        scope.serial = self.next_serial;
        self.next_serial += 1;
        self.scopes.entries.push(scope);
        ScopeId(self.scopes.entries.len() - 1)
    }
}
