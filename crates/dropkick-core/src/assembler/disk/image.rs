//! Logical sector allocation, directory chains and block availability maps.
use super::{label, sectors, Disk, Entry, Format, BAM};

pub(super) struct Image {
    pub(super) bytes: Vec<u8>,
    tracks: usize,
    format: Format,
    track: usize,
    sector: usize,
    store_in_dir: bool,
    visible: usize,
}

impl Image {
    pub(super) fn new(disk: &Disk) -> Result<Self, String> {
        let tracks = disk.tracks;
        let format = disk.format;
        let mut image = Self {
            bytes: vec![0; format.offset(tracks + 1, 0)],
            tracks,
            format,
            track: 1,
            sector: 0,
            store_in_dir: disk.store_in_dir,
            visible: 0,
        };
        if format == Format::D81 {
            image.init_d81(disk);
        } else {
            image.init_d64(disk);
        }
        let (track, first) = format.directory();
        let visible = disk.entries.iter().filter(|e| !e.hide).count();
        let dirs = visible.div_ceil(8);
        if dirs > format.sectors(track) - first {
            return Err("Disk directory full".into());
        }
        // 5.25 reserves the next directory sector when the last one
        // is exactly full, without linking it until another entry exists.
        let reserved = if format == Format::D81 {
            dirs.max(1)
        } else {
            (visible / 8 + 1).min(format.sectors(track) - first)
        };
        for i in 0..first + reserved {
            image.reserve(track, i);
        }
        let linked = if format == Format::D81 {
            dirs.max(1)
        } else {
            dirs
        };
        for i in first..first + linked {
            let pos = format.offset(track, i);
            image.bytes[pos..pos + 2].copy_from_slice(&if i + 1 == first + linked {
                [0, 255]
            } else {
                [track as u8, i as u8 + 1]
            });
        }
        Ok(image)
    }

    fn init_d64(&mut self, disk: &Disk) {
        self.bytes[BAM..BAM + 4].copy_from_slice(&[18, 1, 65, 0]);
        label(&mut self.bytes[BAM + 144..BAM + 171], "");
        label(&mut self.bytes[BAM + 144..BAM + 160], &disk.title);
        label(&mut self.bytes[BAM + 162..BAM + 167], &disk.id);
        for t in 1..=self.tracks {
            let pos = self.bam(t);
            self.bytes[pos..pos + 4].copy_from_slice(
                &((((1u32 << sectors(t)) - 1) << 8) | sectors(t) as u32).to_le_bytes(),
            );
        }
    }

    fn init_d81(&mut self, disk: &Disk) {
        // Track 40 contains the header, two BAM sectors and directory.
        let header = self.format.offset(40, 0);
        let h = &mut self.bytes[header..header + 256];
        h[..4].copy_from_slice(&[40, 3, b'D', 0]);
        h[4..29].fill(0xa0);
        label(&mut h[4..20], &disk.title);
        label(&mut h[22..24], &disk.id);
        h[25..27].copy_from_slice(b"3D");
        let id = [h[22], h[23]];
        for (s, next) in [(1, [40, 2]), (2, [0, 255])] {
            let pos = self.format.offset(40, s);
            let block = &mut self.bytes[pos..pos + 256];
            block[..2].copy_from_slice(&next);
            block[2..7].copy_from_slice(&[0x44, 0xbb, id[0], id[1], 0xc0]);
            for entry in block[16..].as_chunks_mut::<6>().0 {
                entry[0] = 40;
                entry[1..].fill(255);
            }
        }
    }

    fn bam(&self, t: usize) -> usize {
        if self.format == Format::D81 {
            self.format.offset(40, 1 + (t - 1) / 40) + 16 + ((t - 1) % 40) * 6
        } else if t <= 35 {
            BAM + t * 4
        } else {
            let extra = if self.format == Format::Dolphin {
                196
            } else {
                176
            };
            BAM + extra + (t - 36) * 4
        }
    }
    fn reserve(&mut self, t: usize, s: usize) -> bool {
        let pos = self.bam(t);
        let mask = 1 << (s % 8);
        let byte = &mut self.bytes[pos + 1 + s / 8];
        if *byte & mask == 0 {
            return false;
        }
        *byte &= !mask;
        self.bytes[pos] -= 1;
        true
    }
    fn allocate(&mut self, step: usize) -> Result<[u8; 2], String> {
        while self.track <= self.tracks {
            let t = self.track;
            let count = self.format.sectors(t);
            if t != self.format.directory().0 || self.store_in_dir {
                for n in 0..count {
                    let s = (self.sector + n) % count;
                    if self.reserve(t, s) {
                        self.sector = (s + step % count) % count;
                        return Ok([t as u8, s as u8]);
                    }
                }
            }
            self.track += 1;
            self.sector = 0;
        }
        Err("Disk full".into())
    }
    pub(super) fn write(
        &mut self,
        entry: &Entry,
        data: &[u8],
        no_split: bool,
    ) -> Result<[u8; 2], String> {
        let count = data.len().div_ceil(254);
        // 5.25 marks the first unused sector for an empty initial entry.
        let (dir, first) = self.format.directory();
        if count == 0 && self.format != Format::D81 && self.track == 1 && self.bytes[BAM + 4] == 21
        {
            self.bytes[1] = 1;
        }
        if no_split
            && self.track < dir
            && count
                > (self.track..dir)
                    .map(|t| self.bytes[self.bam(t)] as usize)
                    .sum()
        {
            self.track = dir + 1;
            self.sector = 0;
        }
        let mut start = [0; 2];
        let mut last = None;
        for payload in data.chunks(254) {
            let sector = self.allocate(entry.interleave)?;
            if let Some(prev) = last {
                self.bytes[prev..prev + 2].copy_from_slice(&sector);
            } else {
                start = sector;
            }
            let pos = self.format.offset(sector[0].into(), sector[1].into());
            self.bytes[pos + 1] = (payload.len() + 1) as u8;
            self.bytes[pos + 2..pos + 2 + payload.len()].copy_from_slice(payload);
            last = Some(pos);
        }
        if !entry.hide {
            let pos = self.format.offset(dir, first + self.visible / 8) + (self.visible % 8) * 32;
            self.visible += 1;
            self.bytes[pos + 2] = entry.kind;
            self.bytes[pos + 3..pos + 5].copy_from_slice(&start);
            label(&mut self.bytes[pos + 5..pos + 21], &entry.name);
            self.bytes[pos + 30..pos + 32].copy_from_slice(&(count as u16).to_le_bytes());
        }
        Ok(start)
    }
}
