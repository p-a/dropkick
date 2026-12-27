use std::fs;
use std::path::PathBuf;

use dropkick_core::{
    assemble, assemble_with_plugins, AssembleOptions, CallbackPluginHost, FileProvider,
    MemoryFileProvider,
};

struct DiskVfs;

impl FileProvider for DiskVfs {
    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, String> {
        fs::read(path).map_err(|e| format!("Could not read '{path}': {e}"))
    }
}

fn examples_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("examples")
}

#[test]
fn own_examples_assemble_cleanly() {
    let dir = examples_dir();
    let vfs = DiskVfs;

    for file in [
        "01_raster_bar.asm",
        "02_pseudocommands.asm",
        "04_sprites_picture.asm",
        "06_starfield_scripting.asm",
        "08_ultimate64_hardware.asm",
    ] {
        let path = dir.join(file);
        let res = assemble(path.to_str().unwrap(), &vfs, &AssembleOptions::default());
        assert!(
            !res.has_errors(),
            "Unexpected errors in {file}: {:?}",
            res.diagnostics
        );
        let prg = res.prg_bytes();
        // Starts with BasicUpstart2 at $0801
        assert_eq!(&prg[0..2], &[0x01, 0x08], "{file} should load at $0801");
        assert!(prg.len() > 20, "{file} produced unexpectedly tiny PRG");
    }

    // Multi-file segments + .pseudopc example
    let seg_path = dir.join("05_segments_and_files.asm");
    let seg_res = assemble(
        seg_path.to_str().unwrap(),
        &vfs,
        &AssembleOptions::default(),
    );
    assert!(
        !seg_res.has_errors(),
        "Unexpected errors in 05_segments_and_files.asm: {:?}",
        seg_res.diagnostics
    );
    assert_eq!(seg_res.extra_files.len(), 2);
    assert_eq!(seg_res.extra_files[0].0, "segments_demo.prg");
    assert_eq!(&seg_res.extra_files[0].1[0..2], &[0x01, 0x08]);
    assert_eq!(seg_res.extra_files[1].0, "palette_data.bin");
    assert_eq!(seg_res.extra_files[1].1.len(), 40);
}

#[test]
fn in_memory_vfs_and_core_features() {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text(
        "main.asm",
        r#"
        * = $1000
        lda zp_var
        lda.abs zp_var
        nop #3
        :nop #2
        .lohifill 2, $1234 + i*$0101
        .label zp_var = $42
        .pseudocommand nop x {
            .for (var i = 0; i < x.getValue(); i++) nop
        }
        "#,
    );
    let res = assemble("main.asm", &vfs, &AssembleOptions::default());
    assert!(!res.has_errors(), "{:?}", res.diagnostics);
    assert_eq!(
        res.prg_bytes(),
        vec![
            0x00, 0x10, // load address $1000
            0xad, 0x42, 0x00, // lda zp_var (defined later, so absolute)
            0xad, 0x42, 0x00, // lda.abs $0042 (forced abs)
            0x80, 0x03, // illegal 6510 nop #$03
            0xea, 0xea, // :nop #2 pseudocommand
            0x34, 0x35, // lohifill low bytes
            0x12, 0x13, // lohifill high bytes
        ]
    );
}

#[test]
fn multilabels_and_encodings() {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text(
        "ml.asm",
        r#"
        * = $1000
        !loop:
            dex
            bne !loop-
            beq !done+
            nop
        !done:
            .encoding "screencode_mixed"
            .text "@aA"
            .encoding "petscii_mixed"
            .text "aA"
        "#,
    );
    let res = assemble("ml.asm", &vfs, &AssembleOptions::default());
    assert!(!res.has_errors(), "{:?}", res.diagnostics);
    assert_eq!(
        res.prg_bytes(),
        vec![
            0x00, 0x10, // load addr
            0xca, // dex
            0xd0, 0xfd, // bne !loop-
            0xf0, 0x01, // beq !done+
            0xea, // nop
            0x00, 0x01, 0x41, // screencode_mixed "@aA"
            0x41, 0xc1, // petscii_mixed "aA"
        ]
    );
}

