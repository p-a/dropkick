/// PSID/RSID file parser (C64 SID music format specification).
#[derive(Debug, Clone)]
pub struct SidData {
    pub header: String,
    pub version: u16,
    pub data_offset: u16,
    pub location: u16,
    pub init: u16,
    pub play: u16,
    pub songs: u16,
    pub start_song: u16,
    pub speed: u32,
    pub name: String,
    pub author: String,
    pub copyright: String,
    pub flags: u16,
    pub startpage: u8,
    pub pagelength: u8,
    pub data: Vec<u8>,
}

impl SidData {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 0x76 {
            return Err("SID file too short".into());
        }
        let header = String::from_utf8_lossy(&bytes[0..4]).into_owned();
        if header != "PSID" && header != "RSID" {
            return Err(format!("Unsupported SID header: {header}"));
        }
        let be16 = |off: usize| u16::from_be_bytes([bytes[off], bytes[off + 1]]);
        let be32 = |off: usize| {
            u32::from_be_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
        };

        let version = be16(0x04);
        let data_offset = be16(0x06);
        let mut location = be16(0x08);
        let init = be16(0x0A);
        let play = be16(0x0C);
        let songs = be16(0x0E);
        let start_song = be16(0x10);
        let speed = be32(0x12);

        let read_zstr = |off: usize, len: usize| -> String {
            let slice = &bytes[off..off + len];
            let end = slice.iter().position(|&b| b == 0).unwrap_or(len);
            slice[..end].iter().map(|&b| b as char).collect()
        };

        let name = read_zstr(0x16, 32);
        let author = read_zstr(0x36, 32);
        let copyright = read_zstr(0x56, 32);

        let (flags, startpage, pagelength) = if version >= 2 && bytes.len() >= 0x7C {
            (be16(0x76), bytes[0x78], bytes[0x79])
        } else {
            (0, 0, 0)
        };

        let mut start = data_offset as usize;
        if start > bytes.len() {
            return Err("SID data offset past end of file".into());
        }

        // Per PSID/RSID spec: if loadAddress == 0, first two bytes of data are little-endian load address
        if location == 0 {
            if start + 2 > bytes.len() {
                return Err("SID missing embedded load address".into());
            }
            location = u16::from_le_bytes([bytes[start], bytes[start + 1]]);
            start += 2;
        }

        let data = bytes[start..].to_vec();

        Ok(Self {
            header,
            version,
            data_offset,
            location,
            init,
            play,
            songs,
            start_song,
            speed,
            name,
            author,
            copyright,
            flags,
            startpage,
            pagelength,
            data,
        })
    }
}
