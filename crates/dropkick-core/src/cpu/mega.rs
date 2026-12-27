//! Dropkick 45GS02 extension. Additional forms beyond the common CMOS table.
//! Opcode reference: https://github.com/MEGA65/mega65-user-guide/tree/master/instruction_sets
use super::{AddrMode, Cpu};
macro_rules! extensions {
    ($($name:literal {$($mode:ident => $op:literal),+})+) => {
        pub(super) const NAMES: &[&str] = &[$($name),+];
        pub(crate) fn recognizes(name: &str) -> bool {
            matches!(name, $($name)|+)
        }
        pub(crate) fn extra(name: &str, mode: AddrMode) -> Option<u8> {
            match (name, mode) {
                $($(($name, AddrMode::$mode) => Some($op),)+)+
                _ => None,
            }
        }
    };
}

extensions! {
    "adc" { IndirectZ => 0x72, LongZ => 0x72 }
    "adcq" { ZeroPage => 0x65, Absolute => 0x6d, ZeroPageIndirect => 0x72, Long => 0x72 }
    "and" { IndirectZ => 0x32, LongZ => 0x32 }
    "andq" { ZeroPage => 0x25, Absolute => 0x2d, ZeroPageIndirect => 0x32, Long => 0x32 }
    "aslq" { ZeroPage => 0x06, Implied => 0x0a, Absolute => 0x0e, ZeroPageX => 0x16, AbsoluteX => 0x1e }
    "asr" { Accumulator => 0x43, Implied => 0x43, ZeroPage => 0x44, ZeroPageX => 0x54 }
    "asrq" { Implied => 0x43, ZeroPage => 0x44, ZeroPageX => 0x54 }
    "asw" { Absolute => 0xcb }
    "bitq" { ZeroPage => 0x24, Absolute => 0x2c }
    "bsr" { Relative => 0x63 }
    "cle" { Implied => 0x02 }
    "cmp" { IndirectZ => 0xd2, LongZ => 0xd2 }
    "cmpq" { ZeroPage => 0xc5, Absolute => 0xcd, ZeroPageIndirect => 0xd2, Long => 0xd2 }
    "cpz" { Immediate => 0xc2, ZeroPage => 0xd4, Absolute => 0xdc }
    "dec" { Accumulator => 0x3a, Implied => 0x3a }
    "deq" { Implied => 0x3a, ZeroPage => 0xc6, Absolute => 0xce, ZeroPageX => 0xd6, AbsoluteX => 0xde }
    "dew" { ZeroPage => 0xc3 }
    "dez" { Implied => 0x3b }
    "eom" { Implied => 0xea }
    "eor" { IndirectZ => 0x52, LongZ => 0x52 }
    "eorq" { ZeroPage => 0x45, Absolute => 0x4d, ZeroPageIndirect => 0x52, Long => 0x52 }
    "inc" { Accumulator => 0x1a, Implied => 0x1a }
    "inq" { Implied => 0x1a, ZeroPage => 0xe6, Absolute => 0xee, ZeroPageX => 0xf6, AbsoluteX => 0xfe }
    "inw" { ZeroPage => 0xe3 }
    "inz" { Implied => 0x1b }
    "jsr" { Indirect => 0x22, AbsoluteIndirectX => 0x23 }
    "lbcc" { Relative => 0x93 }
    "lbcs" { Relative => 0xb3 }
    "lbeq" { Relative => 0xf3 }
    "lbmi" { Relative => 0x33 }
    "lbne" { Relative => 0xd3 }
    "lbpl" { Relative => 0x13 }
    "lbra" { Relative => 0x83 }
    "lbvc" { Relative => 0x53 }
    "lbvs" { Relative => 0x73 }
    "lda" { IndirectZ => 0xb2, StackY => 0xe2, LongZ => 0xb2 }
    "ldq" { ZeroPage => 0xa5, Absolute => 0xad, IndirectZ => 0xb2, LongZ => 0xb2 }
    "ldx" { Immediate => 0xa2 }
    "ldz" { Immediate => 0xa3, Absolute => 0xab, AbsoluteX => 0xbb }
    "lsrq" { ZeroPage => 0x46, Implied => 0x4a, Absolute => 0x4e, ZeroPageX => 0x56, AbsoluteX => 0x5e }
    "map" { Implied => 0x5c }
    "neg" { Accumulator => 0x42, Implied => 0x42 }
    "ora" { IndirectZ => 0x12, LongZ => 0x12 }
    "orq" { ZeroPage => 0x05, Absolute => 0x0d, ZeroPageIndirect => 0x12, Long => 0x12 }
    "phw" { Immediate => 0xf4, Absolute => 0xfc }
    "phz" { Implied => 0xdb }
    "plz" { Implied => 0xfb }
    "rolq" { ZeroPage => 0x26, Implied => 0x2a, Absolute => 0x2e, ZeroPageX => 0x36, AbsoluteX => 0x3e }
    "rorq" { ZeroPage => 0x66, Implied => 0x6a, Absolute => 0x6e, ZeroPageX => 0x76, AbsoluteX => 0x7e }
    "row" { Absolute => 0xeb }
    "rts" { Immediate => 0x62 }
    "sbc" { IndirectZ => 0xf2, LongZ => 0xf2 }
    "sbcq" { ZeroPage => 0xe5, Absolute => 0xed, ZeroPageIndirect => 0xf2, Long => 0xf2 }
    "see" { Implied => 0x03 }
    "sta" { StackY => 0x82, IndirectZ => 0x92, LongZ => 0x92 }
    "stq" { ZeroPage => 0x85, Absolute => 0x8d, ZeroPageIndirect => 0x92, Long => 0x92 }
    "stx" { AbsoluteY => 0x9b }
    "sty" { AbsoluteX => 0x8b }
    "tab" { Implied => 0x5b }
    "taz" { Implied => 0x4b }
    "tba" { Implied => 0x7b }
    "tsy" { Implied => 0x0b }
    "tys" { Implied => 0x2b }
    "tza" { Implied => 0x6b }
}

pub(crate) fn is_long_branch(name: &str) -> bool {
    extra(name, AddrMode::Relative).is_some()
}
pub(crate) fn prefix(cpu: Cpu, name: &str, mode: AddrMode) -> &'static [u8] {
    if cpu != Cpu::Mega {
        return &[];
    }
    let quad = name.ends_with('q') && !matches!(name, "beq" | "lbeq");
    let long = matches!(mode, AddrMode::Long | AddrMode::LongZ);
    match (quad, long) {
        (true, true) => &[0x42, 0x42, 0xea],
        (true, false) => &[0x42, 0x42],
        (false, true) => &[0xea],
        _ => &[],
    }
}
