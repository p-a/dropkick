# CLI Reference

```sh
dropkick <input.asm> [options]
dropkick --u64 <host> --u64-reset | --u64-sid <file.sid>
```

Exit code is `0` on success and `1` on assembly, I/O, plugin, or security errors. Unknown options, options without their value, and combinations where an option would have no effect are errors. `.print` / `.printnow` lines go to `stdout`; diagnostics and CLI errors go to `stderr`.

## Configuration files

Dropkick reads `KickAss.cfg` beside the executable first. By default, command-line options override explicit `-cfgfile` settings. In strict mode explicit configuration files take precedence, as in 5.25. Paths to these files are relative to the input source.

In strict mode a relative `-odir` starts at the input directory and a relative `-symbolfiledir` starts at the output directory. Default mode resolves both from the working directory. An explicit `-o` resolves from the working directory in both modes. The debugger file follows the output name, so `-o build/demo.prg -debugdump` produces `build/demo.dbg`. Options can share a line. Double-quote values containing spaces. Use # or // to start a comment at a token boundary.

Build settings also accept `-noeval`, `-nooutput`, `-mbfiles`, `-log`, `-warningsoff`, `-pseudoc3x`, `-fillbyte` and `-maxaddr`. File replacement accepts two paths with `-replacefile` on the command line or in configuration.

Configuration accepts `-define`, `-libdir`, `-odir`, `-o`, `-symbolfiledir`, `-symbolfile`, `-vicesymbols`, `-debugdump`, `-showmem`, `-binfile`, `-dtv`, `-excludeillegal`, `--strict-kickass` and `:name=value`. Plugin execution and hardware deployment require explicit command-line options.

## Options

