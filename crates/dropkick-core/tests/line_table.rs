//! The table that tells a debugger which source line emitted which bytes.

use dropkick_core::{
    assemble, assemble_with_plugins, AssembleOptions, AssembleResult, CallbackPluginHost,
    LineEntry, MemoryFileProvider,
};

/// `(address, length, file:line, the calls around it from the inside out)`
type Row = (u32, u32, String, Vec<String>);

fn rows_of(result: &AssembleResult, lines: &[LineEntry]) -> Vec<Row> {
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    let place = |file: u32, line: u32| format!("{}:{line}", result.line_files[file as usize]);
    let call = |id: u32| id.checked_sub(1).map(|i| &result.line_calls[i as usize]);
    lines
        .iter()
        .map(|l| {
            let calls = std::iter::successors(call(l.call), |c| call(c.parent));
            let calls = calls.map(|c| place(c.file, c.line)).collect();
            (l.addr, l.len, place(l.file, l.line), calls)
        })
        .collect()
}

fn assemble_files(files: &[(&str, &str)]) -> AssembleResult {
    let mut vfs = MemoryFileProvider::new();
    files
        .iter()
        .for_each(|(name, text)| vfs.add_text(*name, *text));
    assemble(files[0].0, &vfs, &AssembleOptions::default())
}

fn lines_of(source: &str) -> Vec<Row> {
    let result = assemble_files(&[("a.asm", source)]);
    rows_of(&result, &result.lines)
}

fn row(addr: u32, len: u32, place: &str) -> Row {
    (addr, len, place.into(), Vec::new())
}

fn row_in(addr: u32, len: u32, place: &str, calls: &[&str]) -> Row {
    let calls = calls.iter().map(|c| c.to_string()).collect();
    (addr, len, place.into(), calls)
}

#[test]
fn statements_loops_and_inline_labels() {
    let source = "*=$1000\nstart:\n  lda ptr: #1\n  .fill 4, i\n  nop; nop\n.for (var i=0; i<2; i++) {\n  inx\n  iny\n}\n";
    assert_eq!(
        lines_of(source),
        [
            row(0x1000, 2, "a.asm:3"),
            row(0x1002, 4, "a.asm:4"),
            row(0x1006, 2, "a.asm:5"),
            row(0x1008, 1, "a.asm:7"),
            row(0x1009, 1, "a.asm:8"),
            row(0x100a, 1, "a.asm:7"),
            row(0x100b, 1, "a.asm:8"),
        ]
    );
}

#[test]
fn every_run_of_a_loop_has_an_entry_even_without_other_code_between_them() {
    let source =
        "*=$1000\n.for (var i=0; i<3; i++) {\n  lda #i\n}\n.for (var i=0; i<2; i++) { nop; inx }\n";
    assert_eq!(
        lines_of(source),
        [
            row(0x1000, 2, "a.asm:3"),
            row(0x1002, 2, "a.asm:3"),
            row(0x1004, 2, "a.asm:3"),
            row(0x1006, 2, "a.asm:5"),
            row(0x1008, 2, "a.asm:5"),
        ]
    );
    // The second iteration emits from a later column than the first
    let source = "*=$1000\n.for (var i=0; i<2; i++) { .if (i==0) { nop } else { inx } }; iny\n";
    assert_eq!(
        lines_of(source),
        [
            row(0x1000, 1, "a.asm:2"),
            row(0x1001, 1, "a.asm:2"),
            row(0x1002, 1, "a.asm:2")
        ]
    );
}

