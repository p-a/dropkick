use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use dropkick_core::{
    assemble, assemble_with_plugins, AssembleOptions, FileProvider, LineCall, LineEntry,
    MemoryFileProvider, ModifierInput, PluginHost, PluginSpec,
};

thread_local! {
    static LISTING:std::cell::Cell<bool>=const {std::cell::Cell::new(false)};
    static VFS: RefCell<MemoryFileProvider> = RefCell::new(MemoryFileProvider::new());
    static OPTIONS: RefCell<AssembleOptions> = RefCell::new(AssembleOptions::default());
    static LAST: RefCell<AssemblySnapshot> = RefCell::default();
    static FRAMED_ARGS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static MOD_RESULT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static MOD_ERROR: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "dropkick_host")]
extern "C" {
    /// Invoked by `.modify Name(args...) { ... }` inside WASM.
    /// The JS host reads `name`, `data`, and `args` (UTF-8, optionally length-prefixed) from linear memory,
    /// runs the registered JS modifier or plugin `.wasm` instance, writes output bytes into
    /// guest memory via `dk_alloc` + `dk_set_modifier_result` (or `dk_set_modifier_error`),
    /// and returns `0` on success or non-zero on error.
    fn dk_host_modify(
        name_ptr: *const u8,
        name_len: usize,
        data_ptr: *const u8,
        data_len: usize,
        args_ptr: *const u8,
        args_len: usize,
        start_addr: u32,
    ) -> i32;

    /// Invoked when `.plugin [Name] "file.wasm"` is encountered in assembly source.
    /// `name_len == 0` means the host should probe `dk_plugin_name_ptr/len` from the plugin.
    /// Returns `0` on success or non-zero on error (after calling `dk_set_modifier_error`).
    fn dk_host_register_wasm_plugin(
        name_ptr: *const u8,
        name_len: usize,
        wasm_ptr: *const u8,
        wasm_len: usize,
    ) -> i32;
}

/// Opt in per instance so older hosts keep receiving the original newline format.
#[no_mangle]
pub extern "C" fn dk_use_framed_args() {
    FRAMED_ARGS.with(|enabled| enabled.set(true));
}

struct WasmHostBridge;

impl PluginHost for WasmHostBridge {
    fn register_plugin(&mut self, spec: &PluginSpec, vfs: &dyn FileProvider) -> Result<(), String> {
        match spec {
            PluginSpec::Exec { name, .. } => Err(format!(
                "External exec plugin '{name}' is not available in WebAssembly (use a .wasm plugin or JS callback)"
            )),
            PluginSpec::Wasm { name, path } => {
                let bytes = vfs.read_bytes(path)?;
                #[cfg(target_arch = "wasm32")]
                {
                    let name_str = name.as_deref().unwrap_or("");
                    MOD_ERROR.with(|e| e.borrow_mut().clear());
                    let rc = unsafe {
                        dk_host_register_wasm_plugin(
                            name_str.as_ptr(),
                            name_str.len(),
                            bytes.as_ptr(),
                            bytes.len(),
                        )
                    };
                    if rc == 0 {
                        Ok(())
                    } else {
                        let msg = MOD_ERROR.with(|e| {
                            String::from_utf8_lossy(&e.borrow()).into_owned()
                        });
                        Err(if msg.is_empty() {
                            format!("Host failed to register WASM plugin '{path}'")
                        } else {
                            msg
                        })
                    }
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let _ = (name, bytes);
                    Err("WasmHostBridge is only active on wasm32 targets".into())
                }
            }
        }
    }

