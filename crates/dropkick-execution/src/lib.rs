//! Shared instruction metadata, bounded control flow and processor facts.
use dropkick_core::{
    assembler::Instruction,
    cpu::{AddrMode, Cpu},
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
pub fn mode(i: &Instruction) -> Option<AddrMode> {
    i.cpu.encoded_mode(&i.mnemonic, &i.bytes)
}

pub fn cycles(i: &Instruction) -> Option<String> {
    use AddrMode::*;
    let m = mode(i)?;
    if matches!(i.cpu, Cpu::Mega | Cpu::Dtv) {
        return None;
    }
    let cmos = i.cpu == Cpu::Cmos65c02;
    let op = i.mnemonic.as_str();
    if m == Relative {
        let next = i.address.wrapping_add(2);
        let target = next.wrapping_add_signed(i.bytes[1] as i8 as i32);
        let taken = if next >> 8 == target >> 8 { 3 } else { 4 };
        return Some(if op == "bra" {
            format!("{taken}")
        } else {
            format!("2–{taken}")
        });
    }
    let store = matches!(
        op,
        "sta" | "stx" | "sty" | "stz" | "sax" | "ahx" | "sha" | "shx" | "shy" | "tas" | "shs"
    );
    let rmw = matches!(
        op,
        "asl"
            | "lsr"
            | "rol"
            | "ror"
            | "inc"
            | "dec"
            | "slo"
            | "sre"
            | "rla"
            | "rra"
            | "dcp"
            | "isc"
            | "isb"
            | "tsb"
            | "trb"
    );
    let mut extra = 0;
    let base = match op {
        "brk" => 7,
        "jsr" | "rts" | "rti" => 6,
        "jmp" => match m {
            Absolute => 3,
            Indirect if !cmos => 5,
            _ => 6,
        },
        "pha" | "php" | "phx" | "phy" => 3,
        "pla" | "plp" | "plx" | "ply" => 4,
        "kil" | "jam" | "wai" | "stp" => return None,
        _ if op.starts_with("smb") || op.starts_with("rmb") => 5,
        _ => match m {
            Implied | Accumulator | Immediate => 2,
            ZeroPage => {
                if rmw {
                    5
                } else {
                    3
                }
            }
            ZeroPageX | ZeroPageY => {
                if rmw {
                    6
                } else {
                    4
                }
            }
            Absolute => {
                if rmw {
                    6
                } else {
                    4
                }
            }
            AbsoluteX | AbsoluteY if rmw && cmos => return None,
            AbsoluteX | AbsoluteY if rmw => 7,
            AbsoluteX | AbsoluteY if store => 5,
            AbsoluteX | AbsoluteY => {
                // W65C02S BIT abs,X ($3C) also incurs the indexed read penalty.
                if i.bytes[1] != 0 {
                    extra = 1
                }
                4
            }
            IndirectX => {
                if rmw {
                    8
                } else {
                    6
                }
            }
            IndirectY if rmw => 8,
            IndirectY if store => 6,
            IndirectY => {
                extra = 1;
                5
            }
            ZeroPageIndirect => 5,
            _ => return None,
        },
    };
    if cmos && matches!(op, "adc" | "sbc") {
        extra += 1
    }
    Some(if extra == 0 {
        base.to_string()
    } else {
        format!("{base}–{}", base + extra)
    })
}

#[derive(Clone, Copy, Hash, PartialEq, Eq, Default)]
struct CpuState {
    a: Option<u8>,
    x: Option<u8>,
    y: Option<u8>,
    z: Option<bool>,
    n: Option<bool>,
    c: Option<bool>,
    v: Option<bool>,
    d: Option<bool>,
}
impl CpuState {
    fn flags(&mut self, r: Option<u8>) {
        self.z = r.map(|v| v == 0);
        self.n = r.map(|v| v >= 128)
    }
    fn branch(&self, op: &str) -> Option<bool> {
        match op {
            "jmp" | "bra" => Some(true),
            "bne" => self.z.map(|v| !v),
            "beq" => self.z,
            "bmi" => self.n,
            "bpl" => self.n.map(|v| !v),
            "bcs" => self.c,
            "bcc" => self.c.map(|v| !v),
            "bvs" => self.v,
            "bvc" => self.v.map(|v| !v),
            _ => None,
        }
    }
    fn apply(&mut self, op: &str, v: Option<u8>, acc: bool) {
        let r = match op {
            "lda" => {
                self.a = v;
                v
            }
            "ldx" => {
                self.x = v;
                v
            }
            "ldy" => {
                self.y = v;
                v
            }
            "tax" => {
                self.x = self.a;
                self.x
            }
            "tay" => {
                self.y = self.a;
                self.y
            }
            "txa" => {
                self.a = self.x;
                self.a
            }
            "tya" => {
                self.a = self.y;
                self.a
            }
            "inx" | "dex" => {
                self.x = self
                    .x
                    .map(|x| x.wrapping_add(if op == "inx" { 1 } else { 255 }));
                self.x
            }
            "iny" | "dey" => {
                self.y = self
                    .y
                    .map(|y| y.wrapping_add(if op == "iny" { 1 } else { 255 }));
                self.y
            }
            "and" | "ora" | "eor" => {
                self.a = self.a.zip(v).map(|(a, b)| match op {
                    "and" => a & b,
                    "ora" => a | b,
                    _ => a ^ b,
                });
                self.a
            }
            "cmp" | "cpx" | "cpy" => {
                let pair = match op {
                    "cmp" => self.a,
                    "cpx" => self.x,
                    _ => self.y,
                }
                .zip(v);
                self.c = pair.map(|(a, b)| a >= b);
                pair.map(|(a, b)| a.wrapping_sub(b))
            }
            "asl" | "lsr" | "rol" | "ror" => {
                let old = if acc { self.a } else { v };
                let carry = self.c;
                self.c = old.map(|a| {
                    if matches!(op, "asl" | "rol") {
                        a >= 128
                    } else {
                        a & 1 != 0
                    }
                });
                let val = old.and_then(|a| match op {
                    "asl" => Some(a << 1),
                    "lsr" => Some(a >> 1),
                    "rol" => carry.map(|c| a << 1 | c as u8),
                    _ => carry.map(|c| a >> 1 | (c as u8) << 7),
                });
                if acc {
                    self.a = val
                }
                val
            }
            "adc" | "sbc" => {
                let pair = self.a.zip(v).zip(self.c).filter(|_| self.d == Some(false));
                let sum = pair.map(|((a, b), c)| {
                    let b = if op == "sbc" { !b } else { b };
                    (a, b, a as u16 + b as u16 + c as u16)
                });
                self.c = sum.map(|(_, _, s)| s > 255);
                self.v = sum.map(|(a, b, s)| (!(a ^ b) & (a ^ s as u8) & 128) != 0);
                self.a = sum.map(|(_, _, s)| s as u8);
                self.a
            }
            "clc" | "sec" => {
                self.c = Some(op == "sec");
                return;
            }
            "cld" | "sed" => {
                self.d = Some(op == "sed");
                return;
            }
            "clv" => {
                self.v = Some(false);
                return;
            }
            "inc" | "dec" => {
                let val = if acc { self.a } else { v }
                    .map(|a| a.wrapping_add(if op == "inc" { 1 } else { 255 }));
                if acc {
                    self.a = val
                }
                val
            }
            "bit" => {
                self.v = v.map(|v| v & 64 != 0);
                self.n = v.map(|v| v >= 128);
                self.z = self.a.zip(v).map(|(a, b)| a & b == 0);
                return;
            }
            "nop" | "sta" | "stx" | "sty" | "sei" | "cli" | "pha" | "php" | "txs" | "stz" => return,
            _ => {
                *self = Self::default();
                return;
            }
        };
        self.flags(r)
    }
}
#[derive(serde::Deserialize)]
struct Row(u32, String, String, Vec<u8>, Option<String>, bool);
impl Row {
    fn next(&self) -> u32 {
        (self.0 + self.3.len() as u32) & 65535
    }
    fn target(&self) -> u32 {
        let b = self.3.get(1).copied().unwrap_or_default();
        if self.2 == "Relative" {
            self.next().wrapping_add_signed(b as i8 as i32) & 65535
        } else {
            b as u32 + 256 * self.3.get(2).copied().unwrap_or_default() as u32
        }
    }
    fn cost(&self, cpu: CpuState) -> Option<(u32, u32)> {
        let mut it = self.4.as_ref()?.split('–');
        let mut low = it.next()?.parse().ok()?;
        let mut high = it.next().and_then(|v| v.parse().ok()).unwrap_or(low);
        // The listing includes both possible page crossing and (on 65C02)
        // decimal arithmetic. Only narrow the part whose condition is known.
        let indexed = matches!(self.2.as_str(), "AbsoluteX" | "AbsoluteY")
            && self.3.len() == 3
            && self.3[1] != 0;
        let page = indexed || self.2 == "IndirectY";
        if matches!(self.1.as_str(), "adc" | "sbc") && high > low + u32::from(page) {
            match cpu.d {
                Some(true) => low += 1,
                Some(false) => high -= 1,
                None => {}
            }
        }
        if indexed && high > low {
            let index = if self.2 == "AbsoluteX" { cpu.x } else { cpu.y };
            if let Some(n) = index {
                if n.checked_add(self.3[1]).is_none() {
                    low += 1;
                } else {
                    high -= 1;
                }
            }
        }
        Some((low, high))
    }
}
#[derive(serde::Deserialize)]
struct Input {
    code: Vec<Row>,
    start: u32,
    last: u32,
    stop: Option<u32>,
    ranges: Vec<(u32, u32)>,
}
#[derive(Default, Clone)]
struct State {
    pc: u32,
    cpu: CpuState,
    calls: Vec<u32>,
    min: u32,
    max: u32,
    prev: Option<usize>,
}
mod machine;
mod measurements;
mod profile;
mod review;
mod studio;
pub fn run(input: Value) -> Value {
    if input.get("studio").is_some() {
        return studio::run(input);
    }
    if input.get("measure").is_some() {
        return measurements::measure(&input);
    }
    if let Some(code) = input.get("review") {
        return review::inspect(code.clone());
    }
    if let Some(trace) = input.get("trace").filter(|v| v.is_array()) {
        return profile::summarize(trace);
    }
    if input.get("prg").is_some() {
        return machine::execute(input).unwrap_or_else(|error| json!({"error":error}));
    }
    if let Some(id) = input["session"].as_u64() {
        return GRAPH.with_borrow_mut(|cache| {
            if input.get("code").is_some() {
                let Ok(i) = serde_json::from_value::<Input>(input.clone()) else {
                    return json!({"unknown":"Invalid graph"});
                };
                *cache = Some((id, Graph::new(i)));
            }
            let Some((_, g)) = cache.as_ref().filter(|(k, _)| *k == id) else {
                return json!({"miss":true});
            };
            let Ok(query) = serde_json::from_value::<Query>(input) else {
                return json!({"unknown":"Invalid selection"});
            };
            analyze(g, query)
        });
    }
    match serde_json::from_value::<Input>(input) {
        Ok(i) => {
            let q = Query {
                start: i.start,
                last: i.last,
                stop: i.stop,
                selected: None,
            };
            analyze(&Graph::new(i), q)
        }
        Err(e) => json!({"unknown":e.to_string()}),
    }
}
thread_local! {static GRAPH:std::cell::RefCell<Option<(u64,Graph)>>=const{std::cell::RefCell::new(None)};}
#[derive(serde::Deserialize)]
struct Query {
    start: u32,
    last: u32,
    stop: Option<u32>,
    selected: Option<HashSet<usize>>,
}
struct Graph {
    input: Input,
    lookup: HashMap<u32, Option<usize>>,
}
impl Graph {
    fn new(input: Input) -> Self {
        let mut lookup = HashMap::new();
        for (n, row) in input.code.iter().enumerate() {
            if lookup.insert(row.0, Some(n)).is_some() {
                lookup.insert(row.0, None);
            }
        }
        Self { input, lookup }
    }
}
fn analyze(Graph { input, lookup }: &Graph, query: Query) -> Value {
    let mut work = vec![State {
        pc: query.start,
        ..State::default()
    }];
    let mut seen = HashSet::new();
    let mut best: Option<State> = None;
    let mut worst: Option<State> = None;
    let mut unknown = None;
    let mut trace = vec![];
    while let Some(mut s) = work.pop() {
        let pc = s.pc;
        let idx = lookup.get(&pc);
        if idx == Some(&None) {
            unknown = Some("Ambiguous logical address");
            break;
        }
        let ins = idx.copied().flatten().map(|n| (n, &input.code[n]));
        let at_stop = query.stop == Some(pc);
        if !at_stop
            && ins.is_none()
            && (!s.calls.is_empty()
                || input.ranges.iter().any(|&(a, b)| pc >= a && pc < b)
                || (pc > query.start && pc < query.last))
        {
            unknown = Some("Missing instruction metadata or embedded data");
            break;
        }
        // Execution tests stop before the first instruction at the requested PC,
        // even on entry to a subroutine. Plain selections still follow calls.
        if at_stop
            || ins.is_none()
            || s.calls.is_empty()
                && !ins.is_some_and(|(n, row)| {
                    query
                        .selected
                        .as_ref()
                        .map_or(row.5, |set| set.contains(&n))
                })
        {
            if query.stop.is_some_and(|stop| stop != pc) {
                unknown = Some("Path exits before test stop");
                break;
            }
            if best.as_ref().is_none_or(|b| s.min < b.min) {
                best = Some(s.clone())
            }
            if worst.as_ref().is_none_or(|b| s.max > b.max) {
                worst = Some(s)
            }
            continue;
        }
        if !seen.insert((pc, s.calls.clone(), s.cpu, s.min, s.max)) {
            continue;
        }
        if seen.len() > 50000 || s.calls.len() > 32 {
            unknown = Some("Execution analysis limit reached");
            break;
        }
        let (n, i) = ins.unwrap();
        let op = i.1.as_str();
        let Some((lo, hi)) = i.cost(s.cpu) else {
            unknown = Some("Unsupported timing");
            break;
        };
        let next = i.next();
        let target = i.target();
        let mut push = |mut state: State, dest, l, h| {
            trace.push((state.prev, [n as u32, l, h]));
            state.prev = Some(trace.len() - 1);
            state.pc = dest;
            state.min += l;
            state.max += h;
            work.push(state);
        };
        match op {
            "rts" if !s.calls.is_empty() => {
                let ret = s.calls.pop().unwrap();
                push(s, ret, lo, hi)
            }
            "rts" | "brk" | "rti" => {
                s.calls.clear();
                push(s, 65536, lo, hi)
            }
            "jsr" => {
                if i.2 != "Absolute" || !lookup.contains_key(&target) {
                    unknown = Some("Unresolved call");
                    break;
                }
                s.calls.push(next);
                push(s, target, lo, hi)
            }
            "jmp" if i.2 != "Absolute" => {
                unknown = Some("Indirect jump");
                break;
            }
            _ if i.2 == "Relative" || op == "jmp" => {
                let take = s.cpu.branch(op);
                if take != Some(true) {
                    push(s.clone(), next, lo, lo)
                }
                if take != Some(false) {
                    if take.is_none() && target <= pc && lookup.contains_key(&target) {
                        unknown = Some("Unbounded backward branch")
                    } else {
                        push(s, target, hi, hi)
                    }
                }
            }
            "bit" if i.2 == "Immediate" => {
                // BIT #imm only updates Z. Memory BIT also reads N and V.
                s.cpu.z = s.cpu.a.zip(i.3.get(1)).map(|(a, mask)| a & mask == 0);
                push(s, next, lo, hi)
            }
            _ => {
                s.cpu.apply(
                    op,
                    if i.2 == "Immediate" {
                        i.3.get(1).copied()
                    } else {
                        None
                    },
                    matches!(i.2.as_str(), "Accumulator" | "Implied"),
                );
                push(s, next, lo, hi)
            }
        }
    }
    let path = |state: &Option<State>| {
        let mut rows = vec![];
        let mut idx = state.as_ref().and_then(|s| s.prev);
        while let Some(n) = idx {
            rows.push(trace[n].1);
            idx = trace[n].0
        }
        rows.reverse();
        rows
    };
    json!({"unknown":unknown,"min":best.as_ref().map(|s|s.min),"max":worst.as_ref().map(|s|s.max),"best":path(&best),"worst":path(&worst)})
}

#[test]
fn branch_facts() {
    let mut cpu = CpuState::default();
    cpu.apply("lda", Some(0), false);
    assert_eq!(cpu.branch("bne"), Some(false));
    cpu.apply("cmp", Some(1), false);
    assert_eq!(cpu.branch("bcc"), Some(true));
    assert_eq!(cpu.branch("bmi"), Some(true));
}

#[test]
fn graph_reuses_only_matching_snapshot() {
    let q = json!({"session":1,"start":1,"last":1,"selected":[0]});
    assert_eq!(run(q.clone())["miss"], true);
    let mut full = q.clone();
    full["code"] = json!([[1, "nop", "Implied", [234], "2", false]]);
    full["ranges"] = json!([]);
    assert_eq!(run(full)["min"], 2);
    assert_eq!(run(q)["max"], 2);
    assert_eq!(run(json!({"session":2}))["miss"], true);
}

#[test]
fn separate_decimal_and_page_penalties() {
    for op in ["adc", "sbc"] {
        let indirect = Row(
            0,
            op.into(),
            "IndirectY".into(),
            vec![0, 0x10],
            Some("5–7".into()),
            true,
        );
        let mut flags = CpuState {
            d: Some(true),
            ..Default::default()
        };
        assert_eq!(indirect.cost(flags), Some((6, 7)));
        flags.d = Some(false);
        assert_eq!(indirect.cost(flags), Some((5, 6)));
        for (addr, x, range, base) in [(0, 0, "4–5", 4), (1, 0, "4–6", 4), (255, 1, "4–6", 5)]
        {
            for mode in ["AbsoluteX", "AbsoluteY"] {
                let row = Row(
                    0,
                    op.into(),
                    mode.into(),
                    vec![0, addr, 32],
                    Some(range.into()),
                    true,
                );
                let mut cpu = CpuState {
                    x: Some(x),
                    y: Some(x),
                    ..Default::default()
                };
                assert_eq!(row.cost(cpu), Some((base, base + 1)));
                cpu.d = Some(true);
                assert_eq!(row.cost(cpu), Some((base + 1, base + 1)));
                cpu.d = Some(false);
                assert_eq!(row.cost(cpu), Some((base, base)));
            }
        }
    }
}

#[test]
fn immediate_bit_preserves_n_and_v_and_sets_z() {
    for (branch, opcode, mask, cycles) in [
        ("bpl", 16, 64, 12),
        ("bvs", 112, 64, 12),
        ("bne", 208, 64, 12),
        ("bne", 208, 128, 9), // CLV + LDA + BIT + taken branch
    ] {
        let q = json!({"start":0,"last":8,"stop":9,"ranges":[],"code":[
            [0,"clv","Implied",[184],"2",true],
            [1,"lda","Immediate",[169,128],"2",true],
            [3,"bit","Immediate",[137,mask],"2",true],
            [5,branch,"Relative",[opcode,2],"2–3",true],
            [7,"nop","Implied",[234],"2",true],
            [8,"nop","Implied",[234],"2",true]
        ]});
        let r = run(q);
        assert_eq!(
            (&r["min"], &r["max"]),
            (&json!(cycles), &json!(cycles)),
            "{branch}: {r}"
        );
    }
}

#[test]
fn stop_on_subroutine_entry() {
    let mut q = json!({"start":0,"last":3,"stop":4,"ranges":[],"code":[
        [0,"jsr","Absolute",[32,4,0],"6",true],
        [3,"nop","Implied",[234],"2",true],
        [4,"rts","Implied",[96],"6",false]
    ]});
    assert_eq!(run(q.clone())["max"], 6);
    q["stop"] = Value::Null;
    assert_eq!(run(q)["max"], 14);
}