#[test]
fn lines_know_the_macro_calls_they_are_in() {
    let main = "#import \"lib.asm\"\n*=$1000\nOuter()\n:Cmd #1\nnop\n";
    let lib = ".macro Inner() {\n  inx\n}\n.macro Outer() {\n  Inner()\n  iny\n}\n.pseudocommand Cmd v {\n  lda v\n}\n";
    let result = assemble_files(&[("main.asm", main), ("lib.asm", lib)]);
    assert_eq!(
        rows_of(&result, &result.lines),
        [
            row_in(0x1000, 1, "lib.asm:2", &["lib.asm:5", "main.asm:3"]),
            row_in(0x1001, 1, "lib.asm:6", &["main.asm:3"]),
            row_in(0x1002, 2, "lib.asm:9", &["main.asm:4"]),
            row(0x1004, 1, "main.asm:5"),
        ]
    );
}

#[test]
fn a_macro_can_emit_code_at_unrelated_addresses() {
    let pseudopc = ".macro M() {\n  .pseudopc $c000 {\n    nop\n  }\n  rts\n}\n*=$1000\nM()\n";
    assert_eq!(
        lines_of(pseudopc),
        [
            row_in(0xc000, 1, "a.asm:3", &["a.asm:8"]),
            row_in(0x1001, 1, "a.asm:5", &["a.asm:8"]),
        ]
    );
    // Starts at the default address $2000 and moves to $0801
    let upstart = lines_of("BasicUpstart2(start)\n*=$1000\nstart: rts\n");
    let (own, built_in): (Vec<Row>, Vec<Row>) = upstart
        .into_iter()
        .partition(|(_, _, place, _)| place.starts_with("a.asm"));
    assert_eq!(own, [row(0x1000, 1, "a.asm:3")]);
    assert_eq!(built_in[0].0, 0x0801);
    assert!(built_in
        .iter()
        .all(|(_, _, _, calls)| calls.last().unwrap() == "a.asm:1"));
}

#[test]
fn bytes_belong_to_the_statement_and_not_to_a_function_it_calls() {
    let source = ".function f(x) {\n  .return x+1\n}\n*=$1000\n.byte f(1), f(2)\n.fill 2, f(i)\n";
    assert_eq!(
        lines_of(source),
        [row(0x1000, 2, "a.asm:5"), row(0x1002, 2, "a.asm:6")]
    );
}

#[test]
fn virtual_and_captured_code_is_left_out() {
    let source = "*=$1000\n.pseudopc $c000 {\n  nop\n}\n  rts\n.assert \"x\", { nop }, { nop }\n*=$02 virtual\n.byte 0\n";
    assert_eq!(
        lines_of(source),
        [row(0xc000, 1, "a.asm:3"), row(0x1001, 1, "a.asm:5")]
    );
    // On the same line as real code
    let source = "*=$1000\n  nop; .assert \"x\", { nop }, { nop }\n  rts\n";
    assert_eq!(
        lines_of(source),
        [row(0x1000, 1, "a.asm:2"), row(0x1001, 1, "a.asm:3")]
    );
}

#[test]
fn modified_bytes_belong_to_the_modify_statement() {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text("a.asm", "*=$1000\n.macro M() { inx }\n.modify Twice() {\n  M()\n  iny\n}\n.assert \"x\", { M() }, { inx }\nrts\n");
    let mut host = CallbackPluginHost::new();
    host.register("Twice", |input| Ok(input.bytes.repeat(2)));
    let result = assemble_with_plugins("a.asm", &vfs, &mut host, &AssembleOptions::default());
    assert_eq!(
        rows_of(&result, &result.lines),
        [row(0x1000, 4, "a.asm:3"), row(0x1004, 1, "a.asm:8")]
    );
    // Macros called only inside captured `.modify` / `.assert` blocks must not pollute `line_calls`.
    assert!(result.line_calls.is_empty(), "{:?}", result.line_calls);
}

