# Language & KickAssembler Compatibility Reference

Dropkick is an independent KickAssembler-compatible 6502/6510 assembler and scripting engine written from scratch in Rust with multi-pass convergence.

## 1. 6502 / 6510 Instruction Set

### Official & Illegal Opcodes
- All 56 official 6502 mnemonics across every legal addressing mode (`Implied`, `Accumulator`, `Immediate`, `ZeroPage`, `ZeroPageX`, `ZeroPageY`, `Absolute`, `AbsoluteX`, `AbsoluteY`, `Indirect`, `IndirectX`, `IndirectY`, `Relative`).
- Standard 6510 illegal opcodes: `slo`, `rla`, `sre`, `rra`, `sax`, `lax`, `dcp`, `isc`/`isb`, `anc`, `alr`/`asr`, `arr`, `axs`/`sbx`, `las`, `ahx`/`sha`, `shx`, `shy`, `tas`/`shs`, `xaa`/`ane`, `kil`/`jam`, plus multi-byte illegal `nop` (`nop #imm` `$80`, `nop zp` `$04`, `nop zp,x` `$14`, `nop abs` `$0c`, `nop abs,x` `$1c`).
- Operands below `$100` use zero-page addressing when the instruction has it. As in KickAssembler, an operand that depends on a symbol defined later in the source uses absolute addressing; define zero-page labels first, or force it with `lda.zp`.

KickAssembler 5.25 rejects `sty $1234,x`, `stx $1234,y` and `lda ($1234,x)`. For `lda ($1234),y` it emits `B1 34`. Dropkick emits the same bytes and warns about the discarded high byte. Use `lda (<ptr),y` when you intend to use only the low byte.

Branches take a plain target and require a displacement of −128 to +127 bytes from the next instruction. Like KickAssembler, Dropkick rejects branches that require wrapping across the 16-bit address boundary.

### Forced Addressing Mode Suffixes
Append a dot suffix to any mnemonic to override automatic sizing:
- Zero page: `.z`, `.zp`, `.zpx`, `.zpy` (e.g., `lda.z $42`)
- Absolute: `.a`, `.abs`, `.absx`, `.absy` (e.g., `lda.abs zp_var`)
- Immediate: `.im`, `.imm`

Indexed suffixes select the register directly. For example, `lda.absx $42` emits `BD 42 00`. Explicit zero-page sizing keeps only the low byte.

### Inline Self-Modifying Code (SMC) Labels
Place a label immediately before an instruction's operand to bind it to `PC + 1` (the operand byte):
```asm
        lda ptr: #$80       // ptr == address of $80
        sta ptr             // patches the immediate byte
        jmp target: $0000   // target == low byte of jump destination
```
Prefix with `@` (`lda @ptr: #$80`) to place the inline label in the root scope.

### Built-in Opcode Constants
All official and illegal opcodes are pre-populated in root scope as numeric constants:
- Implied/accumulator: `NOP`, `RTS`, `RTI`, `PHA`, `PLA`, `SEI`, `CLI`, `ASL`, `LSR`, `ROL`, `ROR`, ...
- Addressing suffixes: `_IMM`, `_ZP`, `_ZPX`, `_ZPY`, `_ABS`, `_ABSX`, `_ABSY`, `_IND`, `_IZPX`, `_IZPY`, `_REL` (e.g., `LDA_IMM`, `JSR_ABS`, `BIT_ABS`, `BNE_REL`).

Built-in constants are omitted from `.sym` / `.vs` output unless explicitly shadowed by a user label.

## 2. Labels, Scopes, Multi-Labels, and Namespaces

| Syntax | Meaning |
|---|---|
| `label:` / `@label:` | Define label at current PC in current scope (or root scope with `@`). |
| `.label name = expr` | Assign label to an arbitrary expression. |
| `.label name = expr { ... }` | Assign label and open a named child scope (matches KickAss `.sym` files). |
| `name: { ... }` / `name:\n{ ... }` | Define `name` at PC and create a named child scope (`name.inner`). |
| `outer.inner.leaf` | Access labels/scopes at arbitrary nesting depth. |
| `first: :kernel(a)` / `first: kernel(a)` | Attach a named scope to a macro or pseudocommand invocation (`first.mix`, `first.restore`). |
| `!loop:` / `!:` | Define a multi-label. Reference backward with `!loop-` / `!--` and forward with `!loop+` / `!++`. Multi-labels cross `.for`/`.while`/`.if` control-flow blocks and walk enclosing scopes if not found locally. |
| `.namespace Ns { ... }` | Open or reopen a named namespace block. |
| `.filenamespace Ns` | Place the rest of the current file in namespace `Ns`. |
| `.macro @Foo(...)` / `.function @bar(...)` / `.pseudocommand @baz ...` | Export the symbol to root scope while preserving lexical access to its defining namespace. |