    fn run_modifier(&self, input: &ModifierInput<'_>) -> Result<Vec<u8>, String> {
        #[cfg(target_arch = "wasm32")]
        {
            let args_bytes = if FRAMED_ARGS.with(|enabled| enabled.get()) {
                let mut bytes = Vec::new();
                for arg in input.args {
                    let text = arg.to_arg_string();
                    bytes.extend_from_slice(&(text.len() as u32).to_le_bytes());
                    bytes.extend_from_slice(text.as_bytes());
                }
                bytes
            } else {
                dropkick_core::plugin::checked_args_payload(input.args)?
            };
            MOD_RESULT.with(|r| r.borrow_mut().clear());
            MOD_ERROR.with(|e| e.borrow_mut().clear());
            let rc = unsafe {
                dk_host_modify(
                    input.name.as_ptr(),
                    input.name.len(),
                    input.bytes.as_ptr(),
                    input.bytes.len(),
                    args_bytes.as_ptr(),
                    args_bytes.len(),
                    input.start_addr,
                )
            };
            if rc == 0 {
                Ok(MOD_RESULT.with(|r| r.borrow().clone()))
            } else {
                let msg = MOD_ERROR.with(|e| String::from_utf8_lossy(&e.borrow()).into_owned());
                Err(if msg.is_empty() {
                    format!("Host modifier '{}' failed (code {rc})", input.name)
                } else {
                    msg
                })
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            Err(format!("Unknown modifier plugin '{}'", input.name))
        }
    }
}

/// Assemble a single in-memory source string into a C64 PRG byte vector.
pub fn assemble_single_source(filename: &str, source: &str) -> Result<Vec<u8>, String> {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text(filename, source);
    let result = assemble(filename, &vfs, &AssembleOptions::default());
    if let Some(err) = result.first_error() {
        Err(err.to_string())
    } else {
        Ok(result.prg_bytes())
    }
}

/// Allocate `len` bytes in WASM linear memory for host-to-guest transfers.
#[no_mangle]
pub extern "C" fn dk_alloc(len: usize) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

/// Free a buffer previously allocated by `dk_alloc`.
///
/// # Safety
/// The pointer and length must match a live allocation from this module. Free it only once.
#[no_mangle]
pub unsafe extern "C" fn dk_free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() && len > 0 {
        drop(Vec::from_raw_parts(ptr, 0, len));
    }
}

/// Clear all files from the in-memory WASM virtual filesystem.
#[no_mangle]
pub extern "C" fn dk_vfs_clear() {
    VFS.with(|v| *v.borrow_mut() = MemoryFileProvider::new());
}

/// Clear all assembler options (defines and library directories).
#[no_mangle]
pub extern "C" fn dk_opt_clear() {
    OPTIONS.with(|o| *o.borrow_mut() = AssembleOptions::default());
}

#[no_mangle]
pub extern "C" fn dk_opt_collect_tests(enabled: bool) {
    OPTIONS.with(|o| o.borrow_mut().collect_tests = enabled);
}

#[no_mangle]
pub extern "C" fn dk_opt_strict_kickass(enabled: bool) {
    OPTIONS.with(|o| o.borrow_mut().strict_kickass = enabled);
}

#[no_mangle]
pub extern "C" fn dk_opt_seed(seed: i64) {
    OPTIONS.with(|o| o.borrow_mut().seed = Some(seed));
}

/// Add a key=value string to cmdLineVars.
///
/// # Safety
/// The input must be readable for the duration of this call.
#[no_mangle]
pub unsafe extern "C" fn dk_opt_var(ptr: *const u8, len: usize) {
    if let Ok(arg) = std::str::from_utf8(guest_slice(ptr, len)) {
        if let Some((key, value)) = arg.split_once('=') {
            OPTIONS.with(|o| {
                o.borrow_mut()
                    .cmd_line_vars
                    .push((key.into(), value.into()))
            });
        }
    }
}
/// Add a preprocessor `-define <NAME>` symbol.
///
/// # Safety
/// Each nonempty input buffer must be readable for its stated length for the entire call.
#[no_mangle]
pub unsafe extern "C" fn dk_opt_define(ptr: *const u8, len: usize) {
    if let Ok(name) = std::str::from_utf8(guest_slice(ptr, len)) {
        if !name.is_empty() {
            OPTIONS.with(|o| o.borrow_mut().defines.push(name.to_string()));
        }
    }
}

