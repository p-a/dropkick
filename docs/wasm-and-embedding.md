# WebAssembly & Rust Embedding Guide

`dropkick-core` has zero OS filesystem dependencies — every file read goes through `FileProvider` and every modifier goes through `PluginHost`. This makes it straightforward to run Dropkick inside a browser, Node.js, or a custom Rust tool.

---

## 1. Using `dropkick_wasm.wasm` in JavaScript / TypeScript

### Building the WASM Module

```sh
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown -p dropkick-wasm
# Output: target/wasm32-unknown-unknown/release/dropkick_wasm.wasm (~1.1 MB, includes PNG/GIF/JPEG/BMP support)
```

### High-Level ESM Wrapper (`crates/dropkick-wasm/js/dropkick.mjs`)

Zero external dependencies; works in modern browsers and Node.js 18+.

```js
import fs from "node:fs";
import { DropkickWasm } from "./crates/dropkick-wasm/js/dropkick.mjs";

const wasmBytes = fs.readFileSync(
  "target/wasm32-unknown-unknown/release/dropkick_wasm.wasm",
);
const dk = await DropkickWasm.instantiate(wasmBytes);

// Optional: configure preprocessor defines and library search dirs
dk.clearOptions();
dk.addDefine("PAL");
dk.addLibDir("libs");

// Optional: register a JS callback modifier
dk.registerModifier("XorMask", (bytes, args, startAddr) => {
  const key = Number(args[0] ?? 0) & 0xff;
  return bytes.map((b) => b ^ key);
});

// Optional: register a portable `.wasm` cruncher plugin directly
// (or add the `.wasm` file to the VFS and use `.plugin "cruncher.wasm"` in `.asm`)
// dk.registerWasmPlugin(cruncherWasmBytes);

// Populate the in-memory virtual filesystem (strings or Uint8Array/ArrayBuffer)
dk.clearFiles();
dk.addFile(
  "main.asm",
  `
  * = $1000
  start:
      .modify XorMask($55) { .byte $00, $ff }
  `,
);

// Assemble -> returns Uint8Array of PRG bytes (throws Error with diagnostics on failure)
const prg = dk.assemble("main.asm");
const symText = dk.lastSymbols(); // KickAssembler-format .sym text
const files = dk.lastFiles(); // [{ name, bytes }] from `.file`, `outPrg`, and `outBin`
const log = dk.lastLog(); // `.print` output
```

### `DropkickWasm` API Summary

| Method | Description |
|---|---|
| `static async instantiate(wasmBytes)` | Instantiate `dropkick_wasm.wasm` and wire up the `dropkick_host` bridge. |
| `clearFiles()` | Reset the in-memory VFS. |
| `addFile(path, stringOrBytes)` | Add a source, binary, SID, image, or `.wasm` plugin file to the VFS. |
| `clearOptions()` | Clear preprocessor defines and library search dirs. |
| `setStrictKickass(enabled = true)` | Enable or disable 5.25 portability checks. |
| `addCmdLineVar(key, value)` | Add a string to `cmdLineVars`. Read script output from `lastFiles()`. |
| `addDefine(name)` | Add a `-define` symbol. |
| `addLibDir(dir)` | Add a `-libdir` search directory. |
| `registerModifier(name, fn)` | Register `fn(bytes: Uint8Array, args: string[], startAddr: number) => Uint8Array`. |
| `registerWasmPlugin(wasmBytes, explicitName?)` | Compile and register a `.wasm` plugin implementing ABI v1. Returns the registered name. |
| `assemble(entryPath)` | Assemble `entryPath` from the VFS. Returns `Uint8Array` PRG bytes of the default output or throws `Error`. A program that only writes named files returns an empty PRG (`00 00`); use `lastFiles()`. |
| `lastSymbols()` | Return the hierarchical `.sym` text from the last successful `assemble()` call. |
| `lastFiles()` | Return the files written by `.file`, `outPrg`, and `outBin` in the last `assemble()` call as `[{ name, bytes }]`; empty if it failed. |
| `lastLines(fileIndex?)` | Return which source lines emitted which bytes in the last successful `assemble()` call, as `{ files, calls, data }`: of the default output, or of `lastFiles()[fileIndex]`. `data` is a `Uint32Array` with five numbers per entry: address, length, index in `files`, line, and 1 + the index of the macro or pseudocommand call that the line is in (`0`: none). `calls` has three numbers per call: index in `files`, line, and 1 + the index of the call around it. |
| `lastLookups()` | Return the files that the last `assemble()` call looked for, as `{ found, missing }`, also if it failed. Add a missing file that you do have, and assemble again. |
| `lastDiagnostics()` | Return all diagnostics in assembly order, even after an exception. Each has `severity` (`"error"` or `"warning"`), `code`, `message`, `file`, `line` and `column`. Older modules return an empty array. |
| `lastWarnings()` | Return warnings from the latest assembly, including successful builds. |
| `lastLog()` | Return the `.print` output of the last `assemble()` call, one line each, also if it failed. |

