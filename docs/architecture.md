# How Dropkick assembles a program

Paths below are relative to [dropkick-core/src](../crates/dropkick-core/src).
Start with [assemble_with_plugins](../crates/dropkick-core/src/assembler/mod.rs)
to follow a build from source to `AssembleResult`.

## From text to bytes

1. `preproc.rs` resolves imports and conditional source through `FileProvider`.
   `lexer.rs` carries file positions into tokens. The parser builds the statements
   and expressions in `ast.rs`. The built-in autoinclude and user source are
   parsed separately. Front-end errors stop execution.
2. One `ExecCtx` owns the build. Its root starts with built-in constants.
   Autoincluded routines execute once. The same user syntax tree runs on each
   pass. `assembler/statements.rs` dispatches statements, `evaluator.rs`
   computes values and `calls.rs` handles macros and pseudocommands.
3. `assembler/passes.rs` repeats the program until definitions settle,
   a fatal limit is hit or the pass allowance runs out (default 20).
   The first pass is a `Phase::Resolve` pass. These passes need accurate sizes
   even when values are provisional.
4. The passes after it are normally `Phase::Trial`. A trial runs exactly like
   `Resolve` and also records what the final pass would. If nothing changed,
   nothing is unresolved, nothing failed, and it entered the same scopes and
   defined the same names as the pass before, it becomes the final pass.
   Otherwise its record is discarded. `.asserterror` always rejects the trial,
   because changes inside it are not reported. So does reading a container or a
   zero from the pass before, which can be equal but not the same, and defining
   a command argument, which can change after it is compared. Code that runs
   only for the result must ask `is_recording`, and must not change how the rest
   of the pass runs. Strict mode, debug dumps and listings use
   `Resolve` instead.
5. Without an accepted trial, and unless a fatal error stopped the build,
   `Phase::Emit` runs once more.
   This pass records user-facing execution diagnostics and final source mappings.
   If it has no errors, `report_unsettled` checks convergence again before
   `build_outputs` constructs the files. `output.rs` handles serialization.

## Why a forward reference matters

Consider `lda target` followed by `.label target = $42`. The first pass
cannot know that the operand fits in zero page. The next can see the previous
value, but shortening the instruction could move later labels. The evaluator
preserves the forward-reference flag through `eval_tracked`. The instruction
selector uses it when deciding whether to choose zero page automatically.
See the generated address cases around $ff and $100 before changing this rule.

`Value::Unresolved` means the value is still unavailable. Propagate it through
expressions and skip unresolved conditions. Definitions from this pass and the
previous pass are visible, along with built-ins (pass zero). Older definitions
can belong to branches that no longer run. Only final-pass labels and scopes
belong in the exported symbol tree.

Scalar definitions can be compared when assigned. A list, map, struct or matrix may
still be mutated later, so `ContainerCheck` defers comparison to the end of the
pass. A matrix that agrees with the previous pass at its definition is settled.
Otherwise it can still agree at the end, unless the pass may have
`hidden_changes`, such as a script that changed the old matrix.
Comparison tracks pairs of containers on the current path to recognize cycles.
Exceeding 64 levels or 20 million comparison nodes during final convergence
checks produces a `ResourceLimit` diagnostic.
The pass also compares definition counts, multilabels and segment ends when
`startAfter` depends on them. A changing final pass produces `NonConvergent`.
A stable pass with unresolved values can still produce `UnknownSymbol`.

## Runtime values

`value/mod.rs` defines the public value types and conversions. The sibling
modules separate script formatting, comparison, and memory accounting.
`containers.rs` owns mutation, iterative destruction and cycle cleanup.
Register new containers with the build's `ContainerTracker` so they can be
reclaimed when the context drops. `java_map.rs` implements the bucket order
used by KickAssembler's `Hashtable.keys()`.

## Numeric loops

After a few iterations, also of several runs together, `exec_loop` asks
`numeric_loop.rs` for a plan. If the loop only calculates with numbers and
booleans, the plan runs it on registers instead of evaluating its statements.
Variables are loaded before and stored after the run. A variable without a
value can only be read where every way there has assigned it. Pictures and the
fields of structs are read where they are; a plan never changes a struct. Lists
are changed right away, with an undo log for the iteration. A call of a
function that only does the same and always returns a value becomes part of the
plan, with its names looked up where it is defined. Such a function can change
lists and its own variables, but no others. A plan never reports errors. When
an operation fails, a variable is not a number any more or a limit is reached,
it restores the start of that iteration and `exec_loop` runs it normally. New
operations must therefore give the same result as the evaluator; share the
code, as `number_op` and `pure_math` do. A plan still counts iterations, calls
and anonymous scopes, because limits and the scopes of later labels depend on
them. It also adds the same steps to the path of the pass, which tells whether
two passes did the same. The plan is kept for the next time that the same
statement runs in the pass. Then it starts with the first iteration, if
`rebind` finds that every name still means the same: add a `Use` for whatever
else a plan looks up. Variables may be in another scope and have another value,
but not another type. A plan for the body alone is checked before each
iteration, as the condition and the steps can define names. A plan that is kept
holds no lists or structs, because those count as memory.

## Short ways in the evaluator