/// Add a `-libdir <DIR>` library search directory.
///
/// # Safety
/// Each nonempty input buffer must be readable for its stated length for the entire call.
#[no_mangle]
pub unsafe extern "C" fn dk_opt_libdir(ptr: *const u8, len: usize) {
    if let Ok(dir) = std::str::from_utf8(guest_slice(ptr, len)) {
        if !dir.is_empty() {
            OPTIONS.with(|o| o.borrow_mut().lib_dirs.push(dir.to_string()));
        }
    }
}

unsafe fn guest_slice<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if len == 0 || ptr.is_null() {
        &[]
    } else {
        std::slice::from_raw_parts(ptr, len)
    }
}

/// Add a file (source, binary, SID, image, or `.wasm` plugin) to the in-memory WASM VFS.
///
/// # Safety
/// Each nonempty input buffer must be readable for its stated length for the entire call.
#[no_mangle]
pub unsafe extern "C" fn dk_vfs_add_file(
    path_ptr: *const u8,
    path_len: usize,
    data_ptr: *const u8,
    data_len: usize,
) {
    let path_slice = guest_slice(path_ptr, path_len);
    let data_slice = guest_slice(data_ptr, data_len);
    if let Ok(path) = std::str::from_utf8(path_slice) {
        if !path.is_empty() {
            VFS.with(|v| v.borrow_mut().add_bytes(path, data_slice.to_vec()));
        }
    }
}

/// Source lines and the addresses they emitted.
#[derive(Default)]
struct LineTable {
    /// For the default output, and then for every named file.
    outputs: Vec<Vec<LineEntry>>,
    calls: Vec<LineCall>,
    files: Vec<Arc<str>>,
}

/// Published in one operation after assembly. Exported pointers borrow these
/// buffers until the next dk_assemble call replaces the snapshot.
#[derive(Default)]
struct AssemblySnapshot {
    listing: Vec<u8>,
    output: Vec<u8>,
    sym: String,
    files: Vec<(String, Vec<u8>)>,
    lines: LineTable,
    lookups: Vec<(String, bool)>,
    diagnostics: Vec<u8>,
    warnings: String,
    log: String,
    error_code: &'static str,
    error: String,
}

impl AssemblySnapshot {
    fn invalid_entry() -> Self {
        let diagnostic =
            dropkick_core::Diagnostic::error("Invalid UTF-8 entry path", Default::default())
                .with_code(dropkick_core::DiagnosticCode::FileRead);
        Self {
            error_code: diagnostic.code.as_str(),
            error: diagnostic.message.clone(),
            diagnostics: encode_diagnostics(&[diagnostic]),
            ..Self::default()
        }
    }

    fn from_result(result: dropkick_core::AssembleResult, lookups: BTreeMap<String, bool>) -> Self {
        let mut snapshot = Self {
            lookups: lookups.into_iter().collect(),
            diagnostics: encode_diagnostics(&result.diagnostics),
            log: result.logs.join("\n"),
            warnings: result
                .diagnostics
                .iter()
                .filter(|d| d.severity == dropkick_core::DiagnosticSeverity::Warning)
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
            ..Self::default()
        };
        if let Some(error) = result.first_error() {
            snapshot.error_code = error.code.as_str();
            snapshot.error = result
                .diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n");
        } else {
            snapshot.output = result.prg_bytes();
            snapshot.sym = result.symbol_file();
            snapshot.files = result.extra_files;
            snapshot.lines = LineTable {
                outputs: std::iter::once(result.lines)
                    .chain(result.file_lines)
                    .collect(),
                calls: result.line_calls,
                files: result.line_files,
            };
        }
        snapshot
    }
}

/// A program can compute any number of file names.
const MAX_LOOKUPS: usize = 20_000;

/// Notes which files the assembler looks for, so that the host can add those that are missing.
struct TrackedFiles<'a> {
    files: &'a MemoryFileProvider,
    lookups: RefCell<BTreeMap<String, bool>>,
}

