# Plugins & Crunchers

Dropkick supports external data modifiers (such as C64 crunchers, asset packers, or custom encoders) through KickAssembler's `.modify` directive:

```asm
crunched_level:
    .modify MyCruncher("-c") {
        .import binary "level1.bin"
    }
next_label:     // automatically converges to crunched_level + crunched_size
```

## Transform a source file

Place `.filemodify MyCruncher(7)` at the top of a file to pass the remaining source in that file to a registered modifier. Output begins at the PC of the directive ($2000 before an explicit PC). Imported files stop at their own file boundary. Default mode passes arguments through. KickAssembler 5.25 ignores them on `.filemodify`, as does strict mode. Use `.modify` with a brace block for portable arguments. Java plugins still require a port to a supported host.

## How `.modify` Works in Multi-Pass Assembly

1. Dropkick assembles the `{ ... }` body at the current PC into an isolated capture buffer (so labels and `*` inside the block resolve normally).
2. The captured bytes, start address, and evaluated modifier arguments are handed to the active `PluginHost`.
3. Output bytes are cached by `(name, start_addr, ordered blocks including source spans, typed arguments)` across passes — unchanged blocks are only crunched once, while blocks containing forward labels automatically re-crunch if their assembled bytes change.
4. Returned bytes are emitted at the block's start PC, advancing PC by the modified length so all subsequent labels converge accurately.

All three plugin backends below share this exact syntax and caching model.

---

## Backend 1: External CLI Crunchers (Native)

Wrap any existing native C64 cruncher that already has a 6502 decruncher (Exomizer, Dali/ZX0, Salvador, LZSA, ByteBoozer, TSCrunch, or a Python/shell script) with zero wrapper code.

### Registering on the CLI (recommended)

```sh
# Temp-file mode (triggered when {in} or {out} appears in the command)
dropkick demo.asm -plugin 'Exo=exomizer raw -c -o {out} {in}'
dropkick demo.asm -plugin 'Dali=dali -o {out} {in}'
dropkick demo.asm -plugin 'Lzsa=lzsa -r -f2 {in} {out}'

# Stdin -> stdout pipe mode (when neither {in} nor {out} is present)
dropkick demo.asm -plugin 'Custom=python3 scripts/pack.py'
```

### Template Placeholders & Environment Variables

| Placeholder | Value |
|---|---|
| `{in}` | Shell-quoted path to temp file containing the block's raw input bytes |
| `{out}` | Shell-quoted path where the command must write the output bytes |
| `{addr}` | Block start address as 4-digit lowercase hex (e.g., `2000`) |
| `{addr_dec}` | Block start address as decimal |
| `{arg0}`, `{arg1}`, ... | Shell-quoted individual arguments from `.modify Name(a0, a1)` |
| `{args}` | All `.modify` arguments, shell-quoted and space-joined |

Values are inserted as plain text: a placeholder or shell syntax inside an argument is not expanded. Because they bring their own quotes, all placeholders except `{addr}` and `{addr_dec}` must be outside quotes in the command. Using `{argN}` when `.modify` has fewer arguments is an error.

In pipe mode (no `{in}`/`{out}`), `.modify` arguments are automatically appended to the command unless `{argN}` or `{args}` was already substituted. Both modes also set environment variables `DROPKICK_ADDR`, `DROPKICK_MODIFIER`, and `DROPKICK_ARGS` (newline-delimited).

### Declaring in `.asm` Source

```asm
.plugin exec Exo "exomizer raw -c -o {out} {in}"
```

For security, source-level `.plugin exec` is **refused by default**; pass `--allow-exec-plugins` on the CLI to opt in.

---

## Backend 2: Portable `.wasm` Plugins (Native + Browser/Node)

A `.wasm` plugin runs identically on native `dropkick` (via the embedded `wasmi` interpreter with fuel/memory sandboxing) and inside browsers or Node.js (via `WebAssembly.Module` in `dropkick.mjs`).

### Using a `.wasm` Plugin

In `.asm`:
```asm
.plugin "rle_cruncher.wasm"          // uses plugin's exported default name
.plugin MyRle "rle_cruncher.wasm"    // or bind under an explicit name
```

Or on the CLI:
```sh
dropkick demo.asm -plugin path/to/rle_cruncher.wasm
dropkick demo.asm -plugin MyRle=path/to/rle_cruncher.wasm
```

