use dropkick_core::{assemble, AssembleOptions, DiagnosticCode, MemoryFileProvider};

#[test]
fn diagnostic_categories_do_not_depend_on_message_text() {
    use DiagnosticCode::*;
    for (statement, expected) in [
        (r#".import binary "missing""#, FileRead),
        (r#".var v = LoadSid("missing")"#, FileRead),
        (r#".var v = LoadPicture("missing")"#, FileRead),
        (r#".var v = LoadBinary("missing")"#, FileRead),
        (r#".var v = LoadSid("bad")"#, InvalidSid),
        (r#".var v = LoadPicture("bad")"#, InvalidPicture),
        (
            r#".var v = LoadBinary("bad", "Field=bad")"#,
            InvalidBinaryTemplate,
        ),
        (r#".plugin "missing.wasm""#, PluginLoad),
        (".modify Missing() { .byte 1 }", PluginExecution),
        (r#".assert "x", 1, 2"#, AssertionFailed),
        (".byte mod(1,0)", Arithmetic),
        (".var v = List(999999999)", ResourceLimit),
        ("#endif", Syntax),
        ("#import \"main.asm\"", CircularImport),
        (r#".error "Division by zero""#, UserError),
    ] {
        let mut files = MemoryFileProvider::new();
        files.add_text("main.asm", format!("*=$1000\n{statement}"));
        files.add_bytes("bad", vec![0]);
        let result = assemble("main.asm", &files, &AssembleOptions::default());
        assert_eq!(
            result.first_error().map(|e| e.code),
            Some(expected),
            "{statement} {:?}",
            result.diagnostics
        );
    }
}

#[test]
fn mixed_and_optional_arguments_keep_script_conversions() {
    let mut files = MemoryFileProvider::new();
    files.add_text(
        "main.asm",
        r#"*=$1000
.var l=List(1)
.eval l.set(0,"abc")
.byte l.get(0).substring(1).size(), "x123".indexOf(123)
.byte "x123".replace(123,1).size(),CmdArgument(7,"4").getType()
"#,
    );
    let result = assemble("main.asm", &files, &Default::default());
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_eq!(result.bin_bytes(), [2, 1, 2, 7]);
    files.add_text("main.asm", r#".eval LoadPicture("missing", 42)"#);
    let result = assemble("main.asm", &files, &Default::default());
    assert_eq!(
        result.first_error().unwrap().code,
        DiagnosticCode::TypeMismatch
    );
}

#[test]
fn strict_assertions_report_failures_and_keep_output() {
    let mut files = MemoryFileProvider::new();
    files.add_text(
        "main.asm",
        r#"*=$1000
.assert "expr",1,2
.asserterror "missing",3
.assert "block",{.word *},{.word $2000}
.assert "location",{*=$8000
nop},{nop}
.byte 7"#
            .to_string(),
    );
    let strict = AssembleOptions {
        strict_kickass: true,
        ..Default::default()
    };
    let result = assemble("main.asm", &files, &strict);
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_eq!(result.prg_bytes(), [0, 16, 7]);
    assert_eq!(result.diagnostics.len(), 3);
    assert!(result
        .diagnostics
        .iter()
        .all(|d| d.code == DiagnosticCode::AssertionFailed));
    assert_eq!(result.logs.last().unwrap(), "Made 4 asserts , 3 FAILED!");
    let normal = assemble("main.asm", &files, &AssembleOptions::default());
    assert!(normal.has_errors());
    assert!(normal.blocks.is_empty());
}

#[test]
fn strict_printnow_precedes_output_and_survives_user_errors() {
    let mut files = MemoryFileProvider::new();
    let strict = AssembleOptions {
        strict_kickass: true,
        ..Default::default()
    };
    for directive in [".error \"stop\"", ".errorif true,\"stop\""] {
        files.add_text("main.asm",format!("*=$1000\n.print \"late\"\n.printnow \"early\"\n{directive}\n.printnow \"after\"\n.byte 5"));
        let result = assemble("main.asm", &files, &strict);
        assert_eq!(result.logs, ["early"]);
        assert_eq!(
            result.first_error().unwrap().code,
            DiagnosticCode::UserError
        );
        assert!(result.blocks.is_empty());
    }
}

#[test]
fn branch_diagnostic_follows_imported_macro_calls() {
    let mut files = MemoryFileProvider::new();
    files.add_text("main.asm", "*=$1000\n#import \"inner.asm\"\n outer()");
    files.add_text(
        "inner.asm",
        ".macro bad() {\n  bne *+130\n}\n.macro outer() {\n  bad()\n}",
    );
    let result = assemble("main.asm", &files, &AssembleOptions::default());
    let error = result.first_error().unwrap();
    assert_eq!(error.code, DiagnosticCode::BranchOutOfRange);
    assert_eq!(error.span.to_string(), "inner.asm:2:8");
    assert!(error
        .message
        .ends_with("called at inner.asm:5:3\ncalled at main.asm:3:2"));
}

#[test]
fn strict_name_resolution_precedes_opcode_diagnostics() {
    let mut files = MemoryFileProvider::new();
    files.add_text("main.asm", "*=$1000\nsta #1\nlda #bad");
    let options = AssembleOptions {
        strict_kickass: true,
        ..Default::default()
    };
    let result = assemble("main.asm", &files, &options);
    assert_eq!(
        result.first_error().unwrap().code,
        DiagnosticCode::UnknownSymbol
    );
    assert_eq!(
        result.diagnostics[1].code,
        DiagnosticCode::InvalidAddressingMode
    );
}