---

## 2. Low-Level WASM C-ABI Reference

If you embed `dropkick_wasm.wasm` from another host (Go, Python, Swift, custom JS), the module uses the following ABI:

Source `.plugin` declarations apply only during the current assembly. Registrations made with `registerModifier` and `registerWasmPlugin` persist, even if a source temporarily uses the same name.

### Host Imports (module `"dropkick_host"`)

- `dk_host_modify(name_ptr, name_len, data_ptr, data_len, args_ptr, args_len, start_addr) -> i32`
  - Called when `.modify` executes. Deliver output bytes via `dk_set_modifier_result` (return `0`) or an error string via `dk_set_modifier_error` (return non-zero).
- `dk_host_register_wasm_plugin(name_ptr, name_len, wasm_ptr, wasm_len) -> i32`
  - Called when `.plugin [Name] "file.wasm"` executes in `.asm`. `name_len == 0` means probe `dk_plugin_name_ptr`/`len`. Return `0` on success.

### Guest Exports

- Modifier arguments: call `dk_use_framed_args()` once per instance to receive each argument as a little-endian 32-bit byte length followed by UTF-8 bytes in `dk_host_modify`. The JS wrapper opts in automatically. Other hosts default to newline-delimited UTF-8.
- `dk_diagnostics_ptr()` and `dk_diagnostics_len()` expose consecutive records until the next assembly. Read three little-endian u32 values (warning flag, line, column), then code, message and file as UTF-8 strings each prefixed by a little-endian u32 byte length. Source positions start at 1 and use 0 when unavailable.
- Warnings: `dk_warnings_ptr()`, `dk_warnings_len()` return newline-separated UTF-8 diagnostics.
- Memory management: `memory`, `dk_alloc(len) -> ptr`, `dk_free(ptr, len)`
- Virtual filesystem: `dk_vfs_clear()`, `dk_vfs_add_file(path_ptr, path_len, data_ptr, data_len)`
- Options: `dk_opt_clear()`, `dk_opt_strict_kickass(enabled)`, `dk_opt_var(ptr, len)` for UTF-8 `key=value`, `dk_opt_define(ptr, len)`, `dk_opt_libdir(ptr, len)`
- Modifier result delivery: `dk_set_modifier_result(ptr, len)`, `dk_set_modifier_error(ptr, len)`
- Assembly & outputs: `dk_assemble(entry_ptr, entry_len) -> i32` (`0` = ok, `1` = error), `dk_output_ptr()`, `dk_output_len()`, `dk_sym_ptr()`, `dk_sym_len()`, `dk_log_ptr()`, `dk_log_len()`, `dk_error_ptr()`, `dk_error_len()`
- Named output files: `dk_file_count()`, `dk_file_name_ptr(i)`, `dk_file_name_len(i)`, `dk_file_ptr(i)`, `dk_file_len(i)`
- Line table: `dk_line_count(output)`, `dk_lines_ptr(output)` (output `0` is the default one, `1 + i` is named file `i`; five little-endian `u32` per entry), `dk_line_call_count()`, `dk_line_calls_ptr()` (three `u32` per call), `dk_line_file_count()`, `dk_line_file_name_ptr(i)`, `dk_line_file_name_len(i)`
- File lookups: `dk_lookup_count()`, `dk_lookup_name_ptr(i)`, `dk_lookup_name_len(i)`, `dk_lookup_found(i)`

