# Portability and improvements over KickAssembler 5.25

Use `dropkick main.asm --strict-kickass` when you share a project with people who build it with KickAssembler 5.25. For the Rust API set `AssembleOptions.strict_kickass` to `true`. In JavaScript call `dk.setStrictKickass()` before assembling. Use `dk.setStrictKickass(false)` to turn it off. Clearing options restores the default.

Strict mode checks known differences. Keep a reference build in CI if you need guaranteed identical output. The reference for the examples below is the 5.25 jar. A few examples in its manual behave differently when assembled.

## Where Dropkick helps

### Catch mistakes while preserving emitted bytes

For `lda ($1234),y`, both assemblers emit `B1 34`. The 6502 has only an eight-bit pointer operand here. Dropkick emits a nonfatal `PointerTruncated` diagnostic with a source location. Use `lda (<ptr),y` to make intentional truncation explicit. Strict mode keeps the warning.

Dropkick also exposes structured diagnostics and source line mappings for tools. The CLI checks output paths and refuses to overwrite inputs. This includes files created from assembly scripts. A script writes into the assembly result and the host decides where those bytes go. The same code works in a browser without filesystem access.

### Use a label before its declaration

This program emits two zero bytes with default settings. KickAssembler 5.25 requires the count on the first pass.

```asm
*=$1000
.fill count, 0
.label count=2
```

Dropkick repeats assembly until addresses settle. If a change to the count would move the very label that determines it, the build can fail to converge. Strict mode enforces first-pass conditions for `.if`, `.for` and `.while` and first-pass counts for fills. For portable code move the definition above the use. Strict mode requires a constant to be declared before use. Its value can still refer to a later label. Labels declared inside `.zp` can select zero page even on a forward reference.

### Stop on failed assertions

By default, failed `.assert` and `.asserterror` checks are errors. Strict mode follows 5.25 by reporting failed checks, issuing `AssertionFailed` warnings and still writing output. Use `.error` or `.errorif` for a fatal check in either mode. Strict mode evaluates assertion blocks at $2000 and reports `.printnow` during resolution. Exact repetition counts can depend on how many passes resolve forward references.

### Sort mixed lists

Strict mode preserves the relative order of nonnumeric list elements when sorting. Default mode orders them by their text. Both modes sort ordinary numeric elements numerically.

### Script function scope

Strict mode rejects `.fill`, `.fillword`, `.lohifill` and `.align` inside functions, even in unused branches. For portable code, return the computed value and emit bytes at the call site.

Default mode permits functions inside functions and calls like `N.f(1)`. In strict mode define the function in its namespace and call it from that scope, or export it using `.function @f(x)` with a root-qualified name.

### Resolve mutable data across passes

Strict mode rejects a forward reference combined with a read from an unlocked list or hashtable in one output statement. Use `.var data=List().add(3).lock()` before `.word later,data.get(0)`, export the list with `.define` or store the element in a scalar first. Separate statements can resolve independently. A list constructed from a forward reference can still supply an operand.

### Write shorter scripts

| Dropkick default | Portable 5.25 spelling or behavior |
|---|---|
| `.if (count)` with numeric count | `.if (count != 0)` |
| `x <<= 1`, `x &= 15`, `++x` | `x = x << 1`, `x = x & 15`, `x++` as a standalone update |
| `7 % 4` | `mod(7,4)` for integers. The function truncates operands before computing the remainder. |
| `name.substring(2)` | `name.substring(2,name.size())` |
| `name.length()`, `table.size()` | `name.size()`, `table.keys().size()` |
| `LoadFile("tiles.bin")` | `LoadBinary("tiles.bin")`. The alias reads binary data through the file provider. |
| `report.writeln()` | `report.writeln("")`. The 5.25 manual lists the no-argument form but the jar rejects it. |
| `asl a` with no symbol named `a` | `asl`. An actual label named `a` still denotes a memory operand. |
| `Draw (1,2)` as a macro | `Draw(1,2)`. A space can select a pseudocommand. |

Strict mode also checks directive and parameter case, rejects unary plus, prefix decrement, the remaining bitwise and remainder assignment extensions, `kil`, `jam`, nonnumeric command arguments, list `contains` and extra string methods such as `trim`, `replace` and `split`. Use the canonical spelling and one statement per line for portable sources.