| Flag | Argument | Description |
|---|---|---|
| `--seed` | integer | Use a Java-compatible random sequence for random() and list shuffling. Accepts signed 64-bit decimal seeds. |
| `-noeval` | — | Preprocess, parse and validate identifiers, directional labels and function and macro argument counts in lexical scope without executing code or loading binary assets. Member lookup and addressing modes are checked during evaluation. |
| `-nooutput` | — | Evaluate and report errors without writing assembly files. |
| `-mbfiles` | — | Write one PRG or BIN per default-segment block name, merging repeated names. Only lowercase .bin and .prg suffixes follow the block name. Split outputs have no default debugger dump. |
| `-log` | `<file>` | Record script messages, diagnostics and requested memory maps. The log uses Dropkick formatting. |
| `-warningsoff` | — | Hide warning diagnostics. |
| `-pseudoc3x` | — | Accept semicolons between pseudocommand arguments. |
| `-replacefile` | `<from> <to>` | Substitute an input file. Paths are relative to the working directory. Repeat for multiple substitutions. |
| `-fillbyte`, `-maxaddr` | `<value>` | Accepted legacy settings. As observed with 5.25, default output gaps stay zero and these options do not impose an address limit. |
| `-cfgfile` | `<path>` | Load an additional build configuration. |
| `-debugdump` | — | Write C64 Debugger XML (`.dbg`) for PRG outputs. |
| `-dtv` | — | Start in DTV mode. |
| `-excludeillegal` | — | Start with legal 6502 instructions only. |
| `-o` | `<file>` | Explicit output path for the default PRG/BIN file. |
| `-odir` | `<dir>` | Base output directory for default PRG/BIN, `.sym`, and `.file` outputs. Defaults to the input file's directory (or `.`). |
| `-binfile` | — | Emit raw binary without the 2-byte little-endian C64 load address header (default extension `.bin`). |
| `-symbolfile` | — | Write a KickAssembler-compatible hierarchical `.sym` symbol file (`<base_dir>/<stem>.sym`). |
| `-symbolfiledir` | `<dir>` | Write `<dir>/<stem>.sym` (creates `<dir>` if missing) and implies `-symbolfile`. |
| `-vicesymbols` | — | Write a VICE monitor label file (`<stem>.vs`) alongside the output file. |
| `-showmem` | — | Print the memory map of emitted blocks (including virtual blocks) to `stdout`. |
| `--strict-kickass` | | Check [KickAssembler 5.25 portability](compatibility.md). |
| `:name=value` | | Set a string in `cmdLineVars`. Repeat for additional variables. |
| `-define` | `<NAME>` | Predefine a preprocessor symbol (equivalent to `#define NAME`). Repeatable. |
| `-libdir` | `<DIR>` | Add a search directory for `#import`, `.import`, `LoadSid`, `LoadBinary`, `LoadPicture`, and `.plugin`. Repeatable. |
| `-plugin` | `<SPEC>` | Register a modifier plugin (see below). Repeatable. |
| `--allow-exec-plugins` | — | Opt in to allowing `.plugin exec ...` declarations inside `.asm` source files (also accepts `-allow-exec-plugins`). See [Security & Limits](security.md). |
| `--watch` | — | Rebuild (and redeploy if `--u64` is set) when a file that the last build used changes: sources, imports, assets, and `.wasm` plugins, in any directory. Files that were looked for but missing are watched too. |
| `--u64` | `[host[:port]]` | Deploy assembled `.prg` directly to an Ultimate 64 / 1541U-II+ via REST `POST /v1/runners:run_prg`. Falls back to `$U64_HOST` if omitted. |
| `--u64-load` | — | Use `POST /v1/runners:load_prg` (DMA load without auto-running) instead of `run_prg`. |
| `--u64-dma` | — | Use the legacy Ultimate-II+ TCP port 64 DMA protocol (`$FF02` DMAJUMP / `$FF01` DMA) instead of HTTP REST. Cannot send a password. |
| `--u64-password` | `<pw>` | Send `X-Password` header for Ultimate 64 firmware 3.12+ password-protected REST APIs (also reads `$U64_PASSWORD`). |
| `--u64-reset` | — | Reset the Ultimate 64 (`PUT /v1/machine:reset`). Used without an `.asm` input file. |
| `--u64-sid` | `<file.sid>` | Upload and play a `.sid` file on the Ultimate 64 (`POST /v1/runners:sidplay`). Used without an `.asm` input file. |
| `-h`, `--help` | — | Print usage summary and exit `0`. |

## `-plugin` Specification Formats

- **`<file.wasm>`** — Load a portable WebAssembly plugin and register it under its exported `dk_plugin_name` (or file stem).
- **`<Name>=<file.wasm>`** — Load a `.wasm` plugin and register it explicitly as `Name`.
- **`<Name>=<command>`** — Register an external CLI command as modifier `Name`. Uses `{in}`/`{out}` temp-file mode when those placeholders appear in `<command>`, or stdin→stdout pipe mode otherwise. See [Plugins & Crunchers](plugins.md).

## File Resolution Rules

### Inputs (`#import`, `.import`, `LoadSid`, `LoadBinary`, `LoadPicture`, `.plugin`)

Relative paths are resolved in order:
1. Relative to the currently executing/imported file's directory
2. Relative to the entry `.asm` file's directory
3. Relative to the current working directory
4. Each `-libdir <DIR>` in the order passed on the command line

### Outputs

