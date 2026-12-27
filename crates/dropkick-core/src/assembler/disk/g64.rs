//! Encode standard 1541 sectors as full GCR tracks, leaving half tracks absent.
use super::{offset, sectors, BAM};

const SLOT: usize = 7928;
const HALF_TRACKS: usize = 84;
const HEADER: usize = 12 + 8 * HALF_TRACKS;
const GCR: [u8; 16] = [
    10, 11, 18, 19, 14, 15, 22, 23, 9, 25, 26, 27, 13, 29, 30, 21,
];

pub(super) fn size(tracks: usize) -> usize {
    HEADER + tracks * (2 + SLOT)
}

fn encode(out: &mut Vec<u8>, bytes: &[u8]) {
    for chunk in bytes.as_chunks::<4>().0 {
        let bits = chunk.iter().fold(0u64, |acc, &byte| {
            (acc << 10)
                | (u64::from(GCR[(byte >> 4) as usize]) << 5)
                | u64::from(GCR[(byte & 15) as usize])
        });
        out.extend_from_slice(&bits.to_be_bytes()[3..]);
    }
}

pub(super) fn from_d64(disk: &[u8], tracks: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(size(tracks));
    out.extend_from_slice(b"GCR-1541");
    out.extend([0, HALF_TRACKS as u8]);
    out.extend((SLOT as u16).to_le_bytes());
    out.resize(HEADER, 0);
    let (a, b) = (disk[BAM + 162], disk[BAM + 163]);
    for track in 1..=tracks {
        let zone = match track {
            1..=17 => 3,
            18..=24 => 2,
            25..=30 => 1,
            _ => 0,
        };
        let length = [6250u16, 6666, 7142, 7692][zone];
        let gap = [9, 12, 17, 8][zone];
        let index = 12 + 8 * (track - 1);
        let pos = out.len();
        out[index..index + 4].copy_from_slice(&(pos as u32).to_le_bytes());
        out[index + HALF_TRACKS * 4] = zone as u8;
        out.extend(length.to_le_bytes());
        for sector in 0..sectors(track) {
            let at = offset(track, sector);
            let payload = &disk[at..at + 256];
            let (t, s) = (track as u8, sector as u8);
            out.extend([0xff; 5]);
            encode(&mut out, &[8, t ^ s ^ a ^ b, s, t, b, a, 15, 15]);
            out.extend([0x55; 9]);
            out.extend([0xff; 5]);
            let mut data = [0u8; 260];
            data[0] = 7;
            data[1..257].copy_from_slice(payload);
            data[257] = payload.iter().fold(0, |acc, v| acc ^ v);
            encode(&mut out, &data);
            out.resize(out.len() + gap, 0x55);
        }
        debug_assert!(out.len() <= pos + 2 + usize::from(length));
        out.resize(pos + 2 + SLOT, 0x55);
    }
    out
}