Everything else goes through `eval_expr`. Operators, math functions and struct
fields whose operands are number literals or plain variables are tried first in
`simple_binary`, `simple_math` and `simple_field`, and a text literal followed by
such a number in `numbered_text`. They return `None` before
anything has changed when a name may be a label or scope, depends on a later
label, or needs the checks of strict mode, and the usual way takes over.
`NameUses` tells which names were ever defined as a function, struct or scope:
set it wherever such a definition is added.

## State ownership

| Lifetime | Owner and responsibility |
|---|---|
| Build | `ExecCtx` holds the host interfaces, scope storage, previous pass evidence, asset caches, plugin registrations and modifier results. |
| Pass | `PassState` is replaced. Mutable variables, output state and pass counters reset. Persistent symbols allow forward lookup. |
| Scope | `Scopes` owns the entries indexed by `ScopeId`. Named children are reused. Anonymous scopes can be retained by parent and sequence number. Transparent control flow passes multilabel ownership to the enclosing scope. |
| Call | `in_transient_scope` saves the current scope and allocation boundary, then removes temporary child links, multilabels and entries when the call returns. A script scope reference includes a serial to detect reuse of a slot. |

Use the closure helpers for temporary state. An early return inside the closure
must still leave the caller's state intact. `with_expected_error` isolates
diagnostics and convergence during `.asserterror`. A fatal budget violation
still stops the build.

## Where bytes go

`MemoryState.output.pc` tracks the physical output position. Inside
`.pseudopc`, the logical address includes a temporary offset. Labels and
relative branches use the logical address while emitted bytes stay in their
physical block. `with_pseudo_pc` restores the previous offset.

A segment switch saves the active blocks and cursor and takes ownership of
the destination's saved output. `SegmentSwitch` tells the caller whether to
open a first block. Changing segments during capture or relocation is illegal.
`with_captured_output` temporarily swaps the output cursor for assertions and
modifiers. Only the modifier result advances the outer cursor. Block changes
break source-line coalescing. `LastEmission` tracks the run, iteration and
column so repeated loop iterations remain distinguishable.

## Resource limits and caches

Use `tick` for repeated work and the emission helpers for output accounting.
`ResourceBudget` resets iterations, emitted bytes and pass allocations on
each pass. The memory check combines pass allocations, live value growth and
build-wide cache charges. Charge retained cache data with `charge_cache`.
`stop_pass` allows another pass to recover from provisional values. `fatal`
ends the build.

The asset cache resolves paths relative to the referring file and keys
decoded data by path plus template or palette where applicable. A read failure
gets `FileRead` before decoding. Modifier results are keyed by name, starting
address, ordered block contents and metadata, and typed arguments. Plugins should
produce deterministic output for that key. If a new input affects output,
update the key and add a cache regression test.

## Making changes

- **Directive** — add the name, aliases and parser to `directives!` in
  `parser/directives.rs`. Add a syntax example in its coverage test. Add an AST variant and execution in `assembler/statements.rs`.
  Test malformed syntax, forward references and effects on the following statement.
- **Segment or file parameter** — add a row under the relevant conversion in
  `assembler/parameters.rs`, specify its allowed contexts, and apply the typed
  value in `eval_segment_params`. Test valid and invalid values in each context.
- **Instruction** — edit `instructions!` in `cpu.rs`. Group aliases together.
  Relative mode determines branch recognition. For a new mode, specify
  its width, fixed tag and constant suffix in `address_modes!`. Parsed operand
  tags live in `operands!`. Check parser syntax and `choose_mode`. Update
  the independent [instruction matrix](../crates/dropkick-core/tests/instruction_matrix.txt).
  Run `scripts/check_generated.py` with Python, the 5.25 jar and `--record`.
  Document intentional exceptions in `EXTENSIONS` with the expected Dropkick
  byte and the exact KickAssembler rejection. The Rust suite checks the
  declared forms, matrix and recorded inputs together without a JVM.
- **Builtin** — add an `operations!` row in `assembler/stdlib/signatures.rs`.
  Use `Args::new(&[Number, Any])` for mixed positions, `.optional(List)` for a
  trailing list or `.repeating(&[Any, Any])` for additional pairs. `Text`
  converts through script formatting. Implement the operation in the relevant
  stdlib module and check its invocation in `stdlib/coverage.rs`.
- **Operator** — add a precedence example to `tests/compat_cases.txt` and
  register the variant in `tests/operators.rs`. For a Dropkick extension,
  record its output and the 5.25 rejection on the same expectation line.
- **Diagnostic** — give it a stable `DiagnosticCode` and `as_str` name in
  `span.rs`. Use `error_code` or `fail_code` for execution errors. Test the
  code and span independently of display text.

## Host boundaries and verification

The CLI owns disk access and deployment. The WASM crate exposes buffers and
host callbacks through its C ABI. JavaScript copies results before the next
assembly can replace them. Keep the diagnostic writer and
[JavaScript reader](../crates/dropkick-wasm/js/dropkick.mjs) in sync.
See [embedding](wasm-and-embedding.md) and [plugins](plugins.md) for the contracts.

Run `cargo test --locked --workspace` for both recorded corpora without Java.
Follow the [repository instructions](../README.md) to verify them against a
local KickAssembler 5.25 jar. Keep failing cases small and independently
reproducible. Check every fixture change, especially an accepted extension or
an error whose message differs between assemblers.