- **Default PRG/BIN:** Written to `-o <file>` if specified, otherwise `<base_dir>/<stem>.prg` (or `.bin` with `-binfile`). When `.file [...]` or `.segmentdef ... [outPrg/outBin]` directives are used and the `Default` segment is empty (and `-o` was not passed), no empty default `.prg` is written.
- **Extra `.file` / `outPrg` / `outBin` outputs:** Written relative to `base_dir` (`-odir` or input directory). Absolute paths, `..` traversal, and symbolic links that lead out of `base_dir` are rejected for security.
- **Never overwritten:** An output is refused, before anything is written, when its path is a file that the build read (also through a link). Two outputs with the same path are an error.
- **Symbol file (`.sym`):** Written to `<sym_dir>/<stem>.sym` when `-symbolfiledir` is passed, otherwise `<base_dir>/<stem>.sym`. Excludes `.const`, `.enum`, `.struct`, built-in constants, and anonymous scopes, so it can be `#import`ed directly by downstream parts of a multi-part demo.
- **VICE labels (`.vs`):** Written to `<out_dir>/<stem>.vs` (using `-o`'s parent directory if `-o` was specified). Unique names emit as `al C:xxxx .name`; colliding names across scopes are disambiguated as `.name__0`, `.name__1`, ... matching KickAssembler.

## Common Workflows

### Single-file C64 build with VICE debugging

```sh
dropkick main.asm -o build/main.prg -vicesymbols -showmem
x64sc -moncommands build/main.vs build/main.prg
```

### Multi-part demo sharing `.sym` files

```sh
# 1. Build resident framework and export symbols
dropkick framework.asm -o build/framework.prg -symbolfiledir build/syms

# 2. Build a part that `#import "framework.sym"`
dropkick part1.asm -libdir build/syms -define PAL -o build/part1.prg
```

### Crunching data inline with an external cruncher

```sh
dropkick demo.asm \
  -plugin 'Exo=exomizer raw -c -o {out} {in}' \
  -o build/demo.prg -showmem
```

### Live development on an Ultimate 64 / 1541 Ultimate-II+

`--u64` deploys the default program when it contains data. Otherwise it selects the first non-empty PRG output in assembly output order. Explicit `type`, `outPrg` and `outBin` settings take precedence over filename extensions. If there is no deployable PRG, the CLI reports an error before connecting.

```sh
# Assemble and immediately run on your Ultimate 64 over LAN
dropkick examples/01_raster_bar.asm --u64 192.168.1.64

# Watch source files and re-run on every save (with optional network password)
U64_HOST=192.168.1.64 U64_PASSWORD=secret dropkick main.asm --u64 --watch

# Play a SID file or reset the machine directly
dropkick --u64 192.168.1.64 --u64-sid examples/raster_heroes.sid
dropkick --u64 192.168.1.64 --u64-reset
```

## Projects and analysis

Use `dropkick --project demo/dropkick.json --profile release --target game` to select a named profile and target. Project output directories resolve relative to the project file. `--watch` reloads configuration when dependencies change. `dropkick --version` prints the engine and analysis version. `dropkick --analyze` accepts a JSON request on stdin and returns JSON. An analysis error exits nonzero.

The KickAssembler switches `-afo`, `-aom`, `-bytedump`, `-execute`, `-time` and `-debug` are unsupported. Use `-debugdump` for debug information.

Exec modifiers run as trusted shell commands. Dropkick removes `U64_PASSWORD` from their environment and defaults to a 30 second timeout. Set `DROPKICK_PLUGIN_TIMEOUT_MS` to change this (1–3600000 milliseconds). On Unix timeout terminates the child process group.

## Build reports and engine identity

Use `dropkick --target demo --build-report build/report.json` to record resolved assembly settings, SHA-256 input and artifact hashes, symbols, diagnostics, line tables, macro call chains, timing and memory snapshots. Reports include source text and printed output. Avoid printing secrets. Treat them as project data. The report goes through the same collision checks as other outputs. Assembly errors still return nonzero and include diagnostics. Argument and I/O errors can prevent report creation.

`--capabilities` returns product, analysis, execution and report versions, feature names and a SHA-256 fingerprint of engine sources and manifests. The `capabilities` analysis request exposes the same data in WASM and the language server. `--version` includes the engine fingerprint. Studio checks the schema and features before decoding reports. Older explicitly configured CLIs retain basic build support.

The report project includes the selected target and profile for project builds, after defaults. Standalone source builds use empty selection names. Editor and CLI build flags for strictness, seed, defines and library directories are emitted by the same Rust settings model. The analysis operation compilerArgs accepts resolved settings. Plugin and deployment options remain host responsibilities.