#[test]
fn modify_plugin_converges_subsequent_labels() {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text(
        "main.asm",
        r#"
        * = $1000
        lda #<after
        ldx #>after
        crunched:
        .modify Shrink($55) {
            .byte $10, $20, $30, $40, $50, $60
        }
        after:
        .byte $ff
        "#,
    );
    let mut host = CallbackPluginHost::new();
    host.register("Shrink", |input| {
        let key = input
            .args
            .first()
            .and_then(|a| a.to_arg_string().parse::<u8>().ok())
            .unwrap_or(0);
        let sum = input.bytes.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
        Ok(vec![(input.bytes.len() as u8) ^ key, sum])
    });

    let res = assemble_with_plugins("main.asm", &vfs, &mut host, &AssembleOptions::default());
    assert!(!res.has_errors(), "{:?}", res.diagnostics);
    assert_eq!(
        res.prg_bytes(),
        vec![0x00, 0x10, 0xa9, 0x06, 0xa2, 0x10, 0x06 ^ 0x55, 0x50, 0xff,]
    );
}

#[test]
fn bare_else_and_parser_never_loops() {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text(
        "else_test.asm",
        r#"
        * = $1000
        .if (false) {
            .byte $01
        } else {
            .byte $02
        }
        .if (false) {
            .byte $10
        } else if (true) {
            .byte $20
        } else {
            .byte $30
        }
        .if (false) {
            .byte $aa
        } .else .if (false) {
            .byte $bb
        } .else {
            .byte $cc
        }
        "#,
    );
    let res = assemble("else_test.asm", &vfs, &AssembleOptions::default());
    assert!(!res.has_errors(), "{:?}", res.diagnostics);
    assert_eq!(res.prg_bytes(), vec![0x00, 0x10, 0x02, 0x20, 0xcc]);

    // Malformed syntax with stray braces must report an error and terminate (never infinite-loop)
    vfs.add_text("bad.asm", "* = $1000\nfoo { } }\n");
    let bad = assemble("bad.asm", &vfs, &AssembleOptions::default());
    assert!(bad.has_errors());
}

#[test]
fn labeled_macro_and_pseudocommand_expose_inner_scope() {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text(
        "macros.asm",
        r#"
        * = $1000
        .macro kernel(v) {
        mix:     lda #v
        restore: rts
        }
        .pseudocommand mycmd v {
        inner:   ldx v
        }
        first:  :kernel($11)
        second: kernel($22)
        third:  mycmd #$33
        .word first, first.mix, first.restore, second, second.mix, third, third.inner
        "#,
    );
    let res = assemble("macros.asm", &vfs, &AssembleOptions::default());
    assert!(!res.has_errors(), "{:?}", res.diagnostics);
    assert_eq!(
        res.prg_bytes(),
        vec![
            0x00, 0x10, // load addr $1000
            0xa9, 0x11, 0x60, // first ($1000): mix=$1000, restore=$1002
            0xa9, 0x22, 0x60, // second ($1003): mix=$1003
            0xa2, 0x33, // third ($1006): inner=$1006
            0x00, 0x10, // first
            0x00, 0x10, // first.mix
            0x02, 0x10, // first.restore
            0x03, 0x10, // second
            0x03, 0x10, // second.mix
            0x06, 0x10, // third
            0x06, 0x10, // third.inner
        ]
    );
}

#[test]
fn segmentdef_segment_and_file_outputs() {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text(
        "segs.asm",
        r#"
        .segmentdef Code [start=$1000]
        .segmentdef Data [start=$1010]
        .file [name="bundle.prg", segments="Code,Data"]
        .file [name="raw.bin", type="bin", segments="Data"]
        .segment Code
            lda #$42
            rts
        .segment Data
            .byte $aa, $bb, $cc
        "#,
    );
    let res = assemble("segs.asm", &vfs, &AssembleOptions::default());
    assert!(!res.has_errors(), "{:?}", res.diagnostics);
    assert_eq!(res.extra_files.len(), 2);

    let (name0, bytes0) = &res.extra_files[0];
    assert_eq!(name0, "bundle.prg");
    // $1000..$1012 inclusive = 19 bytes + 2-byte header = 21 bytes
    assert_eq!(bytes0.len(), 21);
    assert_eq!(&bytes0[0..5], &[0x00, 0x10, 0xa9, 0x42, 0x60]);
    assert_eq!(&bytes0[18..21], &[0xaa, 0xbb, 0xcc]);

    let (name1, bytes1) = &res.extra_files[1];
    assert_eq!(name1, "raw.bin");
    assert_eq!(bytes1, &vec![0xaa, 0xbb, 0xcc]);
}