All pointer arguments safely tolerate `ptr == 0` when `len == 0`.

---

## 3. Embedding `dropkick-core` in Rust

```rust
use dropkick_core::{
    assemble_with_plugins, AssembleOptions, CallbackPluginHost, MemoryFileProvider,
};

let mut vfs = MemoryFileProvider::new();
vfs.add_text("main.asm", "* = $1000\nstart: lda #$01\n rts\n");

let mut plugins = CallbackPluginHost::new();
plugins.register("Invert", |input| {
    Ok(input.bytes.iter().map(|b| !b).collect())
});

let opts = AssembleOptions {
    defines: vec!["PAL".into()],
    lib_dirs: vec![],
    max_passes: 20,
};

let res = assemble_with_plugins("main.asm", &vfs, &mut plugins, &opts);
assert!(!res.has_errors(), "{:?}", res.diagnostics);

let prg: Vec<u8> = res.prg_bytes();
let bin: Vec<u8> = res.bin_bytes();
let sym: String = res.symbol_file();
let vs: String = res.vice_symbols();
let map: String = res.memory_map();
// Source lines and the addresses they emitted: `res.lines`, `res.file_lines`, `res.line_calls`,
// `res.line_files`
// Any `.file [...]` or `outPrg`/`outBin` outputs:
for (filename, bytes) in &res.extra_files {
    // ...
}
```

To plug in custom storage (e.g., ZIP archive, HTTP cache, or IDE buffer), implement the `FileProvider` trait (`read_bytes`, with optional `resolve` and `read_text` overrides).

### Diagnostic codes

Rust callers can inspect `result.first_error().map(|error| error.code)` or each entry in `result.diagnostics`. Use `DiagnosticCode::as_str()` for the stable name. Use the constructors `Diagnostic::error` and `Diagnostic::warning` when creating diagnostics. Existing struct literals now need a `code` field.

JS callers can read `error.code` on errors thrown by `assemble()`. The low-level exports `dk_error_code_ptr()` and `dk_error_code_len()` expose the first error's UTF-8 code, with zero length after success. For example, an undefined branch label gives `UnknownSymbol`, an immediate branch gives `InvalidAddressingMode`, and an unreachable branch gives `BranchOutOfRange`. Unclassified diagnostics use `General`. Keep displaying the message and handle unfamiliar codes gracefully.

## Editor queries and instruction listings

Use a persistent analysis instance per project. Update changed buffers before querying. Positions use zero-based lines and UTF-16 columns. The file list determines lookup order.

```js
const file = "main.asm";
dk.analysis({ op: "update", file, text: "*=$1000\nlda #1" });
const items = dk.analysis({
  op: "query", method: "textDocument/completion", file, files: [file],
  params: { position: { line: 1, character: 2 } },
});
```

The native server accepts the same payload via `dropkick/analysis`. Standalone clients can also use its advertised standard LSP methods.

To collect machine code, call `dk.enableListing()` on the assembler instance before assembly. After success, `dk.lastListing()` returns the first emitted instruction for each source line, its logical address, bytes, mode, cycle estimate when known and emission count. The listing is limited to 65,536 distinct source lines. Failed assemblies clear previous results. Call `dk.enableListing(false)` to disable collection.

### Snapshot access

With listing enabled, `dk.lastSnapshot()` returns the per-line `listing`, ordered `emissions`, preprocessed `source`, segment `blocks` and a `truncated` flag. A nonzero emission `call` refers to one plus the call index in `dk.lastLines().calls`. Source lines in the snapshot are zero-based. The line table keeps its existing one-based numbering. Order is capped at 65,536 emissions. Block previews are hexadecimal with a shared 1 MiB limit. Virtual blocks carry a size without preview bytes. Failed assemblies return `null`. Listing collection remains opt-in.
