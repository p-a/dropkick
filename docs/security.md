# Security & Resource Limits

C64 developers routinely download and assemble third-party `.asm` sources, demo trees, and libraries. Dropkick is designed so assembling untrusted `.asm` files cannot execute arbitrary commands, write outside the output directory, crash the host with panics/stack overflows, or exhaust memory.

What a source file **can** do: read any file your user can read (through `#import`, `.import`, `LoadBinary`, ...) and embed it in the output, and replace files inside the output directory that are not inputs of the build. Use `-odir` with an empty directory for sources you do not trust.

## Threat Model & Protections

### 1. No Arbitrary Shell Execution from `.asm` Source
- `.plugin exec Name "command"` declarations inside `.asm` source files are **blocked by default** on the native CLI and unavailable in WebAssembly.
- Only CLI `-plugin Name="command"` flags explicitly passed by the user on the command line are trusted by default.
- `.modify` arguments reach an exec plugin as single, shell-quoted words. Placeholders are replaced in one pass, so an argument containing `{arg1}` or `$(...)` stays text, and a command template with a placeholder inside quotes is rejected. The external command itself still interprets its arguments, for example as options.
- If a trusted project intentionally declares `.plugin exec` inside its `.asm` files, opt in explicitly with `--allow-exec-plugins`.

### 2. Output Path Confinement
- Extra output paths declared inside source files (`.file [name="..."]`, `.segmentdef ... [outPrg="...", outBin="..."]`) are validated before any directory creation or file write:
  - Absolute paths (e.g., `/etc/...`, `/Users/...`) are rejected.
  - Parent-directory traversal (`..`), root/drive prefixes, empty names, and NUL bytes are rejected.
  - Symbolic links are followed before the check, so a link in the output directory cannot lead out of it.
  - All source-declared outputs stay strictly inside `base_dir` (`-odir` or the input file's directory). The same check applies to every output with a default name.
- No output, including `-o`, may replace a file that the build read, whether it is named directly or through a symbolic or hard link. This is checked before anything is written.

### 3. Sandboxed `.wasm` Plugins (`wasmi`)
- Native `.wasm` plugins execute inside `wasmi` with **no WASI or host filesystem/network imports**.
- **CPU fuel metering:** Each `dk_plugin_modify` call receives a bounded fuel budget (`500_000_000` fuel; `10_000_000` for name probing), terminating infinite loops cleanly with an error.
- **Memory & output limits:** `StoreLimits` caps linear memory at **64 MiB**, tables at **10,000 elements**, instances at **10**, and returned modifier output at **16 MiB**.

### 4. Safe Temp Handling for External CLI Plugins
- When an explicitly registered CLI exec plugin uses `{in}` / `{out}` templates, Dropkick creates a unique per-invocation temp directory with `0o700` permissions (on Unix) using atomic `create_dir` (PID + monotonic sequence + nanosecond timestamp) and removes it automatically via an RAII `Drop` guard even on failure.

### 5. Memory Safety in the WASM Host ABI
- All FFI slice reads in `dropkick-wasm` go through a null-checked `guest_slice` guard (`ptr.is_null() || len == 0` returns `&[]`), preventing Rust UB when JS hosts pass `0` for empty buffers.

### 6. Crash, Panic, and DoS Resistance in `dropkick-core`

| Vector | Protection / Limit |
|---|---|
| Circular `#import` / `.import source` | Cycle detection (`import_stack`) + max depth **64** |
| Deeply nested blocks, parentheses, prefix operators, or `else if` chains | Max parser nesting depth **256**; the stack grows on demand on native targets |
| Long operator chains `1+1+1+...` | Max expression height **1,000** |
| Deeply nested `#if` conditions | Max **256** nested parentheses |
| Infinite `.function` / `.macro` / `.pseudocommand` recursion | Max call depth **256** |
| Infinite `.for` / `.while` loops | Max **1,000,000** iterations per loop and **50,000,000** loop iterations and calls per pass; immediate unwind on `.error` |
| Programs that never settle | Error after 20 passes, instead of output with wrong addresses |
| Import bombs (files that import each other several times) | Max **10,000** imported files and **16 MiB** of source |
| Runaway strings and collections | Strings max **16 MiB**; script values, labels, and loaded assets max about **512 MiB** in total |
| Endless label scopes | Max **500,000** scopes |
| Emitted code and data | Max **64 MiB** per pass |
| Cyclic or deeply nested lists | Bounded stringification and comparison; nested values are released without recursion |
| Invalid `String.asNumber(radix)` | Validates radix in `2..=36` instead of panicking |
| Runaway `.fill` / `List(n)` allocations | Capped at **4,194,304** items (`4M`) |
| Huge format padding (`toHexString(1, 999999999)`) | Pad width clamped to **256** |
| Image decompression bombs in `LoadPicture` | Dimensions inspected before full decode; capped at **16,777,216** pixels (e.g., 4096×4096) with checked coordinate math |
| Runaway PRG gap allocation | Contiguous PRG output capped at **16 MiB** |
| Parser error recovery | Guaranteed forward progress on every loop iteration (cannot infinite-loop on malformed syntax) |
