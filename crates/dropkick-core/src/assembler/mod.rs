//! Assembly pipeline. The bootstrap phase installs the standard definitions. Resolution
//! passes stabilize symbols and segment locations before the emission pass records bytes,
//! diagnostics and source lines. See context for state lifetimes and passes for transitions.
//! Script values and public output fields are converted at the API boundary.
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use crate::ast::*;
use crate::autoinclude::AUTOINCLUDE_SOURCE;
use crate::binary::BinaryData;
use crate::cpu::{at, builtin_opcode_constants, AddrMode, Cpu, ForceMode};
use crate::encoding::TextEncoding;
use crate::lexer::lex_items;
use crate::limits::*;
use crate::name::{Name, NameMap};
use crate::output::{
    build_bin, build_prg, format_memory_map, format_symbol_tree, format_vice_symbols_tree,
    merge_lines, merge_overlaps, output_lines, BlockLine, LineCall, LineEntry, MemoryBlock,
    SymbolScope,
};
use crate::parser::Parser;
use crate::picture::PictureData;
use crate::plugin::{
    flatten_captured_blocks, ModifierArg, ModifierInput, NoopPluginHost, PluginHost, PluginSpec,
};
use crate::preproc::Preprocessor;
use crate::sid::SidData;
use crate::span::{Diagnostic, DiagnosticCode, DiagnosticSeverity, SourceSpan};
use crate::value::{
    live_value_bytes, Change, ContainerTracker, Footprint, HashData, ListData, StructData,
    StructLayout, Value,
};
use crate::vfs::FileProvider;

mod assertions;
mod assets;
mod budget;
mod calls;
mod context;
mod debug;
mod diagnostics;
mod disk;
mod emission;
mod evaluator;
mod instructions;
mod loop_body;
mod modifiers;
mod names;
mod parameters;
mod passes;
mod random;
mod scopes;
mod segments;
mod statements;
mod stdlib;
use context::ExecCtx;
use scopes::{build_symbol_tree, SymbolKind};
use stdlib::populate_builtin_constants;

#[derive(Debug, Clone, Default)]
pub struct AssembleOptions {
    pub dtv: bool,
    pub exclude_illegal: bool,
    pub debug_dump: bool,
    /// Stop after preprocessing and parsing, without running any user code.
    pub parse_only: bool,
    /// Allow the legacy semicolon separator in pseudocommand calls.
    pub pseudo_c3x: bool,
    /// Reject known Dropkick extensions for KickAssembler 5.25 portability.
    pub strict_kickass: bool,
    /// Collect individual assertion outcomes for test runners with a listing.
    pub collect_tests: bool,
    /// Opt in to a Java-compatible random stream reset on every pass.
    pub seed: Option<i64>,
    pub defines: Vec<String>,
    /// KickAssembler :key=value arguments, in command-line order.
    pub cmd_line_vars: Vec<(String, String)>,
    pub lib_dirs: Vec<String>,
    pub max_passes: usize,
}

#[derive(Debug, Clone)]
pub struct SegmentOutput {
    pub name: String,
    pub blocks: Vec<MemoryBlock>,
}

#[derive(Debug, Clone)]
pub struct AssembleResult {
    pub debug_xml: Option<String>,
    /// Source memory map for projects with named segments.
    pub segment_map: Option<String>,
    pub blocks: Vec<MemoryBlock>,
    /// Additional output files declared via `.file [...]` or `.segmentdef ... [outPrg=.../outBin=...]`.
    pub extra_files: Vec<(String, Vec<u8>)>,
    /// Indices into extra_files of PRG outputs, regardless of filename extension.
    pub prg_indices: Vec<usize>,
    pub symbols: BTreeMap<String, i64>,
    pub symbol_tree: SymbolScope,
    pub logs: Vec<String>,
    pub diagnostics: Vec<Diagnostic>,
    /// Which source lines emitted which bytes of `blocks`. Empty if there are errors.
    /// All outputs together have at most `MAX_LINE_ENTRIES` entries.
    pub lines: Vec<LineEntry>,
    /// The same for each of the `extra_files`.
    pub file_lines: Vec<Vec<LineEntry>>,
    /// The macro and pseudocommand calls that the entries refer to.
    pub line_calls: Vec<LineCall>,
    /// The file names that entries and calls refer to.
    pub line_files: Vec<Arc<str>>,
}