#[test]
fn newline_label_scopes_and_deep_nested_chains() {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text(
        "nested.asm",
        r#"
        * = $1000
        .macro m() {
        a: nop
        }
        myScope:
        {
            inner:
            {
                leaf: nop
            }
        }
        foo:
        :m()
        .word myScope, myScope.inner, myScope.inner.leaf, foo, foo.a
        "#,
    );
    let res = assemble("nested.asm", &vfs, &AssembleOptions::default());
    assert!(!res.has_errors(), "{:?}", res.diagnostics);
    assert_eq!(
        res.prg_bytes(),
        vec![
            0x00, 0x10, 0xea, // myScope.inner.leaf @ $1000
            0xea, // foo.a @ $1001
            0x00, 0x10, // myScope
            0x00, 0x10, // myScope.inner
            0x00, 0x10, // myScope.inner.leaf
            0x01, 0x10, // foo
            0x01, 0x10, // foo.a
        ]
    );
}

#[test]
fn for_loop_iteration_scopes_multilabels_and_multi_vars() {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text(
        "loops.asm",
        r#"
        * = $1000
        // 1. Each .for iteration gets its own label scope
        .for (var i = 0; i < 2; i++) {
        lp: dex
            bne lp
        }
        // 2. Multi-labels cross .for boundaries cleanly
        !loop:
        .for (var i = 0; i < 2; i++) {
            beq !done+
            bne !loop-
        }
        !done:
            rts
        // 3. Multi-var .for init & step + consecutive braced .if blocks + compound ops + .break/.watch
        .for (var i = 0, var j = 10; i < 2; i++, j--) {
            .byte i + j
        }
        .var mask = 1
        .eval mask |= 4
        .eval mask <<= 1
        .if (true) {
            dup: .byte mask
        }
        .if (true) {
            dup: .byte mask ^ $0f
        }
        .break
        .watch $d020
        lda.z $42
        "#,
    );
    let res = assemble("loops.asm", &vfs, &AssembleOptions::default());
    assert!(!res.has_errors(), "{:?}", res.diagnostics);
    assert_eq!(
        res.prg_bytes(),
        vec![
            0x00, 0x10, // iter 0 & iter 1: each jumps back to its own `lp` (-3 = 0xfd)
            0xca, 0xd0, 0xfd, 0xca, 0xd0, 0xfd,
            // !loop: ($1006) -> beq !done+ ($100e), bne !loop- ($1006) x2, rts
            0xf0, 0x06, 0xd0, 0xfc, 0xf0, 0x02, 0xd0, 0xf8, 0x60,
            // multi-var for: 0+10=10, 1+9=10
            0x0a, 0x0a, // mask = (1 | 4) << 1 = 10; 10 ^ 15 = 5
            0x0a, 0x05, // lda.z $42
            0xa5, 0x42,
        ]
    );
}

#[test]
fn binary_signed_vs_unsigned_and_stdlib_methods() {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_bytes("data.bin", vec![0x80, 0x7f, 0xff]);
    vfs.add_text(
        "bin.asm",
        r#"
        * = $1000
        .var b = LoadBinary("data.bin")
        .assert "signed get", b.get(0), -128
        .assert "unsigned uget", b.uget(0), 128
        .assert "signed ff", b.get(2), -1
        .var l = List().add(3, 1, 2).sort()
        .assert "sorted", l.get(0), 1
        .assert "contains", l.contains(2), true
        .var s = "hello,world"
        .assert "split", s.split(",").get(1), "world"
        .assert "replace", s.replace("world", "c64"), "hello,c64"
        .byte l.get(0), l.get(1), l.get(2)
        "#,
    );
    let res = assemble("bin.asm", &vfs, &AssembleOptions::default());
    assert!(!res.has_errors(), "{:?}", res.diagnostics);
    assert_eq!(res.prg_bytes(), vec![0x00, 0x10, 1, 2, 3]);
}