Defining a label, variable, or constant twice in the same scope is an error, also when a namespace is reopened. The same goes for two macros, pseudocommands, or structs with one name. Functions may share a name when they take a different number of arguments. Built-in names may be redefined.

## 3. Preprocessor

The preprocessor runs before lexing and parsing, normalizes `\r\n` and classic-Mac `\r` line endings, and preserves file boundaries for `.filenamespace` (each `#import` file starts in root scope, matching KickAssembler).

- `#define NAME` / `#undef NAME`
- `#if EXPR` / `#elif EXPR` / `#else` / `#endif` — supports `!`, `&&`, `||`, `==`, `!=`, `(...)`, `true`, `false`, and defined symbol names.
- `#import "path"` — import source file (detects circular imports up to depth 64).
- `#importonce` — ensure the current file is imported at most once.
- `#importif EXPR "path"` — conditional import.
- Legacy directives `.import source "path"` and `.importonce` are also supported in the preprocessor.

## 4. Directives Reference

### Memory, PC, and Segments
- `* = addr ["name"] [virtual]` / `.pc = addr ["name"] [virtual]` — set program counter and start a new memory block (`virtual` reserves labels without emitting bytes into output). Code starts at `$2000` when no address is given. Blocks that overlap are an error.
- `.zp { ... }` marks labels for zero-page sizing even before their declaration.
- `.memblock "name"` starts a named block at the current address.
- `.pseudopc addr { ... }` — assemble at logical `addr` while emitting sequentially at the physical PC.
- `.align boundary [, trail]` — pad to the next boundary with zero bytes. With a positive trail size, skip padding if that many bytes fit before the boundary. Inside `.pseudopc`, the logical address counts.
- `.segmentdef Name [parameters]` — define a named segment, before it is used:

  | Parameter | Meaning |
  |---|---|
  | `start=addr` | Start address (default `$2000`) |
  | `startAfter="Other"` | Start where segment `Other` ends |
  | `align=n` | Round the start address up to a multiple of `n` |
  | `min=addr`, `max=addr` | Error when the contents are outside these bounds |
  | `fill`, `fillByte=n` | Fill the output from `min` to `max` |
  | `segments="A,B"` | Include the contents of other segments |
  | `allowOverlap` | Later blocks replace earlier ones |
  | `virtual` | Leave the segment out of the output |
  | `outPrg="name"`, `outBin="name"` | Write the segment to a file |

  `hide` and `dest` are accepted without effect; other parameters are errors.
- `.segment Name [parameters] ["Block name"]` — switch active output to segment `Name` (preserves per-segment PC and blocks). With parameters, it also defines the segment.
- `modify="BasicUpstart", _start=$0900` on a segment or file adds a BASIC SYS stub at `$0801`. Custom modifiers receive `marg1` through `marg5` in order followed by underscore-prefixed argument values in declaration order.
- `.segmentout [segments="Code,Data"]` — embed the combined binary at the current PC without a load address. Labels in the source segments retain their original addresses. A segment may be defined later. Use `prgFiles` and `sidFiles` to include comma-separated inputs at their load addresses in segments, files and embedded outputs. Gaps are zero-filled unless bounded `fill` padding specifies another byte. With `allowOverlap`, later source segments win.
- `.file [name="out.prg", segments="Code,Data", type="prg"|"bin"]` — emit a combined PRG or raw binary file from listed segments. In strict mode an omitted or empty segment list contributes no blocks. Default mode includes all segments when both the segment list and imports are empty. Also accepts `min`, `max`, `fill`, `fillByte`, and `allowOverlap`.

