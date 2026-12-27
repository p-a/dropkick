//! 6502 / 6510 instruction and addressing metadata.

// Operand width, fixed CmdArgument code and opcode constant suffix. The
// accumulator shares the implied opcode and has no separate script constant.
macro_rules! address_modes {
    ($($mode:ident => ($size:literal $(, $code:literal, $suffix:literal)?)),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum AddrMode { $($mode),+ }

        impl AddrMode {
            pub const ALL: &'static [Self] = &[$(Self::$mode),+];

            pub const fn operand_size(self) -> usize {
                match self { $(Self::$mode => $size,)+ }
            }

            pub const fn instruction_size(self) -> usize { 1 + self.operand_size() }

            const fn fixed_tag(self) -> i64 {
                match self {
                    $($(Self::$mode => $code,)?)+
                    Self::Accumulator => 0,
                }
            }

            fn from_fixed_tag(tag:i64) -> Option<Self> {
                match tag {
                    $($($code => Some(Self::$mode),)?)+
                    _ => None,
                }
            }

            const CONSTANTS: &'static [(Self,&'static str)] = &[
                $($((Self::$mode, $suffix),)?)+
            ];
        }
    };
}

address_modes! {
    Implied     => (0, 0, ""),
    Accumulator => (0),
    Immediate   => (1, 1, "_IMM"),
    ZeroPage    => (1, 2, "_ZP"),
    ZeroPageX   => (1, 3, "_ZPX"),
    ZeroPageY   => (1, 4, "_ZPY"),
    Absolute    => (2, 7, "_ABS"),
    AbsoluteX   => (2, 8, "_ABSX"),
    AbsoluteY   => (2, 9, "_ABSY"),
    Indirect    => (2, 10, "_IND"),
    IndirectX   => (1, 5, "_IZPX"),
    IndirectY   => (1, 6, "_IZPY"),
    Relative    => (1, 11, "_REL"),
    ZeroPageIndirect => (1, 12, "_IZP"),
    ZeroPageRelative => (2, 13, "_ZPREL"),
    AbsoluteIndirectX => (2, 14, "_INDX"),
    IndirectZ => (1, 15, "_IZ"),
    StackY => (1, 16, "_SPY"),
    LongZ => (1,17,"_LONGZ"),
    Long => (1,18,"_LONG"),
}

// Parsed operands can still need sizing. In particular (addr,x) has tag -5
// while an explicitly constructed AT_IZEROPAGEX argument has fixed tag 5.
macro_rules! operands {
    ($($kind:ident => $tag:literal $(as $constant:ident)?),+ $(,)?
     ; $($fixed:ident => $mode:ident),+ $(,)?) => {
        pub mod at {
            $($(pub const $constant:i64 = $tag;)?)+
            $(pub const $fixed:i64 = super::AddrMode::$mode.fixed_tag();)+
            // Retained for Rust callers. This has no named 5.25 script constant.
            pub const ABSOLUTE_IMMEDIATE:i64 = 8;
            pub(crate) const CONSTANTS: &[(&str,i64)] = &[
                $($((concat!("AT_",stringify!($constant)), $constant),)?)+
                $((concat!("AT_",stringify!($fixed)), $fixed),)+
            ];
        }

        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        pub(crate) enum OperandType { $($kind,)+ Fixed(AddrMode), Other }

        impl OperandType {
            pub(crate) fn from_script(tag:i64) -> Self {
                match tag {
                    $($tag => Self::$kind,)+
                    _ => AddrMode::from_fixed_tag(tag).map_or(Self::Other,Self::Fixed),
                }
            }

            pub(crate) fn script_tag(self) -> i64 {
                match self {
                    $(Self::$kind => $tag,)+
                    Self::Fixed(mode) => mode.fixed_tag(),
                    Self::Other => unreachable!("only parsed operands produce tags"),
                }
            }
        }
    };
}

operands! {
    None => 0 as NONE,
    Immediate => 1 as IMMEDIATE,
    Absolute => -1 as ABSOLUTE,
    AbsoluteX => -2 as ABSOLUTEX,
    AbsoluteY => -3 as ABSOLUTEY,
    Indirect => -4 as INDIRECT,
    IndirectX => -5,
    IndirectY => 6 as IZEROPAGEY;
    ZEROPAGE => ZeroPage,
    IZEROPAGEX => IndirectX,
}