Strict mode also checks the case of encoding names and rejects exponent literals, dotted `.else` and bare `else if`. Use `100` for `1e2` and `else .if (condition)` for a chained branch. To give a watchpoint a condition without an end address, use `.watch $d020,,"x"`.

### Keep builds reproducible

`random()` and `List.shuffle()` use a deterministic stream that restarts on every pass, including in WebAssembly. A clean rebuild gives the same output. Exact draws and permutations can differ from 5.25. For reproducible draws matching a seeded 5.25 build, use `dropkick --seed 42 main.asm`, `AssembleOptions.seed = Some(42)` or `dk.setSeed(42)`. Explicit seeds select the Java-compatible 48-bit generator shared by both operations. The option takes a signed 64-bit decimal integer. In JavaScript use a BigInt for large values. `clearOptions()` restores the original stream. Dropkick does not accept a source-level seed setter.

### Keep exported data stable

`.define` exports the named values from a local scope. Both assemblers lock exported lists, including lists reachable through maps and structs. Dropkick visits shared containers once and terminates on cycles. By default Dropkick also locks exported hash tables. Strict mode follows the 5.25 behavior and allows table mutations.

### Package a disk

[Disk images](language.md#disk-images) support explicit track counts from 35 to 40 for D64 and G64, plus 80-track D81 output. These extensions require default mode. Strict mode retains 5.25’s 35-track Commodore and 40-track SpeedDOS and DolphinDOS options.

### Inspect a build

By default named segments without a file declaration contribute to a fallback PRG. Declare `.file`, `outPrg` or `outBin` explicitly when shipping a project. Strict mode disables the fallback. Default symbol output includes local labels of named macro and pseudocommand calls for debugging. Strict mode keeps the scope but hides its locals in the symbol tree.

## Boundaries

- Native and WebAssembly builds use the same portable math routines. Regression cases cover inverse trigonometry, rounding, signed zero, NaN and table generation. A different JVM can still round the last bit differently.
- The reference CPU selections are `_6502`, `_6502NoIllegals`, `_65c02` and `dtv`. The 5.25 jar rejects `.cpu _45gs02`. Dropkick enables it outside strict mode. The extension tests check 331 instruction forms against the [MEGA65 instruction tables](https://github.com/MEGA65/mega65-user-guide/tree/master/instruction_sets).
- Strict mode treats backslashes literally inside double quotes, accepts one expression per `.text` and checks duplicate segment parameters. Default mode supports escape sequences and multiple text arguments.
- String indexing uses UTF-16 code units. Character arithmetic uses the code at creation time. Text emission encodes the character at the point of use. Host strings use UTF-8, so an isolated surrogate cannot be represented directly in host text.
- The built-in segment modifier `BasicUpstart` needs `_start`. The 5.25 jar rejects the manual's `marg1` example for this modifier. Other modifiers use the Dropkick plugin host. Java plugins and other gaps are listed in the [language reference](language.md#6-known-differences-from-kickassembler).

## External assembly corpus

The [manifest](../scripts/corpus.json) pins 124 inputs from 50 repositories, including 57 progressive [C64 programming exercises](https://github.com/keremaktug/c64programming), [MemView](https://github.com/wardog1uk/MemView), two [hexviz](https://github.com/radi0sus/hexviz) programs and two [3D cube](https://github.com/rohingosling/3d-cube-commodore) builds. The expanded set includes a reset hook with a relocated payload, multi-file cartridge and interrupt examples, a disk formatter, machine code monitor, PETSCII editor, bitmap routines and Advent of Code solutions. One cube source has an undefined symbol at its pinned revision. The test requires both assemblers to reject it with the same symbol and source position. The number of programs measures coverage of those inputs, not the percentage of C64 projects supported.

Review external inputs before running them. The optional fetch downloads only the named assembly and text files, verifies SHA-256 digests and caches them under `target/compat-sources`. No third-party code is committed. Build the CLI first.

```sh
python3 -B scripts/check_corpus.py /path/to/KickAss.jar --fetch --report baseline.json
python3 -B scripts/check_corpus.py /path/to/KickAss.jar --baseline baseline.json --report current.json --save-failures /tmp/dropkick-repros
```

Later runs use the verified cache offline. The baseline check flags removed or newly failing inputs. For mismatches on accepted programs the runner tries to remove source lines while retaining the same comparison categories. Keep reduced third-party sources private unless you have permission to redistribute them. For repository regression tests, write a small independent example of the observed behavior.

### VICE execution checks

After populating the cache, run `python3 -B scripts/check_execution.py /path/to/KickAss.jar --vice /path/to/x64sc`. Supply `--rom-dir /path/to/vice/data` if needed. The runner executes both builds of 16 programs separately. Each boot uses the default C64 KERNAL breakpoint at $e5cd, a fixed emulator seed, a reset jiffy clock and a three-million-cycle limit. A manifest entry specifies a start address, stop address and optional breakpoint hit count. For example, several raster handlers run to the fifth hit so the test exercises multiple frames.

At the selected hit, the runner compares zero page ($02–$ff), screen RAM, the low four bits of each color RAM cell and optionally 8,000 bitmap bytes. These snapshots detect differences in state at the checkpoint. They do not measure cycle timing or compare every intervening frame.

## Verify a release

Use a trusted local 5.25 distribution and build the CLI first.

```sh
cargo build --locked -p dropkick-cli
cargo test --locked --workspace
python3 scripts/check_kickassembler.py /path/to/KickAss.jar
python3 scripts/check_encodings.py /path/to/KickAss.jar
python3 scripts/check_generated.py /path/to/KickAss.jar
python3 -B scripts/check_cpus.py /path/to/KickAss.jar
python3 -B scripts/check_cli.py /path/to/KickAss.jar
python3 -B scripts/check_randomized.py /path/to/KickAss.jar
python3 scripts/check_disk_images.py /path/to/c1541
python3 -B scripts/check_projects.py /path/to/KickAss.jar --examples /path/to/Examples
```

The recorded suite checks reference output files or the first 5.25 error. Rust checks Dropkick's diagnostic codes and emitted bytes in both modes. Cases marked as extensions require a 5.25 rejection, successful default output and a strict rejection.

The CPU matrix checks 6,520 combinations across the four reference CPUs. It records emitted bytes or rejection for each instruction, including forced modes, pseudocommand arguments, branch boundaries and forward references. Run `check_cpus.py` with `--record` only to refresh the fixture, then review the diff. Rust runs the recorded cases without Java.

The project runner uses fresh temporary directories. It checks generated files byte for byte, compares scoped symbol declarations independent of order and compares nonempty memory ranges including virtual status. It ignores presentation differences such as block titles and empty ranges. Seventeen local projects exercise imports, raster code, picture palettes, script files, 35- and 40-track D64 images and debugger XML. For XML the runner normalizes the temporary project path and resolves variable source indices to filenames. Pass `--project /path/to/trusted/project src/main.asm` to include a local build. The runner copies the project tree for each assembler and reports reference failures, rejected valid sources, missing files, unexpected files, byte differences and metadata differences separately. The runner also checks the bundled pseudocommand, sprite, segment and starfield examples. The optional distribution examples are 02–05, 07–08 and 10–11. The jar and examples stay outside the repository.

The randomized runner batches 2,048 mixed programs and 2,048 expression trees in groups of 32 namespaces. Trees combine nested macro and function calls, list mutation, loops and branches. Separate builds check binary imports with multiple output segments, invalid programs, full disks, disk layouts and debugger output. Two further groups generate forward-reference chains, zero-page declarations, mutable macros, conditionals, relocated segments and circular definitions. Successful builds compare the order of marked `.printnow` and `.print` messages. Invalid programs compare error categories and verify that no output was written. Reproduce a batch with `--start 64 --count 32 --extras 0`. Use `--start 4 --count 0 --extras 1` for all extra groups at seed 4. Pass `--save-failures /tmp/dropkick-cases` to save reproductions with their input assets. The runner removes chunks and individual lines while preserving the comparison categories. Reference failures retain the original input. The VICE check extracts every file from 13 images with `c1541` and checks the contents including the load address.

Use `--start 24 --seeds 100` on the project runner for more arithmetic and scripting cases. Each seed is independent. A mismatch prints its seed and a reduced source that retains the same failing comparison categories. Reproduce one with `--start 37 --seeds 1`. Record confirmed edge cases in the regression corpus before changing the implementation.

### Confirmed 5.25 edge cases

The 40-track layouts retain KickAssembler's track-36 allocation offsets of $B0 for SpeedDOS and $C4 for DolphinDOS. Check extended image support before writing with another disk utility. Forward zero-page expressions keep the same truncated operand as 5.25, with a warning when the value exceeds one byte. A plain-string escape interpreted in extended mode also produces a warning. Use strict mode for literal backslashes in 5.25 sources.
