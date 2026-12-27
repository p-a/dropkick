#[path = "encoding_table.rs"]
mod table;

/// Text encoding modes supported by `.encoding "..."`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextEncoding {
    #[default]
    ScreencodeMixed,
    ScreencodeUpper,
    PetsciiMixed,
    PetsciiUpper,
    Ascii,
}

impl TextEncoding {
    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "screencode_mixed" => Some(Self::ScreencodeMixed),
            "screencode_upper" => Some(Self::ScreencodeUpper),
            "petscii_mixed" => Some(Self::PetsciiMixed),
            "petscii_upper" => Some(Self::PetsciiUpper),
            "ascii" => Some(Self::Ascii),
            _ => None,
        }
    }

    pub fn encode_char(self, ch: char) -> u8 {
        self.encode_unit(ch.encode_utf16(&mut [0; 2])[0])
    }

    pub fn encode_unit(self, unit: u16) -> u8 {
        let column = match self {
            Self::Ascii => 0,
            Self::PetsciiUpper => 1,
            Self::PetsciiMixed => 2,
            Self::ScreencodeUpper => 3,
            Self::ScreencodeMixed => 4,
        };
        table::codes(unit)[column]
    }

    pub fn encode_str(self, s: &str) -> Vec<u8> {
        s.encode_utf16().map(|c| self.encode_unit(c)).collect()
    }
}

#[test]
fn all_utf16_units_match_525() {
    // Rolling checksums of the five reference byte streams from check_encodings.py.
    for (name, expected) in [
        ("ascii", 0xfe224b6387008000),
        ("petscii_upper", 0x33a0df7e1a15cc65),
        ("petscii_mixed", 0x76c088ba43ebc3cf),
        ("screencode_upper", 0x22806c7958f80826),
        ("screencode_mixed", 0xfef404615b9ae650),
    ] {
        let encoding = TextEncoding::from_name(name).unwrap();
        let actual = (0..=u16::MAX).fold(0u64, |sum, unit| {
            sum.wrapping_mul(31)
                .wrapping_add(encoding.encode_unit(unit) as u64)
        });
        assert_eq!(actual, expected, "{name}");
    }
}