impl AssembleResult {
    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error)
    }

    pub fn first_error(&self) -> Option<&Diagnostic> {
        self.diagnostics
            .iter()
            .find(|d| d.severity == DiagnosticSeverity::Error)
    }

    /// Whether a build without an explicit -o should write a default PRG.
    pub fn emits_default(&self, strict: bool) -> bool {
        self.blocks.iter().any(|b| b.has_data())
            || (self.extra_files.is_empty() && !(strict && self.segment_map.is_some()))
    }

    pub fn prg_bytes(&self) -> Vec<u8> {
        build_prg(&self.blocks)
    }

    pub fn bin_bytes(&self) -> Vec<u8> {
        build_bin(&self.blocks)
    }

    pub fn symbol_file(&self) -> String {
        format_symbol_tree(&self.symbol_tree)
    }

    pub fn vice_symbols(&self) -> String {
        format_vice_symbols_tree(&self.symbol_tree)
    }

    pub fn memory_map(&self) -> String {
        self.segment_map
            .clone()
            .unwrap_or_else(|| format_memory_map(&self.blocks))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Bootstrap,
    Resolve,
    Emit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
struct ScopeId(usize);

impl ScopeId {
    const ROOT: Self = Self(0);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OutputFormat {
    Prg,
    Bin,
}

struct OutputFile {
    name: String,
    format: OutputFormat,
    bytes: Vec<u8>,
    lines: Vec<LineEntry>,
}

/// What the final pass writes.
#[derive(Default)]
struct Outputs {
    blocks: Vec<MemoryBlock>,
    files: Vec<OutputFile>,
    lines: Vec<LineEntry>,
}

/// Address code is assembled at when no `*=` or segment start is given, as in KickAssembler.
const DEFAULT_PC: u32 = 0x2000;

/// A `.function`, `.macro` or `.pseudocommand` definition.
#[derive(Debug)]
struct Routine {
    params: Rc<Vec<Name>>,
    body: Rc<Vec<Stmt>>,
    def_scope: ScopeId,
    defined_pass: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RoutineKind {
    Function,
    Macro,
    PseudoCommand,
}

impl RoutineKind {
    /// Functions may be overloaded on the number of arguments, the others may not.
    fn conflicts(self, known: &Routine, params: &[Name]) -> bool {
        self != Self::Function || known.params.len() == params.len()
    }

    fn describe(self) -> &'static str {
        match self {
            Self::Function => "function",
            Self::Macro => "macro",
            Self::PseudoCommand => "pseudocommand",
        }
    }
}

#[derive(Debug)]
struct StructType {
    layout: Rc<StructLayout>,
    defined_pass: usize,
}

/// Definitions are rare per scope, so they live behind one pointer to keep scopes small.
#[derive(Debug, Default)]
struct Definitions {
    functions: NameMap<Vec<Rc<Routine>>>,
    macros: NameMap<Vec<Rc<Routine>>>,
    pseudocmds: NameMap<Vec<Rc<Routine>>>,
    structs: NameMap<StructType>,
}

impl Definitions {
    fn table(&self, kind: RoutineKind) -> &NameMap<Vec<Rc<Routine>>> {
        match kind {
            RoutineKind::Function => &self.functions,
            RoutineKind::Macro => &self.macros,
            RoutineKind::PseudoCommand => &self.pseudocmds,
        }
    }

    fn table_mut(&mut self, kind: RoutineKind) -> &mut NameMap<Vec<Rc<Routine>>> {
        match kind {
            RoutineKind::Function => &mut self.functions,
            RoutineKind::Macro => &mut self.macros,
            RoutineKind::PseudoCommand => &mut self.pseudocmds,
        }
    }
}

/// A label or constant. Symbols outlive the pass that defined them, so the next pass can
/// resolve forward references. `defined_pass == 0` marks a built-in.
#[derive(Debug)]
struct Symbol {
    pass_stable: bool,
    zero_page: bool,
    value: Value,
    /// `.const` and `.enum` names are left out of `.sym` / `.vs` files.
    is_const: bool,
    /// The value itself depends on a forward reference.
    forward: bool,
    defined_pass: usize,
}

impl Symbol {
    fn built_in(value: Value) -> Self {
        Self {
            value,
            pass_stable: true,
            is_const: true,
            forward: false,
            zero_page: false,
            defined_pass: 0,
        }
    }
}

#[derive(Debug, Clone)]
struct Variable {
    pass_stable: bool,
    value: Value,
    forward: bool,
}

impl Variable {
    /// Containers track forward references per element instead of as a whole.
    fn new(value: Value, forward: bool) -> Self {
        let (value, forward) = match value {
            Value::Forward(inner) => (*inner, true),
            value => {
                let later = forward && !value.is_container();
                (value, later)
            }
        };
        Self {
            pass_stable: value.pass_stable(),
            value,
            forward,
        }
    }
}

#[derive(Debug)]
struct Scope {
    hide_locals: bool,
    parent: Option<ScopeId>,
    /// Tells this scope from later ones with the same index.
    serial: u64,
    /// Last pass that entered this scope; older scopes are leftovers from a branch not taken.
    last_pass: usize,
    /// Number of named scopes around this one.
    named_depth: usize,
    /// True for transparent control-flow scopes (`.for`, `.while`, `.if`)
    /// so multi-labels (`!loop-`, `!done+`) can cross them into the enclosing scope.
    is_transparent: bool,
    /// True inside `.function` calls, whose scopes are discarded afterwards.
    is_transient: bool,
    /// A definition elsewhere (`@name`) refers to this scope, so it must be kept.
    is_pinned: bool,
    /// New anonymous scope with no references to its constants before declaration.
    local_constants: bool,
    symbols: NameMap<Symbol>,
    /// Named child scopes (for `scopeName.label` lookups and namespaces).
    children: NameMap<ScopeId>,
    /// Mutable `.var` bindings (reset each pass).
    vars: NameMap<Variable>,
    defs: Option<Box<Definitions>>,
}

impl Scope {
    fn new(parent: Option<ScopeId>, is_transient: bool) -> Self {
        Self {
            parent,
            hide_locals: false,
            serial: 0,
            last_pass: 0,
            named_depth: 0,
            is_transparent: false,
            is_transient,
            is_pinned: false,
            local_constants: false,
            symbols: NameMap::default(),
            children: NameMap::default(),
            vars: NameMap::default(),
            defs: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct MultiLabelEntry {
    scope: ScopeId,
    name: String,
    pc: i64,
}

/// Checks and padding applied when blocks are combined into an output.
#[derive(Debug, Clone, Default)]
struct OutputRules {
    modifier: Option<String>,
    arguments: Vec<(String, ModifierArg)>,
    min: Option<u32>,
    max: Option<u32>,
    fill: bool,
    fill_byte: u8,
    allow_overlap: bool,
}

/// Evaluated `[name=value, ...]` parameters of `.segmentdef`, `.segment` and `.file`.
#[derive(Debug, Default)]
struct SegmentParams {
    dest: String,
    imports: Vec<MemoryBlock>,
    name: Option<String>,
    format: Option<OutputFormat>,
    start: Option<u32>,
    start_after: Option<String>,
    align: Option<u32>,
    is_virtual: bool,
    out_prg: Option<String>,
    out_bin: Option<String>,
    segments: Vec<String>,
    rules: OutputRules,
}

#[derive(Debug, Clone)]
struct SegmentState {
    dest: String,
    blocks: Vec<MemoryBlock>,
    cur_block: Option<usize>,
    pc: u32,
    start: Option<u32>,
    is_virtual: bool,
    out_prg: Option<String>,
    out_bin: Option<String>,
    /// Other segments whose blocks are included in this one.
    includes: Vec<String>,
    rules: OutputRules,
    span: SourceSpan,
}

impl SegmentState {
    fn new(start: Option<u32>, params: SegmentParams, span: SourceSpan) -> Self {
        Self {
            dest: params.dest,
            blocks: params.imports,
            cur_block: None,
            pc: start.unwrap_or(DEFAULT_PC),
            start,
            is_virtual: params.is_virtual,
            out_prg: params.out_prg,
            out_bin: params.out_bin,
            includes: params.segments,
            rules: params.rules,
            span,
        }
    }
}

#[derive(Debug, Clone)]
struct FileOutSpec {
    imports: Vec<MemoryBlock>,
    name: String,
    segments: Vec<String>,
    format: OutputFormat,
    rules: OutputRules,
    span: SourceSpan,
}

const DEFAULT_SEGMENT: &str = "Default";
const IN_PSEUDOPC: &str = "a .pseudopc block";

fn wrap_forward(value: Value, forward: bool) -> Value {
    if forward && !value.is_container() && !value.is_unresolved() {
        Value::Forward(Box::new(value))
    } else {
        value
    }
}

pub fn assemble(
    entry_file: &str,
    vfs: &dyn FileProvider,
    options: &AssembleOptions,
) -> AssembleResult {
    let mut noop = NoopPluginHost;
    assemble_with_plugins(entry_file, vfs, &mut noop, options)
}

pub fn assemble_with_plugins(
    entry_file: &str,
    vfs: &dyn FileProvider,
    plugins: &mut dyn PluginHost,
    options: &AssembleOptions,
) -> AssembleResult {
    assemble_with_listing(entry_file, vfs, plugins, options, None)
}

/// Actual instruction emissions, before any file-level modifier. Keep the first
/// expansion of each source line and count subsequent expansions.
#[derive(Debug, Clone)]
pub struct Instruction {
    pub cpu: Cpu,
    pub mnemonic: String,
    pub address: u32,
    pub bytes: Vec<u8>,
    pub count: usize,
}
#[derive(Default)]
pub struct Listing {
    pub first: BTreeMap<(Arc<str>, usize), Instruction>,
    pub emissions: Vec<(SourceSpan, Instruction, u32)>,
    pub blocks: Vec<(String, String, u32, usize, bool, SourceSpan)>,
    pending: HashMap<ScopeId, BTreeMap<String, SourceSpan>>,
    collect_tests: bool,
    pub checks: Vec<(SourceSpan, String, bool, String)>,
    pub definitions: BTreeMap<String, SourceSpan>,
    pub block_bytes: Vec<Vec<u8>>,
    pub source: Vec<crate::preproc::PreprocItem>,
    pub truncated: bool,
}
impl Listing {
    pub fn new() -> Self {
        Self::default()
    }
    fn record(&mut self, span: &SourceSpan, instruction: Instruction, call: u32) {
        let key = (span.file.clone(), span.line);
        if self.first.len() < 65536 || self.first.contains_key(&key) {
            self.first
                .entry(key)
                .and_modify(|i| i.count += 1)
                .or_insert_with(|| instruction.clone());
        }
        if self.emissions.len() < 65536 {
            self.emissions.push((span.clone(), instruction, call));
        } else {
            self.truncated = true
        }
    }
}

pub fn assemble_with_listing(
    entry_file: &str,
    vfs: &dyn FileProvider,
    plugins: &mut dyn PluginHost,
    options: &AssembleOptions,
    mut listing: Option<&mut Listing>,
) -> AssembleResult {
    if let Some(output) = listing.as_mut() {
        **output = Listing::new()
    }
    let mut diagnostics = Vec::new();

    // 1. Parse built-in autoinclude macros
    let mut auto_pp = Preprocessor::new(vfs, Vec::<String>::new(), Vec::new());
    let auto_items = auto_pp.process_source("<autoinclude>", AUTOINCLUDE_SOURCE);
    let auto_tokens = lex_items(&auto_items, &mut diagnostics);
    let mut auto_parser = Parser::new(auto_tokens);
    let auto_stmts = auto_parser.parse_program();
    diagnostics.extend(auto_parser.diagnostics);

    // 2. Preprocess, lex, and parse user entry file
    let mut pp = Preprocessor::new(vfs, options.defines.clone(), options.lib_dirs.clone());
    let items = pp.process_file(entry_file);
    diagnostics.extend(pp.diagnostics);

    let tokens = crate::lexer::lex_source(&items, &mut diagnostics, options.strict_kickass);
    let mut parser = Parser::new(tokens);
    parser.strict_kickass = options.strict_kickass;
    parser.pseudo_c3x = options.pseudo_c3x;
    parser.columns = options.debug_dump.then(Default::default);
    let user_stmts = parser.parse_program();
    diagnostics.extend(parser.diagnostics);

    if options.parse_only
        && diagnostics
            .iter()
            .all(|d| d.severity != DiagnosticSeverity::Error)
    {
        names::check(&auto_stmts, &user_stmts, &mut diagnostics);
    }
    if options.parse_only
        || diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error)
    {
        return AssembleResult {
            debug_xml: None,
            segment_map: None,
            blocks: Vec::new(),
            extra_files: Vec::new(),
            prg_indices: Vec::new(),
            symbols: BTreeMap::new(),
            symbol_tree: SymbolScope::default(),
            logs: Vec::new(),
            diagnostics,
            lines: Vec::new(),
            file_lines: Vec::new(),
            line_calls: Vec::new(),
            line_files: Vec::new(),
        };
    }

    let max_passes = if options.max_passes == 0 {
        20
    } else {
        options.max_passes
    };

    let mut ctx = ExecCtx::new(vfs, plugins, entry_file, options.lib_dirs.clone());

    ctx.strict_kickass = options.strict_kickass;
    ctx.seed = options.seed;
    ctx.initial_cpu = if options.dtv {
        Cpu::Dtv
    } else if options.exclude_illegal {
        Cpu::Legal6502
    } else {
        Cpu::Mos6502
    };
    ctx.lines.listing = listing.as_ref().map(|_| Listing {
        collect_tests: options.collect_tests,
        ..Listing::new()
    });
    ctx.debug_dump = options.debug_dump;
    ctx.lines.statement_ranges = options.debug_dump;
    if options.debug_dump {
        ctx.lines.line_file(&Arc::from(entry_file));
    }
    ctx.debug_columns = parser.columns.unwrap_or_default();
    ctx.cmd_line_vars = options.cmd_line_vars.clone();
    // Execute auto-included definitions once into root scope
    ctx.exec_stmts(&auto_stmts);

    // Repeat until a pass gives the same symbols as the one before it
    for _ in 0..max_passes {
        ctx.run_pass(&user_stmts, Phase::Resolve);
        if ctx.budget.fatal || !ctx.pass.convergence.changed {
            break;
        }
    }

    let mut outputs = Outputs::default();
    if !ctx.budget.fatal {
        // Final output pass (emits diagnostics, .print, .assert, .asserterror)
        ctx.run_pass(&user_stmts, Phase::Emit);
        ctx.finish_reports();
        ctx.lines.stmt_span = SourceSpan::new(entry_file, 1, 1);
        if ctx.messages.errors.is_empty() {
            ctx.report_unsettled(max_passes);
        }
        if ctx.messages.errors.is_empty() {
            outputs = ctx.build_outputs();
            outputs
                .files
                .extend(std::mem::take(&mut ctx.pass.script_files).into_iter().map(
                    |(name, bytes)| OutputFile {
                        name,
                        bytes,
                        format: OutputFormat::Bin,
                        lines: Vec::new(),
                    },
                ));
        }
    }
    let debug_xml = if ctx.debug_dump && ctx.messages.errors.is_empty() {
        Some(ctx.debug_document())
    } else {
        None
    };
    // 5.25 reports unresolved identifiers before instruction evaluation errors.
    // Keep source order within each group and retain the other diagnostics.
    if options.strict_kickass {
        ctx.messages
            .errors
            .sort_by_key(|d| d.code != DiagnosticCode::UnknownSymbol);
    }
    diagnostics.extend(std::mem::take(&mut ctx.messages.errors));
    diagnostics.append(&mut ctx.messages.warnings);
    let failed = diagnostics
        .iter()
        .any(|d| d.severity == DiagnosticSeverity::Error);
    if failed {
        outputs.lines.clear();
        ctx.lines.calls.clear();
        ctx.lines.files.clear();
    }

    // Keep the existing public result layout for Rust and WASM callers.
    let mut extra_files = Vec::with_capacity(outputs.files.len());
    let mut file_lines = Vec::new();
    let mut prg_indices = Vec::new();
    for file in outputs.files {
        if file.format == OutputFormat::Prg {
            prg_indices.push(extra_files.len());
        }
        extra_files.push((file.name, file.bytes));
        if !failed {
            file_lines.push(file.lines);
        }
    }

    if !failed {
        if let (Some(output), Some(entries)) = (listing, ctx.lines.listing.take()) {
            *output = entries;
            output.source = items;
            // Publish only names reachable through the same scopes as .sym.
            let mut work = vec![(ScopeId::ROOT, String::new())];
            while let Some((id, prefix)) = work.pop() {
                let scope = &ctx.names.scopes[id];
                if scope.hide_locals {
                    continue;
                }
                if let Some(names) = output.pending.remove(&id) {
                    for (name, span) in names {
                        output.definitions.insert(format!("{prefix}{name}"), span);
                    }
                }
                for (name, child) in &scope.children {
                    if ctx.names.scopes[*child].last_pass == ctx.pass.number {
                        work.push((*child, format!("{prefix}{name}.")));
                    }
                }
            }
            output.pending.clear();
            let mut remaining = 1024 * 1024;
            for name in &ctx.memory.segment_order {
                for b in &ctx.memory.segments[name].blocks {
                    if !b.bytes.is_empty() {
                        let size = if b.is_virtual {
                            0
                        } else {
                            b.bytes.len().min(remaining)
                        };
                        remaining -= size;
                        output.block_bytes.push(b.bytes[..size].to_vec());
                        output.blocks.push((
                            name.clone(),
                            b.name.clone(),
                            b.start,
                            b.bytes.len(),
                            b.is_virtual,
                            b.span.clone(),
                        ));
                    }
                }
            }
        }
    }

    // Collect hierarchical symbol tree & root-level numeric labels for .sym / .vs output
    let symbol_tree = build_symbol_tree(&ctx.names.scopes, ScopeId::ROOT, ctx.pass.number);
    let symbols = symbol_tree.labels.clone();

    AssembleResult {
        segment_map: (!failed && ctx.memory.segment_order.len() > 1).then(|| {
            let mut map = String::from("Memory Map\n----------\n");
            for name in &ctx.memory.segment_order {
                let segment = &ctx.memory.segments[name];
                map.push_str(name);
                map.push_str("-segment:\n");
                crate::output::append_memory_map(&mut map, &segment.blocks);
            }
            map
        }),
        debug_xml,
        blocks: outputs.blocks,
        extra_files,
        prg_indices,
        symbols,
        symbol_tree,
        logs: std::mem::take(&mut ctx.messages.logs),
        diagnostics,
        lines: outputs.lines,
        file_lines,
        line_calls: std::mem::take(&mut ctx.lines.calls),
        line_files: std::mem::take(&mut ctx.lines.files),
    }
}

pub use stdlib::{script_signatures, ScriptSignature};

pub use parameters::PARAMETERS;