impl OperandType {
    // These are display names, including the star on automatically sized operands.
    pub(crate) fn display_name(self) -> &'static str {
        use AddrMode as M;
        match self {
            Self::None | Self::Fixed(M::Implied | M::Accumulator) => "NONE",
            Self::Immediate | Self::Fixed(M::Immediate) => "IMMEDIATE",
            Self::Absolute => "*ABSOLUTE",
            Self::AbsoluteX => "*ABSOLUTEX",
            Self::AbsoluteY => "*ABSOLUTEY",
            Self::Indirect => "*INDIRECT",
            Self::IndirectX => "*INDIRECTX",
            Self::IndirectY | Self::Fixed(M::IndirectY) => "IZEROPAGEY",
            Self::Fixed(M::ZeroPage) => "ZEROPAGE",
            Self::Fixed(M::ZeroPageX) => "ZEROPAGEX",
            Self::Fixed(M::ZeroPageY) => "ZEROPAGEY",
            Self::Fixed(M::IndirectX) => "IZEROPAGEX",
            Self::Fixed(M::Absolute) => "ABSOLUTE",
            Self::Fixed(M::AbsoluteX) => "ABSOLUTEX",
            Self::Fixed(M::AbsoluteY) => "ABSOLUTEY",
            Self::Fixed(M::Indirect) => "INDIRECT",
            Self::Fixed(M::Relative) => "RELATIVE",
            Self::Fixed(M::ZeroPageIndirect) => "IZEROPAGE",
            Self::Fixed(M::ZeroPageRelative) => "ZPRELATIVE",
            Self::Fixed(M::AbsoluteIndirectX) => "INDIRECTX",
            Self::Fixed(M::IndirectZ) => "INDIRECTZ",
            Self::Fixed(M::StackY) => "STACKY",
            Self::Fixed(M::LongZ) => "LONGZ",
            Self::Fixed(M::Long) => "LONG",
            Self::Other => "UNKNOWN",
        }
    }
}

/// Optional explicit size/mode suffix like `lda.zp`, `lda.abs`, `lda.absx`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForceMode {
    Zp,
    Abs,
    Imm,
    Indexed(AddrMode),
}

pub(crate) fn force_mode(ext: &str) -> Option<ForceMode> {
    match ext.to_ascii_lowercase().as_str() {
        "z" | "zp" => Some(ForceMode::Zp),
        "abs" | "a" => Some(ForceMode::Abs),
        "zpx" => Some(ForceMode::Indexed(AddrMode::ZeroPageX)),
        "zpy" => Some(ForceMode::Indexed(AddrMode::ZeroPageY)),
        "absx" => Some(ForceMode::Indexed(AddrMode::AbsoluteX)),
        "absy" => Some(ForceMode::Indexed(AddrMode::AbsoluteY)),
        "imm" | "im" => Some(ForceMode::Imm),
        _ => None,
    }
}

pub fn split_mnemonic(raw: &str) -> (String, Option<ForceMode>) {
    let lower = raw.to_ascii_lowercase();
    if let Some((m, ext)) = lower.split_once('.') {
        let fm = force_mode(ext);
        if fm.is_some() {
            return (m.to_string(), fm);
        }
    }
    (lower, None)
}