### Data & Imports
- `.byte` (`.by`), `.word` (`.wo`), `.dword` (`.dw`), `.text` (`.te`) — emit little-endian integers or encoded strings.
- Within one data or fill directive, `*` stays at the logical address where the directive began. Use `*+i` to advance by one per fill iteration.
- `.fill 4,[i,i+1]` and `.fillword 4,[i,i+1]` emit four pairs. Each pair shares one index.
- `.fill count, expr` — emit `count` bytes with loop variable `i` (`0..count-1`).
- `.fillword count, expr` — emit `count` 16-bit little-endian words.
- `.lohifill count, expr` — emit `count` low bytes followed by `count` high bytes.
- `.encoding "name"` — switch string/character encoding:
  - `"screencode_mixed"` *(default)*
  - `"screencode_upper"`
  - `"petscii_mixed"`
  - `"petscii_upper"`
  - `"ascii"`
- `.import binary "file" [, start [, length]]` — emit raw bytes from a file.
- `.import c64 "file" [, start [, length]]` — skip the 2-byte PRG load header and emit payload bytes.
- `.import text "file" [, start [, length]]` — encode text file bytes using the active `.encoding`.

### Scripting & Control Flow
- `.const [@]name = expr` — immutable constant (excluded from `.sym`).
- `.var [@]name [= expr]` — mutable variable (reset each pass).
- `.eval expr` — evaluate an expression for side effects (assignments, `++`/`--`, list/hashtable/struct mutations).
- `.if (cond) stmt_or_block [else|.else stmt_or_block]` — supports `else`, `.else`, `else if`, `else .if`, and `.else .if`. Bodies get their own local scope, with or without braces.
- `.for (init; cond; step) stmt_or_block` — supports comma-separated `init` (`var i = 0, var j = 10`) and comma-separated `step` (`i++, j--`). Each iteration gets its own label scope.
- `.while (cond) stmt_or_block` — per-iteration label scope.
- `.function [@]name(p1, p2) { ... }` / `.return [expr]` — user functions (may be called before their definition).
- `.macro [@]name(p1, p2) { ... }` — macros, invoked as `Name(...)` or `:Name(...)` (may be called before definition). Write no space before `(`.
- `.pseudocommand [@]name [p1 [: p2 ...]] { ... }` — custom instructions receiving `CmdArgument` values. Prefix with `:` (e.g., `:nop #3`) to force a pseudocommand over a built-in 6502/6510 opcode. With a space before it, a parenthesis belongs to the first argument: `mov ($10),y:$2000`.
- `.struct Name { field1, field2, ... }` — define a struct constructor (`Name(v1, v2)`) with mutable fields (`.eval p.x = 10`).
- `.enum { A = 0, B, C }` — define auto-incrementing constants.

### Plugins, Diagnostics, and Debug
- `.plugin [wasm] [Name] "file.wasm"` / `.plugin exec Name "cmd"` — register a modifier plugin (see [Plugins & Crunchers](plugins.md)).
- `.modify Name[(args...)] { ... }` — assemble inner block, pass bytes to modifier plugin, and emit returned bytes.
- `.print expr` / `.printnow expr` — log on final pass (`.print`) or during resolution (`.printnow` in strict mode). Default mode logs both on the final pass.
- `.error expr` / `.errorif cond, expr` — emit error diagnostic and unwind on final pass.
- `.assert "msg", actual, expected` — compare two expressions **or** two `{ code }` blocks for byte equality.
- Failed assertions stop default builds. In strict mode they produce warnings and a summary while allowing output, as in 5.25.
- `.asserterror "msg", target` — assert that an expression or `{ code }` block produces an error.
- `.break [cond]` / `.watch addr [, ...]` — accepted for VICE debug compatibility.
- `.cpu _6502` selects the default instruction set including illegals. Use `.cpu _6502NoIllegals`, `.cpu _65c02` or `.cpu dtv` for alternative instruction sets. DTV adds `bra`, `sac` and `sir`. Dropkick also supports `.cpu _45gs02` outside strict mode.
- `.define x,items { ... }` exports selected variables. Exported lists are locked.
- `.disk [filename="demo.d64",name="DEMO"] { [name="START",segments="Code"] }` builds a disk from named segments. Formats include `commodore`, `speeddos` and `dolphindos`. Each entry requires a name, which may be empty. Interleave zero is valid. Negative values are rejected. Entries support `type`, `hide`, `interleave`, `noStartAddr`, `prgFiles` and `sidFiles`.

## 5. Expressions & Standard Library