#[test]
fn script_engine_forward_calls_structs_and_const_safety() {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text(
        "script.asm",
        r#"
        // Forward-defined function used in .const and .fill BEFORE its definition!
        .const COUNT = getCount()
        * = $1000
        .fill COUNT, doubleWithConst(i)

        // Struct creation and member mutation
        .struct Point { x, y }
        .var p = Point(10, 20)
        .eval p.x = 30
        .eval p.y += 5
        .byte p.x, p.y

        // Forward-defined macro call
        emitFooter()

        .function getCount() { .return 4 }
        .function doubleWithConst(n) {
            .const FACTOR = 2
            .return n * FACTOR
        }
        .macro emitFooter() { .byte $fe, $ff }
        "#,
    );
    let res = assemble("script.asm", &vfs, &AssembleOptions::default());
    assert!(!res.has_errors(), "{:?}", res.diagnostics);
    assert_eq!(
        res.prg_bytes(),
        vec![0x00, 0x10, 0, 2, 4, 6, 30, 25, 0xfe, 0xff]
    );

    // Assigning to a .const must fail
    vfs.add_text("bad_const.asm", ".const C = 1\n.eval C = 2\n");
    assert!(assemble("bad_const.asm", &vfs, &AssembleOptions::default()).has_errors());

    // ++ on undefined variable must fail
    vfs.add_text("bad_inc.asm", ".eval nope++\n");
    assert!(assemble("bad_inc.asm", &vfs, &AssembleOptions::default()).has_errors());
}

#[test]
fn dos_and_panic_resistance() {
    let mut vfs = MemoryFileProvider::new();

    // 1. Circular #import must error cleanly (no stack overflow)
    vfs.add_text("a.asm", "#import \"b.asm\"\n");
    vfs.add_text("b.asm", "#import \"a.asm\"\n");
    let circ = assemble("a.asm", &vfs, &AssembleOptions::default());
    assert!(circ.has_errors());

    // 2. Infinite function recursion must error cleanly
    vfs.add_text(
        "rec_fn.asm",
        ".function f(x) { .return f(x + 1) }\n.var r = f(0)\n",
    );
    assert!(assemble("rec_fn.asm", &vfs, &AssembleOptions::default()).has_errors());

    // 3. Infinite macro recursion must error cleanly
    vfs.add_text("rec_mac.asm", ".macro m() { m() }\nm()\n");
    assert!(assemble("rec_mac.asm", &vfs, &AssembleOptions::default()).has_errors());

    // 4. Deeply nested parens must error cleanly
    let deep = format!(".const X = {}1{}\n", "(".repeat(400), ")".repeat(400));
    vfs.add_text("deep.asm", &deep);
    assert!(assemble("deep.asm", &vfs, &AssembleOptions::default()).has_errors());

    // 5. Self-referential List.add(l), l.addAll(l), and invalid radix in asNumber must NOT panic
    vfs.add_text(
        "self_list.asm",
        r#"
        .var l = List().add(1, 2)
        .eval l.addAll(l)
        .assert "doubled", l.size(), 4
        .eval l.add(l)
        .print l
        .var bad = "123".asNumber(99)
        "#,
    );
    let sl = assemble("self_list.asm", &vfs, &AssembleOptions::default());
    assert!(sl.has_errors()); // invalid radix 99 produces clean diagnostic, no panic!

    // 6. Huge List(n) and .fill must error cleanly (no OOM)
    vfs.add_text("huge_list.asm", ".var l = List(999999999)\n");
    assert!(assemble("huge_list.asm", &vfs, &AssembleOptions::default()).has_errors());
    vfs.add_text("huge_fill.asm", "* = $1000\n.fill 999999999, 0\n");
    assert!(assemble("huge_fill.asm", &vfs, &AssembleOptions::default()).has_errors());

    // 7. Modulo by zero must error cleanly
    vfs.add_text("mod0.asm", ".var x = 5 % 0\n");
    assert!(assemble("mod0.asm", &vfs, &AssembleOptions::default()).has_errors());
}