// Keep aliases in one arm so they share all addressing modes. Expand to matches
// rather than searching the table for each token and each emitted instruction.
macro_rules! instructions {
    (@illegal illegal) => { true };
    (@illegal) => { false };
    ($( $($flag:ident)? [$first:literal $(, $alias:literal)*] { $($mode:ident => $opcode:literal),+ } )+) => {
        const MNEMONICS: &[&str] = &[$($first, $($alias,)*)+];

        // Enumerate the actual declaration, including aliases and newly added
        // modes, without using it to generate expected bytes or test inputs.
        #[cfg(test)]
        fn supported_forms() -> std::collections::BTreeSet<String> {
            let mut forms = std::collections::BTreeSet::new();
            $(
                for name in [$first, $($alias,)*] {
                    for mode in [$(stringify!($mode),)+] {
                        forms.insert(format!("{name} {mode}"));
                    }
                }
            )+
            forms
        }

        // 5.25 uses a fixed 6510 table even when another CPU is selected.
        pub(crate) fn command_size(opcode: i32) -> i32 {
            const SIZES: [i32; 256] = {
                let mut sizes = [-1; 256];
                $($(sizes[$opcode] = AddrMode::$mode.instruction_size() as i32;)+)+
                sizes[0x02] = -1; // JAM is absent
                sizes[0x2b] = sizes[0x0b]; // alternate ANC
                sizes[0xeb] = sizes[0xe9]; // alternate SBC
                sizes
            };
            SIZES.get(opcode as usize).copied().unwrap_or(-1)
        }

        pub fn is_mnemonic(name: &str) -> bool {
            let (base, _) = split_mnemonic(name);
            matches!(base.as_str(), $($first $(| $alias)*)|+)
        }

        fn is_illegal(mnemonic:&str)->bool{
            match mnemonic {
                $($first $(| $alias)* => instructions!(@illegal $($flag)?),)+
                _=>false,
            }
        }

        pub fn lookup_opcode(mnemonic: &str, mode: AddrMode) -> Option<u8> {
            match mnemonic {
                $($first $(| $alias)* => match mode {
                    $(AddrMode::$mode => Some($opcode),)+
                    _ => None,
                },)+
                _ => None,
            }
        }
    };
}