### Literals & Operators
- Hex `$ff`, binary `%10101010`, decimal/float `10.5`, `1e3`, strings `"..."` (escapes `\n`, `\r`, `\t`, `\"`, `\\`, `\$xx`), chars `'A'` (encoded with active `.encoding`), booleans `true`/`false`, current PC `*`.
- Square brackets `[a + b]` act as grouping parentheses (useful in operands like `lda [a + b],x`).
- Unary `<expr` (low byte) and `>expr` (high byte) bind looser than `+`/`-`/`*`/`/`/`<<`/`>>`, so `<$10fe + 3 == $01`.
- Division `/` is floating-point (matching KickAssembler); bitwise ops (`&`, `|`, `^`, `~`, `<<`, `>>`) operate on truncated integers.
- Compound assignments: `=`, `+=`, `-=`, `*=`, `/=`, `%=`, `&=`, `|=`, `^=`, `<<=`, `>>=`, plus prefix/postfix `++` and `--`.
  For portable 5.25 source use `mod(x,y)` for remainder and explicit assignments
  for bitwise operations and shifts. Dropkick additionally accepts unary
  `+`, `%`, `%=`, `&=`, `|=`, `^=`, `<<=` and `>>=`.
- Ternary `cond ? a : b`, short-circuit `&&` and `||`.

### Built-in Constants & Macros
- **VIC-II colors:** `BLACK`, `WHITE`, `RED`, `CYAN`, `PURPLE`, `GREEN`, `BLUE`, `YELLOW`, `ORANGE`, `BROWN`, `LIGHT_RED`, `DARK_GRAY`/`DARK_GREY`, `GRAY`/`GREY`, `LIGHT_GREEN`, `LIGHT_BLUE`, `LIGHT_GRAY`/`LIGHT_GREY`.
- **Math:** `PI`, `E`.
- **Empty value:** `null`, as returned by `Hashtable.get()` for a missing key and stored in the elements of a new `List(n)`.
- **Addressing types (`CmdArgument.getType()`):** `AT_NONE`, `AT_IMMEDIATE`, `AT_ABSOLUTE`, `AT_ABSOLUTEX`, `AT_ABSOLUTEY`, `AT_INDIRECT`, `AT_ZEROPAGE`, `AT_IZEROPAGEX`, `AT_IZEROPAGEY`.
  Numeric tags 12, 13 and 14 denote zero-page indirect, zero-page relative and indexed indirect jump modes. A single argument cannot supply both operands of a bit branch.
  Use the named constants when constructing arguments. As in 5.25, parsed absolute, X-indexed, Y-indexed, indirect and indexed-indirect operands report -1 through -5 respectively. For example, `(addr,x)` reports -5 while an explicit `AT_IZEROPAGEX` (5) forces a byte operand. Earlier Dropkick builds assigned positive tags to all these forms. Scripts using numeric tags should check their values.
- **Binary templates:** `BF_KOALA`, `BF_C64FILE`.
- **Auto-included macros:** `BasicUpstart(address)`, `BasicUpstart2(address)`.