impl TrackedFiles<'_> {
    fn record_lookup(&self, path: &str, found: bool) {
        let mut lookups = self.lookups.borrow_mut();
        if lookups.len() < MAX_LOOKUPS && !lookups.contains_key(path) {
            lookups.insert(path.to_string(), found);
        }
    }
}

impl FileProvider for TrackedFiles<'_> {
    fn can_read(&self, path: &str) -> bool {
        let found = self.files.can_read(path);
        self.record_lookup(path, found);
        found
    }

    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, String> {
        let result = self.files.read_bytes(path);
        self.record_lookup(path, result.is_ok());
        result
    }
}

/// Called by the JS host inside `dk_host_modify` to deliver modified output bytes.
///
/// # Safety
/// Each nonempty input buffer must be readable for its stated length for the entire call.
#[no_mangle]
pub unsafe extern "C" fn dk_set_modifier_result(ptr: *const u8, len: usize) {
    let slice = guest_slice(ptr, len);
    MOD_RESULT.with(|r| *r.borrow_mut() = slice.to_vec());
}

/// Called by the JS host inside `dk_host_modify` or `dk_host_register_wasm_plugin` on error.
///
/// # Safety
/// Each nonempty input buffer must be readable for its stated length for the entire call.
#[no_mangle]
pub unsafe extern "C" fn dk_set_modifier_error(ptr: *const u8, len: usize) {
    let slice = guest_slice(ptr, len);
    MOD_ERROR.with(|e| *e.borrow_mut() = slice.to_vec());
}

/// Assemble `entry_path` from the in-memory WASM VFS.
/// Returns `0` on success (read PRG via `dk_output_ptr`/`dk_output_len`)
/// or `1` on error (read UTF-8 message via `dk_error_ptr`/`dk_error_len`).
///
/// # Safety
/// Each nonempty input buffer must be readable for its stated length for the entire call.
#[no_mangle]
pub unsafe extern "C" fn dk_assemble(entry_ptr: *const u8, entry_len: usize) -> i32 {
    let entry_slice = guest_slice(entry_ptr, entry_len);
    let snapshot = match std::str::from_utf8(entry_slice) {
        Ok(entry) => assemble_entry(entry),
        Err(_) => AssemblySnapshot::invalid_entry(),
    };
    let status = i32::from(!snapshot.error_code.is_empty());
    LAST.set(snapshot);
    status
}

fn assemble_entry(entry: &str) -> AssemblySnapshot {
    let mut bridge = WasmHostBridge;
    let opts = OPTIONS.with(|o| o.borrow().clone());
    let mut listing = dropkick_core::assembler::Listing::new();
    let (result, lookups) = VFS.with(|v| {
        let vfs = v.borrow();
        let files = TrackedFiles {
            files: &vfs,
            lookups: RefCell::default(),
        };
        let result = if LISTING.get() {
            dropkick_core::assembler::assemble_with_listing(
                entry,
                &files,
                &mut bridge,
                &opts,
                Some(&mut listing),
            )
        } else {
            assemble_with_plugins(entry, &files, &mut bridge, &opts)
        };
        (result, files.lookups.into_inner())
    });
    let success = LISTING.get() && !result.has_errors();
    let emits_default = success && result.emits_default(opts.strict_kickass);
    // Joining messages loses the distinction between an empty print and no
    // print, and between a multiline message and several individual prints.
    let log_lines =
        (success && result.logs.iter().any(|s| s.is_empty() || s.contains('\n'))).then(|| {
            result
                .logs
                .iter()
                .map(|s| 1 + s.matches('\n').count())
                .collect::<Vec<_>>()
        });
    let mut snapshot = AssemblySnapshot::from_result(result, lookups);
    if success {
        let mut data = dropkick_analysis::listing::snapshot(&listing);
        data["emitsDefault"] = emits_default.into();
        if let Some(lines) = log_lines {
            data["logLineCounts"] = lines.into();
        }
        snapshot.listing = serde_json::to_vec(&data).unwrap_or_default();
    }
    snapshot
}