instructions! {
    ["adc"] {
        Immediate => 0x69,
        ZeroPage => 0x65,
        ZeroPageX => 0x75,
        Absolute => 0x6D,
        AbsoluteX => 0x7D,
        AbsoluteY => 0x79,
        IndirectX => 0x61,
        IndirectY => 0x71
    }
    ["and"] {
        Immediate => 0x29,
        ZeroPage => 0x25,
        ZeroPageX => 0x35,
        Absolute => 0x2D,
        AbsoluteX => 0x3D,
        AbsoluteY => 0x39,
        IndirectX => 0x21,
        IndirectY => 0x31
    }
    ["asl"] {
        Implied => 0x0A,
        Accumulator => 0x0A,
        ZeroPage => 0x06,
        ZeroPageX => 0x16,
        Absolute => 0x0E,
        AbsoluteX => 0x1E
    }
    ["bcc"] { Relative => 0x90 }
    ["bcs"] { Relative => 0xB0 }
    ["beq"] { Relative => 0xF0 }
    ["bit"] { ZeroPage => 0x24, Absolute => 0x2C }
    ["bmi"] { Relative => 0x30 }
    ["bne"] { Relative => 0xD0 }
    ["bpl"] { Relative => 0x10 }
    ["brk"] { Implied => 0x00 }
    ["clc"] { Implied => 0x18 }
    ["cld"] { Implied => 0xD8 }
    ["cli"] { Implied => 0x58 }
    ["clv"] { Implied => 0xB8 }
    ["cmp"] {
        Immediate => 0xC9,
        ZeroPage => 0xC5,
        ZeroPageX => 0xD5,
        Absolute => 0xCD,
        AbsoluteX => 0xDD,
        AbsoluteY => 0xD9,
        IndirectX => 0xC1,
        IndirectY => 0xD1
    }
    ["cpx"] { Immediate => 0xE0, ZeroPage => 0xE4, Absolute => 0xEC }
    ["cpy"] { Immediate => 0xC0, ZeroPage => 0xC4, Absolute => 0xCC }
    ["dec"] { ZeroPage => 0xC6, ZeroPageX => 0xD6, Absolute => 0xCE, AbsoluteX => 0xDE }
    ["dex"] { Implied => 0xCA }
    ["dey"] { Implied => 0x88 }
    ["eor"] {
        Immediate => 0x49,
        ZeroPage => 0x45,
        ZeroPageX => 0x55,
        Absolute => 0x4D,
        AbsoluteX => 0x5D,
        AbsoluteY => 0x59,
        IndirectX => 0x41,
        IndirectY => 0x51
    }
    ["inc"] { ZeroPage => 0xE6, ZeroPageX => 0xF6, Absolute => 0xEE, AbsoluteX => 0xFE }
    ["inx"] { Implied => 0xE8 }
    ["iny"] { Implied => 0xC8 }
    ["jmp"] { Absolute => 0x4C, Indirect => 0x6C }
    ["jsr"] { Absolute => 0x20 }
    ["lda"] {
        Immediate => 0xA9,
        ZeroPage => 0xA5,
        ZeroPageX => 0xB5,
        Absolute => 0xAD,
        AbsoluteX => 0xBD,
        AbsoluteY => 0xB9,
        IndirectX => 0xA1,
        IndirectY => 0xB1
    }
    ["ldx"] {
        Immediate => 0xA2,
        ZeroPage => 0xA6,
        ZeroPageY => 0xB6,
        Absolute => 0xAE,
        AbsoluteY => 0xBE
    }
    ["ldy"] {
        Immediate => 0xA0,
        ZeroPage => 0xA4,
        ZeroPageX => 0xB4,
        Absolute => 0xAC,
        AbsoluteX => 0xBC
    }
    ["lsr"] {
        Implied => 0x4A,
        Accumulator => 0x4A,
        ZeroPage => 0x46,
        ZeroPageX => 0x56,
        Absolute => 0x4E,
        AbsoluteX => 0x5E
    }
    ["nop"] {
        Implied => 0xEA,
        Immediate => 0x80,
        ZeroPage => 0x04,
        ZeroPageX => 0x14,
        Absolute => 0x0C,
        AbsoluteX => 0x1C
    }
    ["ora"] {
        Immediate => 0x09,
        ZeroPage => 0x05,
        ZeroPageX => 0x15,
        Absolute => 0x0D,
        AbsoluteX => 0x1D,
        AbsoluteY => 0x19,
        IndirectX => 0x01,
        IndirectY => 0x11
    }
    ["pha"] { Implied => 0x48 }
    ["php"] { Implied => 0x08 }
    ["pla"] { Implied => 0x68 }
    ["plp"] { Implied => 0x28 }
    ["rol"] {
        Implied => 0x2A,
        Accumulator => 0x2A,
        ZeroPage => 0x26,
        ZeroPageX => 0x36,
        Absolute => 0x2E,
        AbsoluteX => 0x3E
    }
    ["ror"] {
        Implied => 0x6A,
        Accumulator => 0x6A,
        ZeroPage => 0x66,
        ZeroPageX => 0x76,
        Absolute => 0x6E,
        AbsoluteX => 0x7E
    }
    ["rti"] { Implied => 0x40 }
    ["rts"] { Implied => 0x60 }
    ["sbc"] {
        Immediate => 0xE9,
        ZeroPage => 0xE5,
        ZeroPageX => 0xF5,
        Absolute => 0xED,
        AbsoluteX => 0xFD,
        AbsoluteY => 0xF9,
        IndirectX => 0xE1,
        IndirectY => 0xF1
    }
    ["sec"] { Implied => 0x38 }
    ["sed"] { Implied => 0xF8 }
    ["sei"] { Implied => 0x78 }
    ["sta"] {
        ZeroPage => 0x85,
        ZeroPageX => 0x95,
        Absolute => 0x8D,
        AbsoluteX => 0x9D,
        AbsoluteY => 0x99,
        IndirectX => 0x81,
        IndirectY => 0x91
    }
    ["stx"] { ZeroPage => 0x86, ZeroPageY => 0x96, Absolute => 0x8E }
    ["sty"] { ZeroPage => 0x84, ZeroPageX => 0x94, Absolute => 0x8C }
    ["tax"] { Implied => 0xAA }
    ["tay"] { Implied => 0xA8 }
    ["tsx"] { Implied => 0xBA }
    ["txa"] { Implied => 0x8A }
    ["txs"] { Implied => 0x9A }
    ["tya"] { Implied => 0x98 }
    // Undocumented 6510 instructions
    illegal ["slo"] {
        ZeroPage => 0x07,
        ZeroPageX => 0x17,
        Absolute => 0x0F,
        AbsoluteX => 0x1F,
        AbsoluteY => 0x1B,
        IndirectX => 0x03,
        IndirectY => 0x13
    }
    illegal ["rla"] {
        ZeroPage => 0x27,
        ZeroPageX => 0x37,
        Absolute => 0x2F,
        AbsoluteX => 0x3F,
        AbsoluteY => 0x3B,
        IndirectX => 0x23,
        IndirectY => 0x33
    }
    illegal ["sre"] {
        ZeroPage => 0x47,
        ZeroPageX => 0x57,
        Absolute => 0x4F,
        AbsoluteX => 0x5F,
        AbsoluteY => 0x5B,
        IndirectX => 0x43,
        IndirectY => 0x53
    }
    illegal ["rra"] {
        ZeroPage => 0x67,
        ZeroPageX => 0x77,
        Absolute => 0x6F,
        AbsoluteX => 0x7F,
        AbsoluteY => 0x7B,
        IndirectX => 0x63,
        IndirectY => 0x73
    }
    illegal ["sax"] { ZeroPage => 0x87, ZeroPageY => 0x97, Absolute => 0x8F, IndirectX => 0x83 }
    illegal ["lax"] {
        Immediate => 0xAB,
        ZeroPage => 0xA7,
        ZeroPageY => 0xB7,
        Absolute => 0xAF,
        AbsoluteY => 0xBF,
        IndirectX => 0xA3,
        IndirectY => 0xB3
    }
    illegal ["dcp"] {
        ZeroPage => 0xC7,
        ZeroPageX => 0xD7,
        Absolute => 0xCF,
        AbsoluteX => 0xDF,
        AbsoluteY => 0xDB,
        IndirectX => 0xC3,
        IndirectY => 0xD3
    }
    illegal ["isc", "isb"] {
        ZeroPage => 0xE7,
        ZeroPageX => 0xF7,
        Absolute => 0xEF,
        AbsoluteX => 0xFF,
        AbsoluteY => 0xFB,
        IndirectX => 0xE3,
        IndirectY => 0xF3
    }
    illegal ["anc"] { Immediate => 0x0B }
    illegal ["alr", "asr"] { Immediate => 0x4B }
    illegal ["arr"] { Immediate => 0x6B }
    illegal ["axs", "sbx"] { Immediate => 0xCB }
    illegal ["las"] { AbsoluteY => 0xBB }
    illegal ["ahx", "sha"] { AbsoluteY => 0x9F, IndirectY => 0x93 }
    illegal ["shx"] { AbsoluteY => 0x9E }
    illegal ["shy"] { AbsoluteX => 0x9C }
    illegal ["tas", "shs"] { AbsoluteY => 0x9B }
    illegal ["xaa", "ane"] { Immediate => 0x8B }
    illegal ["kil", "jam"] { Implied => 0x02 }
    ["bvc"] { Relative => 0x50 }
    ["bvs"] { Relative => 0x70 }
}