### Dropkick WASM Plugin ABI v1

A `.wasm` modifier plugin must have **no required host imports** and export the following symbols:

| Export | Signature | Required | Purpose |
|---|---|---|---|
| `memory` | `WebAssembly.Memory` | Yes | Plugin linear memory |
| `dk_plugin_alloc` | `(len: u32) -> u32` | Yes | Allocate `len` bytes in plugin memory |
| `dk_plugin_modify` | `(in_ptr: u32, in_len: u32, args_ptr: u32, args_len: u32, start_addr: u32) -> i32` | Yes | Transform input bytes. `args` is UTF-8 newline-delimited (`\n`). Return `0` on success, non-zero on error. |
| `dk_plugin_out_ptr` | `() -> u32` | Yes | Pointer to modified output buffer after `dk_plugin_modify` returns `0` |
| `dk_plugin_out_len` | `() -> u32` | Yes | Byte length of modified output buffer |
| `dk_plugin_name_ptr` | `() -> u32` | Optional | Default modifier name when loaded without an explicit alias |
| `dk_plugin_name_len` | `() -> u32` | Optional | Byte length of default modifier name |
| `dk_plugin_err_ptr` | `() -> u32` | Optional | UTF-8 error message pointer when `dk_plugin_modify` returns non-zero |
| `dk_plugin_err_len` | `() -> u32` | Optional | Byte length of error message |
| `dk_plugin_free` | `(ptr: u32, len: u32)` | Optional | Free buffer allocated by `dk_plugin_alloc` |

ABI v1 cannot distinguish a single empty string from no arguments or an embedded newline from an argument separator. Both native and JS hosts report an error for these inputs. JS callbacks registered with `registerModifier` support both cases.

### Bundled Sample: `plugins/rle-cruncher` + 6502 Decruncher

`plugins/rle-cruncher` is a complete 28 KB reference `.wasm` cruncher paired with a ~52-byte 6502 C64 decruncher (`plugins/rle-cruncher/rle_decrunch.lib`).

- **Stream format:**
  - `$00` — end of stream
  - `$01..=$7F` — copy next `N` literal bytes
  - `$82..=$FF` — repeat next single byte `(N & $7F)` times (`2..=127`)
  - Optional argument `"header"` prepends the 2-byte little-endian uncompressed length.
- **C64 usage** (see [examples/03_rle_crunch.asm](../examples/03_rle_crunch.asm)):
  ```asm
  #import "../plugins/rle-cruncher/rle_decrunch.lib"
  .plugin "rle_cruncher.wasm"

  * = $1000
  start:
      RleDecrunch(crunchedScreen, $0400, $fb)   // uses ZP $fb..$fe
      jmp *
      EmitRleDecruncher($fb)

  crunchedScreen:
      .modify RleCrunch() {
          .fill 1000, ' '
      }
  ```

### Writing Your Own Rust `.wasm` Plugin

1. Create a `cdylib` crate (`crate-type = ["cdylib"]`).
2. Export `dk_plugin_alloc`, `dk_plugin_modify`, `dk_plugin_out_ptr`, `dk_plugin_out_len` (and optionally `dk_plugin_name_*`, `dk_plugin_err_*`) — see [plugins/rle-cruncher/src/lib.rs](../plugins/rle-cruncher/src/lib.rs) as a template.
3. Build with:
   ```sh
   cargo build --release --target wasm32-unknown-unknown
   ```

---

## Backend 3: JS & Rust Host Callbacks

- **JavaScript (browser / Node.js):** Register functions directly on `DropkickWasm`:
  ```js
  dk.registerModifier("XorMask", (bytes, args, startAddr) => {
    const key = Number(args[0] ?? 0) & 0xff;
    return bytes.map((b) => b ^ key);
  });
  ```
- **Rust (`dropkick-core`):** Use `CallbackPluginHost` or implement `PluginHost` directly (see [WebAssembly & Embedding](wasm-and-embedding.md)).

Both native and JavaScript hosts interpret binary plugins with the same fuel, memory and output limits. The module size limit is 16 MiB. JavaScript callbacks installed by the embedding application are trusted host code. Native executable plugins have a 30-second deadline, configurable with DROPKICK_PLUGIN_TIMEOUT_MS. They inherit the environment except U64_PASSWORD. Only enable trusted executables.
