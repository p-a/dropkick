//! Exhaustive checks over byte-sized operands, independent of the opcode table.
use dropkick_core::{assemble, AssembleOptions, MemoryFileProvider};
use std::fmt::Write;

fn check(source: String, expected: &[u8]) {
    let mut files = MemoryFileProvider::new();
    files.add_text("main.asm", source);
    let result = assemble("main.asm", &files, &AssembleOptions::default());
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_eq!(result.bin_bytes(), expected);
}

#[test]
fn byte_expressions_and_address_size_selection() {
    let mut source = String::from("*=$1000\n");
    let mut expected = Vec::new();
    for x in 0..=255u8 {
        writeln!(source, "lda #<({x}*17+3)\nlda {x},x\nlda {x}+$100,x").unwrap();
        expected.extend([
            0xa9,
            x.wrapping_mul(17).wrapping_add(3),
            0xb5,
            x,
            0xbd,
            x,
            1,
        ]);
    }
    check(source, &expected);
}

#[test]
fn every_signed_branch_offset_is_relative_to_the_next_instruction() {
    let mut source = String::from("*=$1000\n");
    let mut expected = Vec::new();
    for offset in i8::MIN..=i8::MAX {
        writeln!(source, "bne *+2{offset:+}").unwrap();
        expected.extend([0xd0, offset as u8]);
    }
    check(source, &expected);
}