pub fn is_branch(mnemonic: &str) -> bool {
    lookup_opcode(mnemonic, AddrMode::Relative).is_some()
}

/// Generate KickAssembler built-in 6502/6510 opcode constants (`LDA_IMM`, `JSR_ABS`, `BIT_ABS`, `RTS`, ...).
pub fn builtin_opcode_constants() -> Vec<(String, u8)> {
    let mut out = Vec::new();
    for &m in MNEMONICS {
        let upper = m.to_ascii_uppercase();
        for &(mode, suffix) in AddrMode::CONSTANTS {
            if let Some(op) = lookup_opcode(m, mode) {
                out.push((format!("{upper}{suffix}"), op));
            }
        }
    }
    out
}

#[test]
fn every_instruction_form_has_a_recorded_case() {
    use std::collections::{BTreeMap, BTreeSet};

    let mut cases = BTreeMap::new();
    for case in include_str!("../tests/generated_cases.txt")
        .split("\n=== ")
        .skip(1)
    {
        let (name, body) = case.split_once('\n').unwrap();
        assert!(cases.insert(name, body).is_none(), "Duplicate case {name}");
    }

    let mut covered = BTreeSet::new();
    for row in include_str!("../tests/instruction_matrix.txt").lines() {
        if row.is_empty() || row.starts_with('#') {
            continue;
        }
        let mut fields = row.split_whitespace();
        let mode = fields.next().unwrap();
        let operand = fields.next().unwrap();
        for name in fields {
            let form = format!("{name} {mode}");
            let source = if operand == "-" {
                name.to_string()
            } else {
                format!("{name} {operand}")
            };
            let prefix = format!("*=$1000\n{source}\n--> prg: 0010");
            assert!(
                cases
                    .get(form.as_str())
                    .is_some_and(|body| body.starts_with(&prefix)),
                "Missing or stale fixture for {form}. Run check_generated.py with --record"
            );
            assert!(
                covered.insert(form.clone()),
                "Duplicate instruction matrix entry {form}"
            );
        }
    }

    for &mode in AddrMode::ALL {
        assert_eq!(
            AddrMode::from_fixed_tag(mode.fixed_tag()),
            Some(if mode == AddrMode::Accumulator {
                AddrMode::Implied
            } else {
                mode
            })
        );
        // The default instruction matrix covers the 6510. CMOS-only forms
        // have their own reference programs in compat_cases.txt.
        if matches!(
            mode,
            AddrMode::ZeroPageIndirect
                | AddrMode::ZeroPageRelative
                | AddrMode::AbsoluteIndirectX
                | AddrMode::IndirectZ
                | AddrMode::StackY
                | AddrMode::LongZ
                | AddrMode::Long
        ) {
            continue;
        }
        let suffix = format!(" {mode:?}");
        let mut examples = covered
            .iter()
            .filter(|form| form.ends_with(&suffix))
            .peekable();
        assert!(
            examples.peek().is_some(),
            "No compatibility example for {mode:?}"
        );
        for form in examples {
            let bytes = cases[form.as_str()]
                .split_once("--> prg: 0010")
                .unwrap()
                .1
                .split_whitespace()
                .next()
                .unwrap();
            assert_eq!(
                bytes.len(),
                2 * mode.instruction_size(),
                "Incorrect size for {form}"
            );
        }
    }

    let supported = supported_forms();
    assert!(
        supported == covered,
        "Update instruction_matrix.txt. Missing {:?}, unsupported {:?}",
        supported.difference(&covered).collect::<Vec<_>>(),
        covered.difference(&supported).collect::<Vec<_>>()
    );
}