#[test]
fn every_output_file_has_its_own_lines() {
    let source = ".segmentdef A [start=$1000]\n.segmentdef B [start=$1000, outPrg=\"b.prg\"]\n.segmentdef Both [segments=\"A\"]\n.file [name=\"a.prg\", segments=\"Both\"]\n.segment A\n  nop\n.segment B\n  rts\n.segment A\n  inx\n";
    let result = assemble_files(&[("a.asm", source)]);
    let names: Vec<&str> = result
        .extra_files
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(names, ["a.prg", "b.prg"]);
    assert_eq!(rows_of(&result, &result.lines), []);
    assert_eq!(
        rows_of(&result, &result.file_lines[0]),
        [row(0x1000, 1, "a.asm:6"), row(0x1001, 1, "a.asm:10")]
    );
    assert_eq!(
        rows_of(&result, &result.file_lines[1]),
        [row(0x1000, 1, "a.asm:8")]
    );
}

#[test]
fn overwritten_code_has_no_lines() {
    let code = ".segment A\n*=$1000\n  nop\n  lda #1\n  ldx #2\n*=$1002\n  .byte 3, 4\n  .byte 5\n";
    let expected = [
        row(0x1000, 1, "a.asm:4"),
        row(0x1001, 1, "a.asm:5"), // only its first byte is left
        row(0x1002, 2, "a.asm:8"),
        row(0x1004, 1, "a.asm:9"),
    ];
    for options in ["allowOverlap", "allowOverlap, min=$0f00, max=$10ff, fill"] {
        let source = format!(".segmentdef A [{options}]\n{code}");
        let result = assemble_files(&[("a.asm", &source)]);
        assert_eq!(rows_of(&result, &result.lines), expected, "{options}");
    }
}

#[test]
fn a_failed_build_has_no_table() {
    let late = "*=$1000\n  nop\n.assert \"wrong\", 1, 2\n";
    let in_output = ".segmentdef A [min=$2000, max=$20ff]\n.segment A\n*=$1000\n  nop\n";
    for source in ["*=$1000\nnop )\n", late, in_output] {
        let result = assemble_files(&[("a.asm", source)]);
        assert!(result.has_errors(), "{source}");
        assert!(
            result.lines.is_empty() && result.file_lines.is_empty(),
            "{source}"
        );
        assert!(
            result.line_calls.is_empty() && result.line_files.is_empty(),
            "{source}"
        );
    }
}

#[test]
fn mixed_formats_keep_file_order_and_source_lines() {
    let mut files = dropkick_core::MemoryFileProvider::new();
    files.add_text(
        "main.asm",
        r#".segmentdef A [start=$1000, outBin="a.prg"]
.segmentdef B [start=$2000, outPrg="b.bin"]
.file [name="first.prg", type="bin", segments="B"]
.file [name="second.bin", type="prg", segments="A"]
.segment A
.byte 1
.segment B
.byte 2"#,
    );
    let result = dropkick_core::assemble("main.asm", &files, &Default::default());
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_eq!(result.prg_indices, [1, 3]);
    assert_eq!(
        result.extra_files,
        [
            ("first.prg".into(), vec![2]),
            ("second.bin".into(), vec![0, 16, 1]),
            ("a.prg".into(), vec![1]),
            ("b.bin".into(), vec![0, 32, 2]),
        ]
    );
    let lines: Vec<_> = result
        .file_lines
        .iter()
        .map(|entries| entries[0].line)
        .collect();
    assert_eq!(lines, [8, 6, 6, 8]);
}

#[test]
fn debugger_distinguishes_statements_without_splitting_api_rows() {
    let mut files = MemoryFileProvider::new();
    files.add_text("a.asm", "*=$1000\nnop; nop\n");
    let result = assemble(
        "a.asm",
        &files,
        &AssembleOptions {
            debug_dump: true,
            ..Default::default()
        },
    );
    assert_eq!(rows_of(&result, &result.lines), [row(0x1000, 2, "a.asm:2")]);
    let xml = result.debug_xml.unwrap();
    assert!(xml.contains("$1000,$1000,1,2,1,2,3"));
    assert!(xml.contains("$1001,$1001,1,2,6,2,8"));
}
