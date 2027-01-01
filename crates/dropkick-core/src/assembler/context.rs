//! One execution context per assembly. PassState starts fresh on each pass. MemoryState
//! and ResourceBudget reset their per-pass fields while retaining reusable allocations.
//! Scope definitions, cached assets and plugin registrations survive until the build ends.
use super::budget::ResourceBudget;
use super::stdlib::MathFunction;
use super::*;
use crate::name::IdMap;

pub(super) struct ContainerCheck {
    pub(super) scope: ScopeId,
    pub(super) name: Name,
    pub(super) old: Value,
    /// How a matrix compared when it was defined. If it differed there, it can still agree at
    /// the end, unless the pass may have hidden changes: the script may even have changed `old`.
    pub(super) at_definition: Option<Change>,
    pub(super) span: SourceSpan,
}

#[derive(Clone, Copy)]
pub(super) struct LastEmission {
    run: u64,
    iteration: u64,
    column: usize,
}

/// Evidence used to decide whether another pass is necessary. Expected errors
/// get their own copy so an intentionally broken expression cannot prevent convergence.
#[derive(Default)]
pub(super) struct Convergence {
    pub(super) changed: bool,
    /// First symbol that changed in this pass, to explain a program that never settles.
    pub(super) first_changed: Option<(String, SourceSpan)>,
    pub(super) unresolved: usize,
    pub(super) defined_count: usize,
    /// Container symbols from the previous pass. Scripts fill containers after defining them,
    /// so they can only be compared once the pass is done.
    pub(super) container_checks: Vec<ContainerCheck>,
}

/// Bindings required to evaluate one statement. Multiple operands resolve
/// together. A function result carries its reads back to its caller.
#[derive(Default)]
pub(super) struct Dependencies {
    pub(super) later: bool,
    pub(super) unlocked: Option<String>,
}

impl Dependencies {
    pub(super) fn read(&mut self, name: &str, stable: bool, forward: bool) {
        self.later |= forward;
        if !stable && self.unlocked.is_none() {
            self.unlocked = Some(name.to_string());
        }
    }
}

#[derive(Default)]
pub(super) struct PassState {
    pub(super) embedded: Vec<(String, SegmentParams, SourceSpan)>,
    pub(super) debug: debug::DebugInfo,
    pub(super) disks: Vec<disk::Disk>,
    pub(super) script_files: std::collections::BTreeMap<String, Vec<u8>>,
    pub(super) random: random::Random,
    pub(super) cpu: Cpu,
    pub(super) number: usize,
    pub(super) phase: Phase,
    /// Something in this trial must be reported by a real final pass.
    pub(super) trial_failed: bool,
    /// Something may have changed that the comparison with the previous pass does not show: the
    /// pass read an old value that can be equal but not the same, a 0 became -0, a definition
    /// changed inside `.asserterror`, a struct was defined twice, a plugin was registered, or the
    /// pass took another path through the program.
    pub(super) hidden_changes: bool,
    /// Fingerprint of the scopes entered and the names defined so far, in order.
    pub(super) path: u64,
    pub(super) convergence: Convergence,
    /// Set when the expression being evaluated used a symbol not yet defined in this pass.
    pub(super) forward: bool,
    pub(super) dependencies: Dependencies,
    pub(super) zp_depth: Option<usize>,
    pub(super) forward_zp: bool,
    /// Logical address at the start of the active data directive.
    pub(super) data_pc: Option<i64>,
    /// Deterministic counter for anonymous scopes within a pass
    pub(super) anon_scope_seq: usize,
    /// Allocation watermark at the last unqualified lookup, including misses.
    /// Indexed by name, so its size is independent of the number of loop iterations.
    pub(super) last_lookup: Vec<u64>,
    pub(super) multilabels: Vec<MultiLabelEntry>,
    pub(super) return_value: Option<Value>,
    pub(super) aborted: bool,
    /// Active macro, pseudocommand and script function calls, outermost first.
    pub(super) call_sites: Vec<SourceSpan>,
    /// By the address of its statement in the program, which is the same during the whole build.
    pub(super) loops: IdMap<usize, numeric_loop::KnownLoop>,
    pub(super) function_depth: usize,
    pub(super) eval_depth: usize,
    /// Inside `.asserterror`, where `.error` stops the block in every pass.
    pub(super) expects_error: bool,
}

