# Dropkick

Dropkick is a Commodore 64 cross-assembler for 6502 and 6510 programs. It understands KickAssembler syntax and builds PRGs and disk images without Java. The command-line tools, VS Code extension and WebAssembly module share the same assembler written in Rust.

**[Install the VS Code extension](https://github.com/p-a/dropkick-vscode#install-in-vs-code)** · **[Install the command-line tools](#install-the-command-line-tools)** · [![Release v0.1.0](https://img.shields.io/badge/release-v0.1.0-16734b)](https://github.com/p-a/dropkick/releases/tag/v0.1.0)

## Contents

1. [Quick start](#quick-start) — install Dropkick and assemble your first program
2. [Project setup](#project-setup) — [build profiles](#build-profiles) and [named targets](#named-targets)
3. [Examples](#examples) — C64 demos, plugins and a browser playground
4. [Documentation](#documentation) — CLI, language, KickAssembler compatibility and embedding
5. [Editor support](#editor-support) — language server and source analysis
6. [Development](#development) — [build from source](#build-from-source), [tests](#run-tests) and [workspace layout](#workspace-layout)
7. [Acknowledgments](#acknowledgments) and [license](#license)

## Quick start

If you use VS Code, [install the extension](https://github.com/p-a/dropkick-vscode#install-in-vs-code) and follow its first build example. It includes the assembler. For a terminal or a CI build, follow the steps below.

### Install the command-line tools

1. Download the v0.1.0 ZIP for [macOS on Apple silicon](https://github.com/p-a/dropkick/releases/download/v0.1.0/dropkick-darwin-arm64.zip), [macOS on Intel](https://github.com/p-a/dropkick/releases/download/v0.1.0/dropkick-darwin-x64.zip), [Windows x64](https://github.com/p-a/dropkick/releases/download/v0.1.0/dropkick-win32-x64.zip) or [Linux x64](https://github.com/p-a/dropkick/releases/download/v0.1.0/dropkick-linux-x64.zip).
2. Verify the archive against [SHA256SUMS](https://github.com/p-a/dropkick/releases/download/v0.1.0/SHA256SUMS). Extract both `dropkick` and `dropkick-lsp` into a directory on your `PATH`.
3. Open a new terminal and run `dropkick --version`. It should report version `0.1.0`.

### Assemble your first program

Save this routine as `main.asm`. It sets the C64 border to blue and returns to the caller.

```asm
* = $1000
lda #$06
sta $d020
rts
```

From the directory containing the file, run

```sh
dropkick main.asm -o main.prg
```

You should see an eight-byte `main.prg` with a load address of `$1000`. For a runnable demo, try the [raster bar example](#assemble-an-example).

### What you can build

- **[Disk images](docs/language.md#disk-images)** — package programs and data as D64 or G64 with 35–40 tracks, or as an 80-track D81.
- **[Plugins and crunchers](docs/plugins.md)** — use `.modify` with external tools, sandboxed WebAssembly plugins or JavaScript and Rust callbacks.
- **[Ultimate 64](libs/u64.lib)** — deploy with `--u64 <host>`, rebuild with `--watch` or use the [browser playground](examples/web/index.html).
- **[Embedded tools](docs/wasm-and-embedding.md)** — assemble in a browser, Node.js or a Rust application.

Read [Security and limits](docs/security.md) before enabling executable plugins. Dropkick blocks source-level shell execution by default, confines build outputs and limits resource use.

## Project setup

### Build profiles

Save an optional `dropkick.json` at the workspace root. Both the CLI and VS Code use the same Rust parser. Paths are relative to the project file. A profile inherits omitted values and replaces any lists it supplies.

```json
{
  "entry": "src/main.asm",
  "output": "build",
  "libDirs": ["lib"],
  "defaultProfile": "debug",
  "profiles": {
    "debug": { "defines": ["DEBUG"], "seed": 42 },
    "release": { "defines": [], "strictKickass": true }
  }
}
```

Run `dropkick` from the project directory, `dropkick --profile release`, or `dropkick --project demo/dropkick.json --profile debug`. Put project selectors before build options. Invoking `dropkick main.asm` keeps the existing single-file behavior. Keep plugins, credentials, deployment options and executable paths outside the project file.

The CLI requires an entry file when building a project. Supply `output` explicitly to match the editor's default `build` directory. Restart a CLI watch when changing project settings.

### Named targets

Add `"targets": {"intro": {"entry": "intro.asm", "output": "build/intro"}}` and optionally `"defaultTarget": "intro"` to the project. Run `dropkick --project dropkick.json --target intro --profile release` with the desired profile defined. The CLI and editor share the same validated settings. Target values override profile values, which override the project defaults. Lists replace earlier lists.

## Examples

| Example | Demonstrates |
|---|---|
| [examples/01_raster_bar.asm](examples/01_raster_bar.asm) | PAL double-IRQ cycle-exact stable rasterbars (3 shaded Merri-palette bars, badline-aware `.for` unrolling), smooth `$d016` hardware scroller, and `LoadSid()` ([raster_heroes.sid](examples/raster_heroes.sid)) |
| [examples/02_pseudocommands.asm](examples/02_pseudocommands.asm) | `.namespace`, `.function`, `.pseudocommand`, `CmdArgument`, and scoped label blocks |
| [examples/03_rle_crunch.asm](examples/03_rle_crunch.asm) | `.modify` with portable `.wasm` cruncher (`rle_cruncher.wasm`) + 6502 decruncher (`rle_decrunch.lib`) |
| [examples/04_sprites_picture.asm](examples/04_sprites_picture.asm) | `LoadPicture()` multicolor PNG sprite sheet conversion ([dropkick_sprite.png](examples/dropkick_sprite.png)) with squash-and-stretch bounce animation |
| [examples/05_segments_and_files.asm](examples/05_segments_and_files.asm) | `.segmentdef`, `.segment`, `.pseudopc` zero-page relocation, `.assert`, and multi-output `.file` builds |
| [examples/06_starfield_scripting.asm](examples/06_starfield_scripting.asm) | `.struct`, `List`, `Hashtable`, `.lohifill`, and `.assert` driving a 3-layer parallax starfield |
| [examples/07_cli_plugin.asm](examples/07_cli_plugin.asm) | External CLI stdin→stdout `.modify` plugin ([xor_pack.py](examples/scripts/xor_pack.py)) with 6502 inline-SMC decoder |
| [examples/08_ultimate64_hardware.asm](examples/08_ultimate64_hardware.asm) | Ultimate 64 hardware probe (UCI `$df1d` + REU DMA round-trip verification) using [libs/u64.lib](libs/u64.lib) |
| [examples/web/index.html](examples/web/index.html) | Standalone browser WebAssembly playground with JS callback `.modify` plugin and one-click **Run on U64** (run `./examples/web/serve.sh` via [serve.sh](examples/web/serve.sh)) |

## Documentation

| Guide | Contents |
|---|---|
| [Architecture](docs/architecture.md) | Assembly passes, state ownership, compatibility tests and extension points |
| [CLI Reference](docs/cli.md) | All command-line flags, output paths, `.sym`/`.vs` symbol files, and build workflows |
| [Improvements and strict mode](docs/compatibility.md) | Intentional extensions, portable alternatives and live 5.25 project comparisons |
| [Language & Compatibility](docs/language.md) | 6502/6510 ISA, directives, scoping, preprocessor, scripting stdlib, asset loaders, and KickAssembler compatibility notes |
| [Plugins & Crunchers](docs/plugins.md) | `.modify` blocks, wrapping external CLI crunchers, writing `.wasm` plugins (ABI v1), and the bundled RLE cruncher + 6502 decruncher |
| [WebAssembly & Embedding](docs/wasm-and-embedding.md) | Using `dropkick_wasm.wasm` from browsers/Node.js (`dropkick.mjs`), low-level WASM ABI, and embedding `dropkick-core` in Rust |
| [Security & Limits](docs/security.md) | Threat model, `--allow-exec-plugins`, output path confinement, `wasmi` sandboxing, and resource limits |

## Editor support

For VS Code, use the [extension installation guide](https://github.com/p-a/dropkick-vscode#install-in-vs-code). In other editors, configure the bundled `dropkick-lsp` executable to run over stdio. To build it from source, run `cargo build --locked --release -p dropkick-lsp`. The server supports full document sync, syntax diagnostics, outline, hover, definitions, references, completion, signature help, semantic tokens, rename, quick fixes, inlay hints, document formatting and range formatting. It reads literal source imports relative to the document and workspace roots. Instruction details and inlay hints can assemble indexed source in memory with a no-op plugin host. The server does not launch external plugins or write build products.

### Source analysis

The `dropkick-analysis` crate indexes original source with the core lexer and recovers declarations from tokens when the parser rejects a statement. Updates reparse the changed document. Imported documents retain their indexes. Results describe source locations before expansion, so conditional branches and computed imports can differ from an assembled program. Use a build for final addresses and compatibility diagnostics.

The extension and standalone server share editor queries in `dropkick-analysis` and use the assembler’s CPU, directive, parameter and built-in metadata. Run `cargo test --locked -p dropkick-analysis --test performance -- --nocapture` for the large-project regression test.

The same index is available through `DropkickWasm.analysis`. Use one instance per project and supply filenames in lookup order.

```js
const files = ["main.asm", "lib.asm"];
dk.analysis({ op: "update", file: files[0], text: "jsr init" });
dk.analysis({ op: "update", file: files[1], text: "init: rts" });
const target = dk.analysis({ op: "at", files, file: files[0], line: 0, column: 5 });
if (target) {
  const locations = dk.analysis({ op: "references", files, ...target, include: true });
  console.log(locations);
}
dk.analysis({ op: "remove", file: files[1] });
```

Editor positions use zero-based lines and UTF-16 columns. Query targets again after updating a document because symbol indexes can change.

## Development

### Build from source

Run these commands from a checkout with Rust and Cargo installed. The WebAssembly build is optional for CLI users. Rust calls the standalone WebAssembly target `wasm32-unknown-unknown`. It produces `dropkick_wasm.wasm` without assuming a particular operating system.

```sh
# Native CLI binary -> target/release/dropkick
cargo build --release -p dropkick-cli

# WebAssembly module + sample WASM cruncher plugin
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown -p dropkick-wasm -p rle-cruncher
```

### Assemble an example

```sh
# Assemble a raster IRQ demo
./target/release/dropkick examples/01_raster_bar.asm -o raster.prg -showmem

# Assemble with the portable WASM RLE cruncher plugin + 6502 decruncher
./target/release/dropkick examples/03_rle_crunch.asm \
  -plugin target/wasm32-unknown-unknown/release/rle_cruncher.wasm \
  -o screen.prg -showmem
```

### Run tests

```sh
cargo test
cargo build --release --target wasm32-unknown-unknown -p dropkick-wasm -p rle-cruncher
node crates/dropkick-wasm/js/test_wasm.mjs
```

### Workspace layout

| Path | Description |
|---|---|
| `crates/dropkick-core` | Platform-agnostic assembler library (`FileProvider`, `PluginHost`, lexer, preprocessor, parser, multi-pass evaluator, 6502/6510 encoder, `LoadSid`, `LoadBinary`, `LoadPicture`, PRG/BIN/SYM/VS outputs) |
| `crates/dropkick-cli` | Native `dropkick` CLI with external process plugins and an embedded `wasmi` runtime |
| `crates/dropkick-wasm` | `cdylib` WebAssembly target (`dropkick_wasm.wasm`) and zero-dependency ESM wrapper (`js/dropkick.mjs`) |
| `plugins/rle-cruncher` | Sample 28 KB `.wasm` RLE cruncher plugin (`RleCrunch`) paired with a ~52-byte 6502 decruncher (`rle_decrunch.lib`) |
| `libs/` | Reusable C64 include libraries, including [u64.lib](libs/u64.lib) (Ultimate 64 Turbo, REU DMA, Dual SID, and UCI helpers) |
| `examples/` | Original C64 and browser examples (see [examples](#examples)) |
| `docs/` | Detailed user, plugin, embedding, and security documentation |

### Development checks

Run `cargo fmt --all --check` and `cargo clippy --locked --workspace --all-targets -- -D warnings` before submitting changes. The Rust suite compares output with recorded KickAssembler 5.25 results. To verify those fixtures against a local copy, run `python3 scripts/check_kickassembler.py /path/to/KickAss.jar` with Java installed. The jar is optional and stays outside the repository.

Run `python3 scripts/check_encodings.py /path/to/KickAss.jar` to verify every UTF-16 code unit across five encodings. See the [project comparisons](docs/compatibility.md#verify-a-release) for D64, graphics, debugger and external project checks.

Run `python3 scripts/check_generated.py /path/to/KickAss.jar` to regenerate the instruction, expression, branch, segment and scripting cases in memory, compare them with the recorded results and test Dropkick. Each failure identifies a standalone input. After editing the generators, use `--record` and review the fixture diff. The generated suite checks six instruction extensions separately. The recorded corpus also checks operator extensions against both their Dropkick bytes and the expected 5.25 rejection. KickAssembler treats an explicit accumulator `a` as a symbol and rejects `kil` and `jam`.

Run `cargo bench -p dropkick-core --bench assembly` to measure the in-memory segments and starfield examples on your machine.

### Editor integration

With listing capture enabled, the assembly snapshot includes emitted symbol definitions and their source positions. An imported file starts in global scope even when the import occurs in a namespace. Use the emitted definitions for generated labels and the source index for incomplete programs.

For an isolated test run, enable listing capture and call `collectTests(true)` on a fresh Dropkick WASM instance before assembling. Read `lastSnapshot().checks` for executed assertions with file, zero-based line, name, pass status and message. This mode reports assertion failures as test results. Other assembly errors still fail assembly. Use a separate instance for normal builds. Normal CLI and WASM builds retain their original assertion behavior, including strict mode.

Editor analysis protocol v5 shares branch counts, timing statistics and baseline comparisons between editor and test tools. Update the native language server and the extension together when changing protocol versions.

The editor analysis protocol supports CPU reference queries and reuses an execution graph for successive selections. A session installs the instruction table and ranges once. Subsequent requests send instruction indices and boundaries. A cache miss requires reinstalling the snapshot. Legacy single requests remain valid.

### Execution analysis

The dropkick-execution crate shares instruction timing, processor facts, control flow, optimization candidates, trace aggregation and a bounded flat-RAM routine runner across native analysis and WASM. The editor uses these for selection timing, tests and profiling. They are separate from assembly passes and do not modify emitted bytes. The headless runner supports routine tests with legal NMOS instructions. Use VICE for decimal arithmetic, interrupts, ROM and peripheral behavior.

Use `dropkick --version` and `dropkick-lsp --version` to check the tool and analysis protocol versions. The matching WASM analysis request is `{"op":"version"}`.

### Portable analysis

`dropkick --analyze` reads one JSON request from standard input (up to 32 MiB) and prints a JSON response. The bundled editor runtime uses the same analysis protocol. For example, to check a C64 banking configuration:

```sh
echo '{"op":"execution","input":{"studio":"banking","version":1,"ddr":47,"port":55,"cia":3,"pointer":20}}' | dropkick --analyze
```

The version 1 Studio operations are `banking`, `impact`, `frames`, `compare`, `gaps` and `check`. See `crates/dropkick-execution/src/studio.rs` for the input structures. Analysis does not change assembly or PRG output.

### Binary distribution

Version tags such as v1.2.3 run the release workflow for Linux x64, Windows x64 and macOS on Intel and Apple silicon. Verify the platform ZIP against SHA256SUMS and extract both binaries to a directory on PATH. Use `dropkick --capabilities` to check the engine fingerprint. To roll back, restore both binaries from a previous verified archive.

## Acknowledgments

Dropkick targets the assembly and scripting syntax popularized by [KickAssembler](https://theweb.dk/KickAssembler/) by Mads Nielsen, which has been a cornerstone of Commodore 64 development for two decades. Dropkick is an independent, unofficial implementation written from scratch in Rust and is not affiliated with or endorsed by KickAssembler or Mads Nielsen.

## License

[MIT](LICENSE)