### Built-in Functions & Methods
- Structs expose `getStructName()`, `getNoOfFields()`, `getFieldNames()`, `get(nameOrIndex)` and `set(nameOrIndex,value)`.
- Use `Vector(x,y,z)` with `Matrix()`, `MoveMatrix`, `ScaleMatrix`, `RotationMatrix` and `PerspectiveMatrix`. Vector multiplication computes the dot product. Use `v.X(w)` for the cross product.
- `random()` returns a reproducible number in [0,1). Additional numeric functions include `hypot`, `IEEEremainder`, `expm1`, `log1p`, `sinh`, `cosh` and `tanh`.
- **Math:** `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `sqrt`, `cbrt`, `pow`, `exp`, `log`, `log10`, `abs`, `floor`, `ceil`, `round` (half-up `floor(x + 0.5)`), `min`, `max`, `toRadians`, `toDegrees`, `mod`, `signum`.
- **Formatting:** `toIntString(n [, width])`, `toHexString(n [, width])`, `toOctalString(n [, width])`, `toBinaryString(n [, width])`. Integers are padded with spaces, the others with zeros.
- **`List([size])`:** `.add(...)`, `.addAll(other)`, `.get(i)`, `.set(i, v)`, `.size()`, `.reverse()`, `.remove(i)`, `.contains(v)`, `.shuffle()`, `.sort()`, `.lock()`.
- **`Hashtable()`:** `.put(k, v [, k2, v2, ...])`, `.get(k)`, `.containsKey(k)`, `.keys()` (same order as KickAssembler), `.size()`, `.remove(k)`, `.lock()`.
- **`String`:** `.size()`/`.length()`, `.substring(start [, end])`, `.charAt(i)`, `.toUpperCase()`, `.toLowerCase()`, `.trim()`, `.indexOf(sub)`, `.contains(sub)`, `.startsWith(sub)`, `.endsWith(sub)`, `.replace(from, to)`, `.split(delim)`, `.asNumber([radix])`, `.asBoolean()`.
- `cmdLineVars.get("version")` reads a string passed as `:version=42`. Missing keys return `null`.
- `.var report=createFile("report.txt")` creates a named output. Use `.eval report.writeln("hello")` to append UTF-8 text with a line feed.
- **`CmdArgument(type, value)`:** `.getType()`, `.getValue()`.
- **`LoadSid(path)`:** properties `.location`, `.init`, `.play`, `.songs`, `.startSong`, `.size`, `.name`, `.author`, `.copyright`, `.header`, `.version`, `.flags`, `.speed`, `.startpage`, `.pagelength`; method `.getData(i)`.
- **`LoadBinary(path [, template])`:** `.getSize()`, `.uget(i)` (unsigned `0..255`), `.get(i)` (signed `-128..127`), plus template section methods (`getBitmap(i)`, `getBitmapSize()`, `getScreenRam(i)`, `getScreenRamSize()`, `getColorRam(i)`, `getColorRamSize()`, `getBackgroundColor()` for `BF_KOALA`, or any custom `"C64FILE, Section=$xxxx, ..."` template).
- **`LoadPicture(path [, paletteList])`:** pure-Rust PNG, GIF, JPEG, and BMP decoding (works in WASM too!). Properties `.width`, `.height`; methods `.getPixel(x, y)`, `.getSinglecolorByte(xByte, yPixel)`, `.getMulticolorByte(xByte, yPixel)`.

An explicit empty palette maps every color to zero. A partial byte at the right edge uses black for the remaining pixels before palette lookup. Reading a byte that starts outside the image is an error. The default picture palette starts with black followed by the first three distinct non-black colors. Unmapped colors use index zero. Both byte methods start at pixel `8*xByte`. Multicolor uses samples 0, 2, 4 and 6. For sheets with four compact pixels per byte, see [the sprite example](../examples/04_sprites_picture.asm).

Calling a function or method with the wrong number of arguments, using a value that is not a number in arithmetic, and reading outside a list, string, or file are errors.

### Disk images

Use the same segment in several disk images. The `format` parameter selects the layout. The filename extension alone has no effect.

```asm
.disk [filename="demo.d64",name="DEMO",id="42",tracks=40] {
    [name="START",segments="Code"]
}
.disk [filename="demo.g64",name="DEMO",id="42",format="g64",tracks=40] {
    [name="START",segments="Code"]
}
.disk [filename="demo.d81",name="DEMO",id="42",format="d81"] {
    [name="START",segments="Code"]
}
.segment Code [start=$1000]
rts
```

| Format | Default tracks | Supported in strict mode |
|---|---:|---|
| `commodore` (default) | 35 | Yes |
| `speeddos` or `dolphindos` | 40 | Yes |
| `d64` (alias for `commodore`) | 35 | No |
| `g64` | 35 | No |
| `d81` | 80 | No |

Outside strict mode, set `tracks` to an integer from 35 through 40 for D64 and G64. Extended tracks use the SpeedDOS allocation table unless you select DolphinDOS. G64 encodes standard 1541 sectors on full tracks. It does not generate custom protection layouts or half tracks. D81 has fixed 1581 geometry and rejects the `tracks` option. Use `format="speeddos"` without `tracks` for a 40-track D64 portable to 5.25.

The default file type is `prg`. Only PRG entries include the load address by default. Append `<` to lock a file, as in `type="seq<"`. Use `noStartAddr=true` to omit the address or `noStartAddr=false` to include it regardless of type. Use `hide` to omit a file from the directory.

## 6. Known Differences from KickAssembler

See [Improvements and strict mode](compatibility.md) for portable alternatives, extension examples and testing instructions.

Dropkick cannot load Java plugins. Configuration files accept [build settings](cli.md) only. Debugger XML uses physical addresses for byte ranges and logical addresses for labels and breakpoints inside `.pseudopc`. Complex source mappings and floating-point formatting at extreme values can still differ.
