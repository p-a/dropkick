//! Stateless analysis shared by the editor and --analyze.
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
#[derive(Deserialize)]
struct Site {
    file: String,
    line: u32,
    pc: u16,
    bytes: String,
    mode: String,
    cycles: String,
}
#[derive(Deserialize)]
#[serde(tag = "studio", rename_all = "camelCase")]
enum Request {
    Impact {
        before: Vec<Site>,
        after: Vec<Site>,
    },
    Banking {
        ddr: u8,
        port: u8,
        cia: u8,
        pointer: u8,
    },
    Gaps {
        ranges: Vec<(u32, u32)>,
    },
    Compare {
        left: Vec<u16>,
        right: Vec<u16>,
    },
    Frames {
        steps: Vec<Value>,
        ntsc: bool,
        standard: Option<String>,
    },
    Check {
        actual: Vec<u8>,
        expected: Vec<u8>,
        mask: Vec<u8>,
    },
}
pub(super) fn run(input: Value) -> Value {
    if input["version"] != 1 {
        return json!({"error":"Expected Studio version 1"});
    }
    let Ok(req) = serde_json::from_value(input) else {
        return json!({"error":"Invalid studio request"});
    };
    match req {
        Request::Impact { before, after } => impact(before, after),
        Request::Banking {
            ddr,
            port,
            cia,
            pointer,
        } => {
            let p = (port | !ddr) & 7;
            let base = u32::from(!cia & 3) * 16384;
            let screen = base + u32::from(pointer >> 4) * 1024;
            let charset = base + u32::from((pointer >> 1) & 7) * 2048;
            let bitmap = base + u32::from(pointer & 8) * 1024;
            json!({"basic":p&3==3,"kernal":p&2!=0,"d000":if p&3==0{"RAM"}else if p&4==0{"Character ROM"}else{"I/O"},"base":base,"screen":screen,"charset":charset,"bitmap":bitmap,"sprites":screen+1016,"screenShadow":screen&0x7000==0x1000,"bitmapShadow":bitmap&0x7000==0,"shadow":charset&0x7000==0x1000})
        }
        Request::Gaps { mut ranges } => {
            ranges.retain(|&(start, size)| size != 0 || start > 65536);
            ranges.sort_unstable();
            let mut end = 0;
            let mut gaps = vec![];
            for (start, size) in ranges.into_iter().chain([(65536, 0)]) {
                if start > 65536 || size > 65536 - start {
                    return json!({"error":"Range outside memory"});
                }
                if start > end {
                    gaps.push(json!({"start":end,"size":start-end}));
                }
                end = end.max(start + size);
            }
            json!(gaps)
        }
        Request::Compare { left, right } => {
            json!({"first":(0..left.len().max(right.len())).find(|&n|left.get(n)!=right.get(n))})
        }
        Request::Check {
            actual,
            expected,
            mask,
        } => {
            if actual.len() != expected.len() || mask.len() != expected.len() {
                return json!({"error":"Mismatched snapshot lengths"});
            }
            json!((0..actual.len())
                .filter(|&n| (actual[n] ^ expected[n]) & mask[n] != 0)
                .collect::<Vec<_>>())
        }
        Request::Frames {
            steps,
            ntsc,
            standard,
        } => frames(steps, ntsc, standard.as_deref()),
    }
}
fn frames(steps: Vec<Value>, ntsc: bool, standard: Option<&str>) -> Value {
    let (height, width) = match standard {
        Some("NTSC-OLD") => (262, 64),
        Some("PAL-N") => (312, 65),
        _ if ntsc => (263, 65),
        _ => (312, 63),
    };
    let mut previous = 0;
    let mut frame = 0;
    let mut rows = BTreeMap::new();
    for (i, s) in steps.iter().enumerate() {
        let (Some(line), Some(x), Some(cost)) = (s[6].as_u64(), s[7].as_u64(), s[1].as_u64())
        else {
            continue;
        };
        if line >= height || x >= width || cost > width * height * 4 {
            return json!({"error":format!("Invalid raster position or duration at step {i}")});
        }
        let pos = line * width + x;
        if pos < previous {
            frame += 1;
        }
        previous = (pos + cost) % (width * height);
        let mut offset = 0;
        while offset < cost {
            let beam = pos + offset;
            let key = (frame + beam / (width * height), beam / width % height);
            let count = (cost - offset).min(width - beam % width);
            let entry = rows.entry(key).or_insert((0, i));
            entry.0 += count;
            offset += count;
        }
        frame += (pos + cost) / (width * height);
    }
    json!(rows
        .into_iter()
        .map(|((f, l), (c, i))| json!({"frame":f,"line":l,"cycles":c,"first":i}))
        .collect::<Vec<_>>())
}
fn crossing(s: &Site) -> bool {
    if s.mode != "Relative" {
        return false;
    }
    let next = s.pc.wrapping_add(2);
    let Some(offset) = s
        .bytes
        .split_whitespace()
        .nth(1)
        .and_then(|b| u8::from_str_radix(b, 16).ok())
    else {
        return false;
    };
    next >> 8 != next.wrapping_add_signed(offset as i8 as i16) >> 8
}
fn impact(before: Vec<Site>, after: Vec<Site>) -> Value {
    let mut files = BTreeMap::new();
    for (phase, list) in [before, after].into_iter().enumerate() {
        for site in list {
            files
                .entry(site.file.clone())
                .or_insert_with(|| [Vec::new(), Vec::new()])[phase]
                .push(site);
        }
    }
    let mut out = vec![];
    for (file, [left, right]) in files {
        // Bounded resynchronization avoids quadratic diffs on generated listings.
        let (mut l, mut r) = (left.as_slice(), right.as_slice());
        while !l.is_empty() || !r.is_empty() {
            let same = |a: &Site, b: &Site| a.mode == b.mode && a.bytes == b.bytes;
            let (mut old, mut new) = (l.first(), r.first());
            if let (Some(a), Some(b)) = (old, new) {
                if !same(a, b) {
                    let inserted = r.iter().take(64).position(|s| same(s, a)).unwrap_or(64);
                    let removed = l.iter().take(64).position(|s| same(s, b)).unwrap_or(64);
                    if inserted < removed {
                        old = None;
                    } else if removed < inserted {
                        new = None;
                    }
                }
            }
            let line = new.or(old).unwrap().line;
            l = &l[usize::from(old.is_some())..];
            r = &r[usize::from(new.is_some())..];
            let mut changes = vec![];
            match (old, new) {
                (Some(a), Some(b)) => {
                    if a.pc != b.pc {
                        changes.push(format!("0x{:04X} → 0x{:04X}", a.pc, b.pc))
                    }
                    if a.mode != b.mode {
                        changes.push(format!("{} → {}", a.mode, b.mode))
                    }
                    if a.cycles != b.cycles {
                        changes.push(format!("{} → {} cycles", a.cycles, b.cycles))
                    }
                    if !crossing(a) && crossing(b) {
                        changes.push("new branch page crossing".into())
                    }
                    if a.bytes != b.bytes {
                        changes.push(format!("{} → {}", a.bytes, b.bytes))
                    }
                }
                (Some(_), None) => changes.push("removed".into()),
                _ => changes.push("added".into()),
            }
            if !changes.is_empty() {
                out.push(json!({"file":file,"line":line,"changes":changes}));
            }
        }
    }
    json!(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mapping_and_ranges() {
        let m =
            run(json!({"version":1,"studio":"banking","ddr":47,"port":52,"cia":2,"pointer":20}));
        assert_eq!(m["screen"], 0x4400);
        assert_eq!(m["d000"], "RAM");
        assert_eq!(
            run(json!({"version":1,"studio":"gaps","ranges":[[2,7],[0,3],[10,65526]]})),
            json!([{"start":9,"size":1}])
        );
    }
    #[test]
    fn trace_wrap_and_diff() {
        let r = run(
            json!({"version":1,"studio":"frames","ntsc":false,"steps":[[0,4,[],null,null,0,311,61],[1,3,[],null,null,0,0,2]]}),
        );
        assert_eq!(r[1]["cycles"], 5);
        assert_eq!(r[1]["frame"], 1);
        assert_eq!(
            run(json!({"version":1,"studio":"compare","left":[1,2],"right":[1]}))["first"],
            1
        );
    }
    #[test]
    fn impact_and_mask() {
        let mut row =
            json!({"file":"x","line":0,"pc":100,"bytes":"d0 02","mode":"Relative","cycles":"2-3"});
        let mut old = row.clone();
        old["pc"] = json!(100);
        row["pc"] = json!(252);
        assert!(
            run(json!({"studio":"impact","version":1,"before":[old],"after":[row]}))
                .to_string()
                .contains("crossing")
        );
        assert_eq!(
            run(
                json!({"version":1,"studio":"check","expected":[1,2],"actual":[17,9],"mask":[15,255]})
            ),
            json!([1])
        );
    }
}

#[test]
fn studio_edges() {
    assert_eq!(
        run(json!({"version":1,"studio":"gaps","ranges":[[7,0]]})),
        json!([{"start":0,"size":65536}])
    );
    let frame = |x, c| {
        run(
            json!({"version":1,"studio":"frames","ntsc":true,"steps":[[0,c,[],null,null,0,0,x],[1,1,[],null,null,0,0,0]]}),
        )
    };
    assert!(frame(65, 1)["error"].is_string());
    assert_eq!(frame(0, 263 * 65)[263]["frame"], 1);
    let row = |line, bytes| json!({"file":"f","line":line,"pc":line,"bytes":bytes,"mode":"Implied","cycles":"2"});
    let diff = run(
        json!({"version":1,"studio":"impact","before":[row(1,"18"),row(2,"60")],"after":[row(1,"EA"),row(2,"18"),row(3,"60")]}),
    );
    assert_eq!(diff[0]["changes"], json!(["added"]));
    assert_eq!(diff[2]["changes"].as_array().unwrap().len(), 1);
}