pub(crate) mod mega;
/// CPU selection is local to an assembly pass. The public opcode table and
/// script constants always describe the default 6510.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cpu {
    #[default]
    Mos6502,
    Legal6502,
    Cmos65c02,
    Dtv,
    Mega,
}

pub(crate) fn bit_branch(name: &str) -> Option<u8> {
    let [b'b', b'b', kind, bit @ b'0'..=b'7'] = *name.as_bytes() else {
        return None;
    };
    Some(
        match kind {
            b'r' => 0x0f,
            b's' => 0x8f,
            _ => return None,
        } + ((bit - b'0') << 4),
    )
}

impl Cpu {
    pub fn recognizes(self, name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        if self == Self::Dtv {
            return is_mnemonic(&lower) || matches!(lower.as_str(), "bra" | "sac" | "sir");
        }
        if self == Self::Mega {
            return mega::recognizes(&lower)
                || (!matches!(lower.as_str(), "wai" | "stp") && Cpu::Cmos65c02.recognizes(&lower));
        }
        if self == Self::Cmos65c02
            && (bit_branch(&lower).is_some()
                || matches!(
                    lower.as_str(),
                    "bra" | "phx" | "phy" | "plx" | "ply" | "stp" | "wai" | "stz" | "trb" | "tsb"
                )
                || bit_memory(&lower).is_some())
        {
            return true;
        }
        (self == Self::Mos6502 || !is_illegal(&lower)) && is_mnemonic(&lower)
    }

