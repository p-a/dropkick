/// Binary file templates for `LoadBinary(filename, template)`.
#[derive(Debug, Clone)]
pub struct BinaryData {
    pub bytes: Vec<u8>,
    pub template: BinaryTemplate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BinaryTemplate {
    Raw,
    C64File,
    Koala,
    Custom(Vec<(String, usize, usize)>),
}

impl BinaryData {
    pub fn raw(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            template: BinaryTemplate::Raw,
        }
    }

    pub fn with_template(bytes: Vec<u8>, template_str: &str) -> Result<Self, String> {
        let trimmed = template_str.trim();
        if trimmed.eq_ignore_ascii_case("BF_KOALA")
            || trimmed
                == "C64FILE, Bitmap=$0000, ScreenRam=$1f40, ColorRam=$2328, BackgroundColor=$2710"
        {
            return Ok(Self {
                bytes,
                template: BinaryTemplate::Koala,
            });
        }
        if trimmed.eq_ignore_ascii_case("BF_C64FILE") || trimmed.eq_ignore_ascii_case("C64FILE") {
            return Ok(Self {
                bytes,
                template: BinaryTemplate::C64File,
            });
        }
        // Parse generic KickAss template string: "[C64FILE,] Field1=$xxxx, Field2=$yyyy, ..."
        let mut is_c64 = false;
        let mut entries: Vec<(String, usize)> = Vec::new();
        for part in trimmed.split(',') {
            let p = part.trim();
            if p.is_empty() {
                continue;
            }
            if p.eq_ignore_ascii_case("C64FILE") {
                is_c64 = true;
                continue;
            }
            if let Some((name, val)) = p.split_once('=') {
                let off = parse_template_num(val.trim())?;
                entries.push((name.trim().to_string(), off));
            }
        }
        let base_off = if is_c64 { 2 } else { 0 };
        let data_len = bytes.len().saturating_sub(base_off);
        let mut sections = Vec::new();
        for i in 0..entries.len() {
            let (ref name, start) = entries[i];
            let end = if i + 1 < entries.len() {
                entries[i + 1].1
            } else {
                data_len
            };
            sections.push((name.clone(), base_off + start, end.saturating_sub(start)));
        }
        Ok(Self {
            bytes,
            template: BinaryTemplate::Custom(sections),
        })
    }

    pub fn payload(&self) -> &[u8] {
        match self.template {
            BinaryTemplate::C64File | BinaryTemplate::Koala => {
                if self.bytes.len() >= 2 {
                    &self.bytes[2..]
                } else {
                    &[]
                }
            }
            _ => &self.bytes,
        }
    }

    pub fn get_u8(&self, idx: usize) -> Option<u8> {
        self.payload().get(idx).copied()
    }

    pub fn get_size(&self) -> usize {
        self.payload().len()
    }

    /// Look up a named template section `(offset_into_bytes, size)`.
    pub fn section(&self, name: &str) -> Option<(usize, usize)> {
        match &self.template {
            BinaryTemplate::Koala => {
                // Standard Koala Painter PRG layout (after 2-byte load address):
                // Bitmap: $0000 (8000 bytes = $1f40)
                // ScreenRam: $1f40 (1000 bytes = $03e8)
                // ColorRam: $2328 (1000 bytes = $03e8)
                // BackgroundColor: $2710 (1 byte)
                let base = 2;
                match name {
                    "Bitmap" => Some((base, 0x1f40)),
                    "ScreenRam" => Some((base + 0x1f40, 0x03e8)),
                    "ColorRam" => Some((base + 0x2328, 0x03e8)),
                    "BackgroundColor" => Some((base + 0x2710, 1)),
                    _ => None,
                }
            }
            BinaryTemplate::Custom(sections) => sections
                .iter()
                .find(|(n, _, _)| n == name)
                .map(|(_, off, sz)| (*off, *sz)),
            _ => None,
        }
    }
}

fn parse_template_num(s: &str) -> Result<usize, String> {
    if let Some(hex) = s.strip_prefix('$') {
        usize::from_str_radix(hex, 16).map_err(|_| format!("Invalid hex in template: {s}"))
    } else if let Some(bin) = s.strip_prefix('%') {
        usize::from_str_radix(bin, 2).map_err(|_| format!("Invalid bin in template: {s}"))
    } else {
        s.parse::<usize>()
            .map_err(|_| format!("Invalid number in template: {s}"))
    }
}