impl PassState {
    /// Add a definition or a new scope to the fingerprint of this pass.
    pub(super) fn note_path(&mut self, name: Option<&Name>, span: &SourceSpan) {
        self.path = extend_path(self.path, self.anon_scope_seq, path_step(name, span));
    }
}

/// What a scope (without a name) or a definition adds to the path, apart from the scope number.
pub(super) fn path_step(name: Option<&Name>, span: &SourceSpan) -> u64 {
    [
        name.map_or(0, |n| n.index() + 1),
        span.line,
        span.col,
        span.file.as_ptr() as usize,
    ]
    .iter()
    .fold(0, |step, &part| mix(step, part as u64))
}

pub(super) fn extend_path(path: u64, anon_scope_seq: usize, step: u64) -> u64 {
    mix(mix(path, anon_scope_seq as u64), step)
}

fn mix(hash: u64, part: u64) -> u64 {
    (hash.rotate_left(5) ^ part).wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

#[derive(Default)]
pub(super) struct PassHistory {
    pub(super) embedded: Vec<Vec<u8>>,
    pub(super) defined_count: usize,
    pub(super) path: u64,
    pub(super) anon_scope_seq: usize,
    pub(super) scope_count: usize,
    /// Multi-labels recorded in the previous pass.
    pub(super) multilabels: Vec<MultiLabelEntry>,
    /// Where each segment ended in the previous pass, for `startAfter`.
    pub(super) segment_ends: HashMap<String, u32>,
    pub(super) uses_start_after: bool,
}

/// Physical output swapped as a unit for .assert and .modify blocks.
#[derive(Default)]
pub(super) struct OutputCursor {
    pub(super) pc: u32,
    pub(super) blocks: Vec<MemoryBlock>,
    pub(super) cur_block: Option<usize>,
    pub(super) capture: Option<&'static str>,
}

#[derive(Default)]
pub(super) struct MemoryState {
    pub(super) output: OutputCursor,
    /// Some(0) is still inside a pseudopc block, even during an output capture.
    pub(super) pseudo_offset: Option<i64>,
    pub(super) current_segment: String,
    pub(super) segments: HashMap<String, SegmentState>,
    pub(super) segment_order: Vec<String>,
    pub(super) file_outputs: Vec<FileOutSpec>,
    pub(super) encoding: TextEncoding,
}

#[derive(Default)]
pub(super) struct ScopeState {
    pub(super) scopes: scopes::Scopes,
    pub(super) current_scope: ScopeId,
    /// Anonymous scopes kept across passes, by parent scope and sequence number
    pub(super) anon_scopes: HashMap<(ScopeId, usize), ScopeId>,
    /// First scope that is discarded when the current function call or assert block ends
    pub(super) transient_base: Option<usize>,
    /// Named scopes that a function call attached to longer-lived scopes
    pub(super) transient_links: Vec<(ScopeId, Name)>,
    /// Built-ins that the program has redefined, with their name.
    pub(super) shadowed_symbols: Vec<(Name, Value)>,
    pub(super) shadowed_routines: Vec<(RoutineKind, Name, Rc<Routine>)>,
    pub(super) next_serial: u64,
    /// By the index of a name, what it has been defined as in any scope since the build began.
    /// Most calls are of built-in functions, and need no search for a definition then. The
    /// program holds its names during the whole build, so their indices are not used again.
    pub(super) uses: Vec<NameUses>,
    /// An empty table for the variables of the next scope, so that its memory is used again.
    pub(super) spare_vars: NameMap<Variable>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct NameUses {
    pub(super) function: bool,
    pub(super) structure: bool,
    pub(super) scope: bool,
    /// The built-in math function that it was last called as, and with how many arguments.
    pub(super) math: Option<(usize, Option<MathFunction>)>,
}

#[derive(Default)]
pub(super) struct AssetCache {
    pub(super) sids: HashMap<String, Rc<SidData>>,
    pub(super) binaries: HashMap<(String, String), Rc<BinaryData>>,
    pub(super) pictures: HashMap<(String, Option<Vec<u32>>), Rc<PictureData>>,
    /// Where an asset was found, by the file that refers to it and the path it uses.
    pub(super) paths: HashMap<(String, String), String>,
}

#[derive(Default)]
pub(super) struct PluginState {
    pub(super) registered: HashSet<PluginSpec>,
    pub(super) cache: HashMap<modifiers::ModifierKey, Vec<u8>>,
}

#[derive(Default)]
pub(super) struct Diagnostics {
    pub(super) checks: usize,
    pub(super) failed_checks: usize,
    pub(super) early_logs: usize,
    pub(super) prints_settled: bool,
    pub(super) logs: Vec<String>,
    pub(super) errors: Vec<Diagnostic>,
    pub(super) warnings: Vec<Diagnostic>,
}

#[derive(Default)]
pub(super) struct LineTracking {
    pub(super) listing: Option<super::Listing>,
    pub(super) statement_ranges: bool,
    /// Innermost statement being executed, for errors raised without a span of their own.
    pub(super) stmt_span: SourceSpan,
    /// Tells apart two runs of the same statement.
    stmt_run: u64,
    stmt_runs: u64,
    count: usize,
    pub(super) calls: Vec<LineCall>,
    pub(super) files: Vec<Arc<str>>,
    file_index: HashMap<Arc<str>, u32>,
    /// Innermost macro call being executed: 1 + its index in `line_calls`, or 0.
    pub(super) cur_call: u32,
    /// Tells apart the iterations of loops.
    pub(super) iteration: u64,
    iterations: u64,
    /// The statement run, loop iteration and column that emitted the last bytes of the
    /// current block.
    pub(super) last_emit: Option<LastEmission>,
}

pub(super) struct ExecCtx<'a> {
    pub(super) vfs: &'a dyn FileProvider,
    pub(super) plugins: &'a mut dyn PluginHost,
    pub(super) debug_dump: bool,
    pub(super) debug_columns: crate::parser::DebugColumns,
    pub(super) seed: Option<i64>,
    pub(super) initial_cpu: Cpu,
    pub(super) strict_kickass: bool,
    pub(super) cmd_line_vars: Vec<(String, String)>,
    pub(super) lib_dirs: Vec<String>,
    pub(super) file_stack: Vec<String>,
    pub(super) pass: PassState,
    pub(super) previous: PassHistory,
    pub(super) memory: MemoryState,
    pub(super) names: ScopeState,
    pub(super) assets: AssetCache,
    pub(super) modifiers: PluginState,
    pub(super) budget: ResourceBudget,
    pub(super) messages: Diagnostics,
    pub(super) lines: LineTracking,
    /// Empty lists from finished calls, one for each level of nesting.
    pub(super) argument_lists: Vec<Vec<Value>>,
    // Must be the last field so all scopes and values drop before cycles are broken.
    pub(super) containers: ContainerTracker,
}

impl MemoryState {
    pub(super) fn begin_pass(&mut self) {
        self.output.pc = DEFAULT_PC;
        self.pseudo_offset = None;
        self.output.capture = None;
        self.output.blocks.clear();
        self.output.cur_block = None;
        self.current_segment = DEFAULT_SEGMENT.to_string();
        self.segments.clear();
        self.segments.insert(
            DEFAULT_SEGMENT.to_string(),
            SegmentState::new(None, SegmentParams::default(), SourceSpan::default()),
        );
        self.segment_order = vec![DEFAULT_SEGMENT.to_string()];
        self.file_outputs.clear();
        self.encoding = TextEncoding::default();
    }
}

impl<'a> ExecCtx<'a> {
    pub(super) fn new(
        vfs: &'a dyn FileProvider,
        plugins: &'a mut dyn PluginHost,
        root_file: &str,
        lib_dirs: Vec<String>,
    ) -> Self {
        Self {
            vfs,
            plugins,
            debug_dump: false,
            debug_columns: Default::default(),
            seed: None,
            initial_cpu: Cpu::default(),
            strict_kickass: false,
            cmd_line_vars: Vec::new(),
            lib_dirs,
            file_stack: vec![root_file.to_string()],
            pass: Default::default(),
            previous: Default::default(),
            memory: MemoryState {
                output: OutputCursor {
                    pc: DEFAULT_PC,
                    ..Default::default()
                },
                current_segment: DEFAULT_SEGMENT.to_string(),
                ..Default::default()
            },
            names: ScopeState::default(),
            assets: Default::default(),
            modifiers: Default::default(),
            budget: ResourceBudget::new(),
            messages: Default::default(),
            lines: LineTracking {
                stmt_span: SourceSpan::new(root_file, 1, 1),
                ..Default::default()
            },
            argument_lists: Vec::new(),
            containers: ContainerTracker::default(),
        }
    }
}

impl LineTracking {
    /// Note that the current statement is about to add `len` bytes to the current block.
    pub(super) fn record_line(
        &mut self,
        output: &mut context::OutputCursor,
        address: i64,
        len: u32,
    ) {
        let Ok(addr) = u32::try_from(address) else {
            return;
        };
        let (line, col) = (self.stmt_span.line as u32, self.stmt_span.col);
        let file = match self.last_emit {
            // Still the same statement, which can emit thousands of bytes one by one
            Some(last) if last.run == self.stmt_run => None,
            _ => Some(self.line_file(&self.stmt_span.file.clone())),
        };
        let Some(block) = output.cur_block.and_then(|i| output.blocks.get_mut(i)) else {
            return;
        };
        if block.is_virtual {
            return;
        }
        let offset = block.bytes.len() as u32;
        // Later statements on a line join the first one, but another iteration of a loop does not
        let goes_on = self.last_emit.is_some_and(|last| {
            last.run == self.stmt_run || (last.iteration == self.iteration && col > last.column)
        });
        self.last_emit = Some(LastEmission {
            run: self.stmt_run,
            iteration: self.iteration,
            column: col,
        });
        let mut continuation = false;
        if let Some(BlockLine {
            offset: start,
            entry: last,
            ..
        }) = block.lines.last_mut()
        {
            let is_next = start.wrapping_add(last.len) == offset && last.addr + last.len == addr;
            let is_same_line = last.line == line
                && last.call == self.cur_call
                && file.is_none_or(|file| file == last.file);
            if goes_on && is_next && is_same_line {
                // C64 Debugger needs statement columns. The API still joins
                // adjacent statements in the same execution of a source line.
                if !self.statement_ranges || file.is_none() {
                    last.len += len;
                    return;
                }
                continuation = true;
            }
        }
        if self.count < MAX_LINE_ENTRIES {
            self.count += 1;
            let file = file
                .or(block.lines.last().map(|l| l.entry.file))
                .unwrap_or(0);
            let entry = LineEntry {
                addr,
                len,
                file,
                line,
                call: self.cur_call,
            };
            block.lines.push(BlockLine {
                continuation,
                offset,
                entry,
                column: col,
            });
        }
    }

    /// Forget the lines and calls of a trial.
    pub(super) fn discard(&mut self) {
        self.count = 0;
        self.calls.clear();
        self.files.clear();
        self.file_index.clear();
        self.last_emit = None;
    }

    /// Index of a file name in `line_files`.
    pub(super) fn line_file(&mut self, name: &Arc<str>) -> u32 {
        if let Some(&index) = self.file_index.get(name) {
            return index;
        }
        let index = self.files.len() as u32;
        self.files.push(name.clone());
        self.file_index.insert(name.clone(), index);
        index
    }

    pub(super) fn enter_call(&mut self, span: &SourceSpan) {
        if self.calls.len() < MAX_LINE_ENTRIES {
            let file = self.line_file(&span.file);
            self.calls.push(LineCall {
                file,
                line: span.line as u32,
                parent: self.cur_call,
            });
            self.cur_call = self.calls.len() as u32;
        }
    }

    pub(super) fn enter_statement(&mut self, span: SourceSpan) -> (SourceSpan, u64) {
        self.stmt_runs += 1;
        let outer = std::mem::replace(&mut self.stmt_span, span);
        let run = std::mem::replace(&mut self.stmt_run, self.stmt_runs);
        (outer, run)
    }

    pub(super) fn leave_statement(&mut self, outer: (SourceSpan, u64)) {
        (self.stmt_span, self.stmt_run) = outer;
    }

    pub(super) fn next_iteration(&mut self) {
        self.iterations += 1;
        self.iteration = self.iterations;
    }
}