#[no_mangle]
pub extern "C" fn dk_output_ptr() -> *const u8 {
    LAST.with_borrow(|snapshot| snapshot.output.as_ptr())
}

#[no_mangle]
pub extern "C" fn dk_output_len() -> usize {
    LAST.with_borrow(|snapshot| snapshot.output.len())
}

fn with_file<T>(index: usize, default: T, read: impl FnOnce(&(String, Vec<u8>)) -> T) -> T {
    LAST.with_borrow(|snapshot| snapshot.files.get(index).map_or(default, read))
}

/// Number of files written by `.file` and `outPrg`/`outBin` in the last `dk_assemble`.
#[no_mangle]
pub extern "C" fn dk_file_count() -> usize {
    LAST.with_borrow(|snapshot| snapshot.files.len())
}

#[no_mangle]
pub extern "C" fn dk_file_name_ptr(index: usize) -> *const u8 {
    with_file(index, std::ptr::null(), |(name, _)| name.as_ptr())
}

#[no_mangle]
pub extern "C" fn dk_file_name_len(index: usize) -> usize {
    with_file(index, 0, |(name, _)| name.len())
}

#[no_mangle]
pub extern "C" fn dk_file_ptr(index: usize) -> *const u8 {
    with_file(index, std::ptr::null(), |(_, bytes)| bytes.as_ptr())
}

#[no_mangle]
pub extern "C" fn dk_file_len(index: usize) -> usize {
    with_file(index, 0, |(_, bytes)| bytes.len())
}

/// Number of entries in the line table of an output of the last successful `dk_assemble`.
/// Output `0` is the default one, `1 + i` is named file `i`.
#[no_mangle]
pub extern "C" fn dk_line_count(output: usize) -> usize {
    LAST.with_borrow(|snapshot| snapshot.lines.outputs.get(output).map_or(0, Vec::len))
}

/// The line table: five little-endian `u32` per entry (address, length, file index, line, and
/// 1 + the index of the call that the line is in, or 0).
#[no_mangle]
pub extern "C" fn dk_lines_ptr(output: usize) -> *const u8 {
    LAST.with_borrow(|snapshot| {
        snapshot
            .lines
            .outputs
            .get(output)
            .map_or(std::ptr::null(), |lines| lines.as_ptr().cast())
    })
}

/// Number of macro and pseudocommand calls that the line tables refer to.
#[no_mangle]
pub extern "C" fn dk_line_call_count() -> usize {
    LAST.with_borrow(|snapshot| snapshot.lines.calls.len())
}

/// The calls: three little-endian `u32` each (file index, line, and 1 + the index of the call
/// that this one is in, or 0).
#[no_mangle]
pub extern "C" fn dk_line_calls_ptr() -> *const u8 {
    LAST.with_borrow(|snapshot| snapshot.lines.calls.as_ptr().cast())
}

#[no_mangle]
pub extern "C" fn dk_line_file_count() -> usize {
    LAST.with_borrow(|snapshot| snapshot.lines.files.len())
}

#[no_mangle]
pub extern "C" fn dk_line_file_name_ptr(index: usize) -> *const u8 {
    LAST.with_borrow(|snapshot| {
        snapshot
            .lines
            .files
            .get(index)
            .map_or(std::ptr::null(), |f| f.as_ptr())
    })
}

#[no_mangle]
pub extern "C" fn dk_line_file_name_len(index: usize) -> usize {
    LAST.with_borrow(|snapshot| snapshot.lines.files.get(index).map_or(0, |f| f.len()))
}

/// Number of files that the last `dk_assemble` looked for, also when it failed.
#[no_mangle]
pub extern "C" fn dk_lookup_count() -> usize {
    LAST.with_borrow(|snapshot| snapshot.lookups.len())
}

#[no_mangle]
pub extern "C" fn dk_lookup_name_ptr(index: usize) -> *const u8 {
    LAST.with_borrow(|snapshot| {
        snapshot
            .lookups
            .get(index)
            .map_or(std::ptr::null(), |(name, _)| name.as_ptr())
    })
}

