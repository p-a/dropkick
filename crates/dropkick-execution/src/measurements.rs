//! Trace facts shared by runtime tests, performance baselines and editor annotations.
use super::*;
use std::collections::BTreeMap;
#[derive(Default)]
struct Point {
    hits: u64,
    cycles: u64,
    taken: u64,
    fall: u64,
    unknown: u64,
}
fn branch(status: u8, op: u8) -> bool {
    let mask = [128, 64, 1, 2][usize::from(op >> 6)];
    (status & mask != 0) == (op & 32 != 0)
}
pub(super) fn measure(input: &Value) -> Value {
    let Some(trace) = input["measure"].as_array() else {
        return Value::Null;
    };
    let mut points = BTreeMap::<u64, Point>::new();
    for r in trace.iter().take(100000) {
        let (Some(pc), Some(c), Some(op)) = (r[0].as_u64(), r[1].as_u64(), r[5].as_u64()) else {
            continue;
        };
        if pc > 65535 || op > 255 || c > 500 {
            continue;
        }
        let point = points.entry(pc).or_default();
        point.hits += 1;
        point.cycles += c;
        if op & 31 == 16 {
            match r[9].as_u64().map(|p| branch(p as u8, op as u8)) {
                Some(true) => point.taken += 1,
                Some(false) => point.fall += 1,
                None => point.unknown += 1,
            }
        }
    }
    let facts = points
        .into_iter()
        .map(|(pc, p)| (pc, [p.hits, p.cycles, p.taken, p.fall, p.unknown]))
        .collect::<BTreeMap<_, _>>();
    let samples = input["samples"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .take(20)
        .collect::<Vec<_>>();
    let sum = samples.iter().map(|&n| n as f64).sum::<f64>();
    let max = samples.iter().max().copied().unwrap_or_default();
    let size = input["bytes"].as_u64().unwrap_or_default();
    let tolerance = input["tolerance"].as_f64().unwrap_or_default();
    let mut deltas = BTreeMap::new();
    let mut regressions = vec![];
    for (key, n) in [("cycles", max), ("bytes", size)] {
        if let Some(base) = input["baseline"][key].as_u64() {
            deltas.insert(key, n as f64 - base as f64);
            if n as f64 > base as f64 * (1.0 + tolerance) + 1e-8 {
                regressions.push(key)
            }
        }
    }
    json!({"points":facts,"min":samples.iter().min(),"max":max,"average":sum/samples.len().max(1) as f64,"delta":deltas,"regressions":regressions})
}
#[test]
fn branch_uses_flags_even_at_zero_displacement() {
    let r = measure(
        &json!({"measure":[[1,2,[],null,null,208,null,null,null,2]],"samples":[100,102],"bytes":8,"baseline":{"cycles":100,"bytes":7},"tolerance":0.02}),
    );
    assert_eq!(r["points"]["1"], json!([1, 2, 0, 1, 0]));
    assert_eq!(r["regressions"], json!(["bytes"]));
}
