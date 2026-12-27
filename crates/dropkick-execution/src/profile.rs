use super::*;
use std::collections::BTreeMap;
pub fn summarize(trace: &Value) -> Value {
    let mut instructions = BTreeMap::<u64, [u64; 2]>::new();
    let mut routines = BTreeMap::<u64, u64>::new();
    let mut calls = BTreeMap::<String, u64>::new();
    let mut memory = BTreeMap::<u64, u64>::new();
    let mut lines = BTreeMap::<u64, u64>::new();
    let mut stack = vec![];
    let mut frames = vec![0u64];
    let mut total = 0;
    let mut last = 0;
    let mut prev = None;
    let mut bounds = vec![];
    let Some(rows) = trace.as_array() else {
        return json!(null);
    };
    for r in rows.iter().take(100000) {
        let (Some(pc), Some(cost)) = (r[0].as_u64(), r[1].as_u64()) else {
            continue;
        };
        if pc > 65535 || cost > 500 {
            continue;
        }
        if prev == Some(32) {
            if let Some(from) = stack.last() {
                *calls.entry(format!("{from}:{pc}")).or_default() += 1
            }
            stack.push(pc);
        } else if prev == Some(96) {
            stack.pop();
        }
        if stack.is_empty() {
            stack.push(pc)
        }
        *routines.entry(*stack.last().unwrap()).or_default() += cost;
        let entry = instructions.entry(pc).or_default();
        entry[0] += 1;
        entry[1] += cost;
        if let Some(addr) = r[3].as_u64() {
            *memory.entry(addr).or_default() += 1
        }
        if let Some(line) = r[6].as_u64() {
            if line < last {
                frames.push(0)
            }
            *lines.entry(line).or_default() += cost;
            last = line;
        }
        *frames.last_mut().unwrap() += cost;
        let sp = r[2][3].as_u64().unwrap_or(255);
        if sp < 16 && bounds.len() < 32 {
            bounds.push(pc)
        }
        total += cost;
        prev = r[5].as_u64();
    }
    json!({"total":total,"instructions":instructions,"routines":routines,"calls":calls,"memory":memory,"lines":lines,"frames":frames,"stackWarnings":bounds})
}