#[test]
fn deasel_and_kickass_real_world_compat() {
    let mut vfs = MemoryFileProvider::new();
    // Classic Mac CR-only file with legacy `.import source`
    vfs.add_text("sub_mac.inc", ".const MAC_OK = $42\rsub_lbl: nop\r");
    // KickAss .sym format with scoped `.label name=$addr { ... }`
    vfs.add_text(
        "demo.sym",
        r#"
        .label framework=$746 {
          .label default_irq=$74c {
          }
        }
        .namespace interrupt {
          .label irq=$237 {
            .label return=$246
          }
        }
        "#,
    );
    vfs.add_text(
        "main.asm",
        r#"
        #import "demo.sym"
        .const HIDDEN_CONST = $99
        * = $1000
        outer: {
            .import source "sub_mac.inc"
            .assert "block eq", { nop; nop }, { .byte NOP, NOP }
            .asserterror "block err", { .error "boom" }
            lda #BIT_ABS ^ JSR_ABS
            lda ptr: #$80
            sta ptr
            jmp target: !done+
        }
        !done:
            .word framework.default_irq, interrupt.irq.return, sub_lbl
            .byte MAC_OK
        "#,
    );
    let res = assemble("main.asm", &vfs, &AssembleOptions::default());
    assert!(!res.has_errors(), "{:?}", res.diagnostics);
    // sub_lbl from `.import source` inside `outer: { ... }` must be in root scope,
    // and HIDDEN_CONST must not appear in the `.sym` output!
    let sym = res.symbol_file();
    assert!(sym.contains(".label sub_lbl=$1000"), "{sym}");
    assert!(sym.contains(".label outer=$1000 {"), "{sym}");
    assert!(sym.contains(".label ptr=$1004"), "{sym}");
    assert!(!sym.contains("HIDDEN_CONST"), "{sym}");
    assert!(!sym.contains("__anon_"), "{sym}");
    assert!(!sym.contains("LDA_IMM"), "{sym}");
    // Verify assembled bytes:
    // $1000: nop ($ea)
    // $1001: lda #$2c^$20 = $0c ($a9, $0c)
    // $1003: lda #$80 ($a9, $80) -> ptr = $1004
    // $1005: sta $1004 ($8d, $04, $10)
    // $1008: jmp $100b ($4c, $0b, $10)
    // $100b: .word $074c, $0246, $1000; .byte $42
    assert_eq!(
        res.prg_bytes(),
        vec![
            0x00, 0x10, 0xea, 0xa9, 0x0c, 0xa9, 0x80, 0x8d, 0x04, 0x10, 0x4c, 0x0b, 0x10, 0x4c,
            0x07, 0x46, 0x02, 0x00, 0x10, 0x42
        ]
    );
}

#[test]
fn vice_symbols_disambiguate_duplicates_and_user_labels_shadow_builtins() {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text(
        "vs.asm",
        r#"
        * = $1000
        RED: nop
        a: { loop: nop }
        b: { loop: nop }
        "#,
    );
    let res = assemble("vs.asm", &vfs, &AssembleOptions::default());
    assert!(!res.has_errors(), "{:?}", res.diagnostics);

    // Explicit user label shadowing built-in RED must appear in `.sym`, while unused built-ins stay hidden
    let sym = res.symbol_file();
    assert!(sym.contains(".label RED=$1000"), "{sym}");
    assert!(!sym.contains("BLACK"), "{sym}");

    // Duplicate nested `loop` labels in VICE `.vs` are disambiguated as `.loop__0` and `.loop__1`
    let vs = res.vice_symbols();
    assert!(vs.contains("al C:1000 .RED\n"), "{vs}");
    assert!(vs.contains("al C:1001 .a\n"), "{vs}");
    assert!(vs.contains("al C:1002 .b\n"), "{vs}");
    assert!(vs.contains("al C:1001 .loop__0\n"), "{vs}");
    assert!(vs.contains("al C:1002 .loop__1\n"), "{vs}");
}