#[no_mangle]
pub extern "C" fn dk_lookup_name_len(index: usize) -> usize {
    LAST.with_borrow(|snapshot| {
        snapshot
            .lookups
            .get(index)
            .map_or(0, |(name, _)| name.len())
    })
}

/// `1` if the file was there, `0` if not.
#[no_mangle]
pub extern "C" fn dk_lookup_found(index: usize) -> i32 {
    LAST.with_borrow(|snapshot| snapshot.lookups.get(index).is_some_and(|(_, found)| *found) as i32)
}

// Keep strings length-prefixed so messages and paths can contain arbitrary UTF-8.
// The matching reader is Dropkick.lastDiagnostics in js/dropkick.mjs.
fn encode_diagnostics(diagnostics: &[dropkick_core::Diagnostic]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for d in diagnostics {
        let warning = d.severity == dropkick_core::DiagnosticSeverity::Warning;
        for value in [warning as u32, d.span.line as u32, d.span.col as u32] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for field in [d.code.as_str(), &d.message, &d.span.file] {
            bytes.extend_from_slice(&(field.len() as u32).to_le_bytes());
            bytes.extend_from_slice(field.as_bytes());
        }
    }
    bytes
}

#[no_mangle]
pub extern "C" fn dk_diagnostics_ptr() -> *const u8 {
    LAST.with_borrow(|snapshot| snapshot.diagnostics.as_ptr())
}

#[no_mangle]
pub extern "C" fn dk_diagnostics_len() -> usize {
    LAST.with_borrow(|snapshot| snapshot.diagnostics.len())
}

#[no_mangle]
pub extern "C" fn dk_warnings_ptr() -> *const u8 {
    LAST.with_borrow(|snapshot| snapshot.warnings.as_ptr())
}

#[no_mangle]
pub extern "C" fn dk_warnings_len() -> usize {
    LAST.with_borrow(|snapshot| snapshot.warnings.len())
}

/// `.print` output of the last `dk_assemble`, one line each.
#[no_mangle]
pub extern "C" fn dk_log_ptr() -> *const u8 {
    LAST.with_borrow(|snapshot| snapshot.log.as_ptr())
}

#[no_mangle]
pub extern "C" fn dk_log_len() -> usize {
    LAST.with_borrow(|snapshot| snapshot.log.len())
}

#[no_mangle]
pub extern "C" fn dk_sym_ptr() -> *const u8 {
    LAST.with_borrow(|snapshot| snapshot.sym.as_ptr())
}

#[no_mangle]
pub extern "C" fn dk_sym_len() -> usize {
    LAST.with_borrow(|snapshot| snapshot.sym.len())
}

#[no_mangle]
pub extern "C" fn dk_error_ptr() -> *const u8 {
    LAST.with_borrow(|snapshot| snapshot.error.as_ptr())
}

#[no_mangle]
pub extern "C" fn dk_error_len() -> usize {
    LAST.with_borrow(|snapshot| snapshot.error.len())
}

/// Stable UTF-8 category of the first error, empty after a successful assembly.
#[no_mangle]
pub extern "C" fn dk_error_code_ptr() -> *const u8 {
    LAST.with_borrow(|snapshot| snapshot.error_code.as_ptr())
}

#[no_mangle]
pub extern "C" fn dk_error_code_len() -> usize {
    LAST.with_borrow(|snapshot| snapshot.error_code.len())
}
mod analysis;

#[no_mangle]
pub extern "C" fn dk_enable_listing(enable: bool) {
    LISTING.set(enable)
}
#[no_mangle]
pub extern "C" fn dk_listing_ptr() -> *const u8 {
    LAST.with_borrow(|s| s.listing.as_ptr())
}
#[no_mangle]
pub extern "C" fn dk_listing_len() -> usize {
    LAST.with_borrow(|s| s.listing.len())
}

mod sandbox;