    pub fn opcode(self, name: &str, mode: AddrMode) -> Option<u8> {
        use AddrMode::*;
        if self == Self::Dtv {
            return match (name, mode) {
                ("bra", Relative) => Some(0x12),
                ("sac", Immediate) => Some(0x32),
                ("sir", Immediate) => Some(0x42),
                _ => lookup_opcode(name, mode),
            };
        }
        if self == Self::Mega {
            if let Some(op) = mega::extra(name, mode) {
                return Some(op);
            }
            if mode == ZeroPageIndirect || matches!(name, "asr" | "wai" | "stp") {
                return None;
            }
            return Cpu::Cmos65c02.opcode(name, mode);
        }
        if self != Self::Mos6502 && name == "nop" && mode != Implied {
            return None;
        }
        if self == Self::Cmos65c02 {
            match (name, mode) {
                (_, ZeroPageIndirect) => return indirect_zp(name),
                ("jmp", AbsoluteIndirectX) => return Some(0x7c),
                ("bra", Relative) => return Some(0x80),
                ("inc", Implied) => return Some(0x1a),
                ("dec", Implied) => return Some(0x3a),
                ("phx", Implied) => return Some(0xda),
                ("phy", Implied) => return Some(0x5a),
                ("plx", Implied) => return Some(0xfa),
                ("ply", Implied) => return Some(0x7a),
                ("wai", Implied) => return Some(0xcb),
                ("stp", Implied) => return Some(0xdb),
                ("bit", Immediate) => return Some(0x89),
                ("bit", ZeroPageX) => return Some(0x34),
                ("bit", AbsoluteX) => return Some(0x3c),
                ("stz", ZeroPage) => return Some(0x64),
                ("stz", ZeroPageX) => return Some(0x74),
                ("stz", Absolute) => return Some(0x9c),
                ("stz", AbsoluteX) => return Some(0x9e),
                ("trb", ZeroPage) => return Some(0x14),
                ("trb", Absolute) => return Some(0x1c),
                ("tsb", ZeroPage) => return Some(0x04),
                ("tsb", Absolute) => return Some(0x0c),
                (_, ZeroPage) if bit_memory(name).is_some() => return bit_memory(name),
                _ => {}
            }
        }
        lookup_opcode(name, mode)
    }
}

fn bit_memory(name: &str) -> Option<u8> {
    let [kind, b'm', b'b', bit @ b'0'..=b'7'] = *name.as_bytes() else {
        return None;
    };
    Some(
        match kind {
            b'r' => 0x07,
            b's' => 0x87,
            _ => return None,
        } + ((bit - b'0') << 4),
    )
}

pub(crate) fn indirect_zp(name: &str) -> Option<u8> {
    Some(match name {
        "ora" => 0x12,
        "and" => 0x32,
        "eor" => 0x52,
        "adc" => 0x72,
        "sta" => 0x92,
        "lda" => 0xb2,
        "cmp" => 0xd2,
        "sbc" => 0xf2,
        _ => return None,
    })
}

impl Cpu {
    pub const NAMES: &'static [(&'static str, Self)] = &[
        ("_6502", Self::Mos6502),
        ("_6502NoIllegals", Self::Legal6502),
        ("_65c02", Self::Cmos65c02),
        ("dtv", Self::Dtv),
        ("_45gs02", Self::Mega),
    ];
    pub fn named(name: &str) -> Option<Self> {
        Self::NAMES
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, cpu)| *cpu)
    }
    pub fn mnemonics(self) -> Vec<String> {
        let mut names = MNEMONICS
            .iter()
            .chain(mega::NAMES)
            .chain(&[
                "bra", "sac", "sir", "phx", "phy", "plx", "ply", "stp", "wai", "stz", "trb", "tsb",
            ])
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
        for stem in ["bbr", "bbs", "rmb", "smb"] {
            names.extend((0..8).map(|i| format!("{stem}{i}")));
        }
        names.retain(|name| self.recognizes(name));
        names.sort_unstable();
        names.dedup();
        names
    }
    /// Match the complete encoding, including MEGA65 prefixes and wide branches.
    pub fn encoded_mode(self, name: &str, bytes: &[u8]) -> Option<AddrMode> {
        self.forms(name).into_iter().find_map(|(mode, opcode)| {
            let body = bytes.strip_prefix(mega::prefix(self, name, mode))?;
            let wide =
                self == Cpu::Mega && mode == AddrMode::Relative && mega::is_long_branch(name);
            (body.len() == mode.instruction_size() + usize::from(wide)
                && body.first() == Some(&opcode))
            .then_some(mode)
        })
    }

    pub fn forms(self, name: &str) -> Vec<(AddrMode, u8)> {
        if !self.recognizes(name) {
            return vec![];
        }
        if let Some(op) = bit_branch(name) {
            return vec![(AddrMode::ZeroPageRelative, op)];
        }
        AddrMode::ALL
            .iter()
            .filter_map(|&m| self.opcode(name, m).map(|op| (m, op)))
            .collect()
    }
}

/// Preprocessing and parsing precede CPU selection.
pub(crate) fn supported_mnemonic(s: &str) -> bool {
    is_mnemonic(s)
        || Cpu::Dtv.recognizes(s)
        || Cpu::Mega.recognizes(s)
        || Cpu::Cmos65c02.recognizes(s)
}