#[test]
fn composite_values_converge_quickly_and_error_aborts_while_loop() {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_bytes("raw.bin", vec![1, 2, 3, 4]);
    vfs.add_text(
        "conv.asm",
        r#"
        .struct Part { addr, init }
        .const P = Part($1000, $1003)
        .const L = List().add(1, 2, 3)
        .const B = LoadBinary("raw.bin")
        .function checkNeg(v) {
            .if (v < 0) .error "negative"
            .return v
        }
        .macro fail_in_loop() {
            .var x = 1
            .while (x > 0) {
                .error "stop immediately"
            }
        }
        * = P.addr
        .asserterror "error aborts while", { fail_in_loop() }
        .asserterror "expr error must not abort rest of file", checkNeg(-1)
        .byte L.get(0), B.get(1)
        "#,
    );
    // With eq_val supporting StructDef/StructInstance/List/Binary, this must converge in <= 2 passes
    // (rather than exhausting max_passes), and `.error` inside `.while` must unwind on iteration 1.
    let start = std::time::Instant::now();
    let res = assemble(
        "conv.asm",
        &vfs,
        &AssembleOptions {
            max_passes: 2,
            ..AssembleOptions::default()
        },
    );
    let elapsed = start.elapsed();
    assert!(!res.has_errors(), "{:?}", res.diagnostics);
    assert_eq!(res.prg_bytes(), vec![0x00, 0x10, 1, 2]);
    assert!(
        elapsed.as_millis() < 200,
        "Expected fast convergence & immediate .error unwind, took {:?}",
        elapsed
    );

    // A transient `.error` on Pass 1 (before `size` has its value) must NOT abort Pass 1 or
    // prevent later labels from being discovered.
    vfs.add_text(
        "transient_err.asm",
        r#"
        * = $1000
        start:
            .fill end - start, 0
            .if (end - start != 3) .error "expected 3 bytes"
        .label end = start + 3
        "#,
    );
    let tr = assemble("transient_err.asm", &vfs, &AssembleOptions::default());
    assert!(!tr.has_errors(), "{:?}", tr.diagnostics);
    assert_eq!(tr.prg_bytes(), vec![0x00, 0x10, 0, 0, 0]);
}

#[test]
fn nested_captures_restore_output_and_logical_pc() {
    let mut files = MemoryFileProvider::new();
    files.add_text(
        "main.asm",
        r#"
        .macro Check() {
            .asserterror "abort inside capture", { .byte 99; .error "expected" }
            .assert "nested output", { .byte 1,2 }, { .word $0201 }
            .word *
        }
        *=$2000
        .byte 7
        .modify Copy() {
            .pseudopc $0080 {
                Check()
                .word *
            }
            .word *
        }
        .word *
    "#,
    );
    let mut host = CallbackPluginHost::new();
    host.register("Copy", |input| Ok(input.bytes.to_vec()));
    let result = assemble_with_plugins("main.asm", &files, &mut host, &Default::default());
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_eq!(result.bin_bytes(), [7, 0x80, 0, 0x82, 0, 5, 0x20, 7, 0x20]);
}

#[test]
fn expected_errors_leave_outer_diagnostics_and_segment_locks_intact() {
    let mut files = MemoryFileProvider::new();
    files.add_text(
        "main.asm",
        r#"
        *=$1000
        .byte missingBefore
        .pseudopc $80 {
            .asserterror "inner", { .error "hidden" }
            .asserterror "still locked", { .pseudopc $90 { nop } }
        }
        .byte missingAfter
    "#,
    );
    let result = assemble("main.asm", &files, &Default::default());
    let errors: Vec<_> = result
        .diagnostics
        .iter()
        .map(|d| d.message.as_str())
        .collect();
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors[0].contains("missingBefore"));
    assert!(errors[1].contains("missingAfter"));
}

#[test]
fn method_resolution_checks_the_receiver_and_never_defaults_to_lock() {
    let mut files = MemoryFileProvider::new();
    files.add_text(
        "main.asm",
        r#"
        *=$2000
        .var list = List().add(7)
        .var map = Hashtable().put("a", 9)
        .asserterror "wrong receiver", map.add(1)
        .asserterror "wrong receiver", list.put(1,2)
        .asserterror "wrong arguments", list.lock(1)
        .asserterror "wrong arguments", map.lock(1)
        .eval list.add(8)
        .eval map.put("b", 10)
        .byte list.get(1),map.get("b"),"xyz".length(),"xyz".size()
        .eval list.lock()
        .eval map.lock()
        .asserterror "locked list", list.add(3)
        .asserterror "locked map", map.put("c", 2)
    "#,
    );
    let result = assemble("main.asm", &files, &Default::default());
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_eq!(result.bin_bytes(), [8, 10, 3, 3]);
}
