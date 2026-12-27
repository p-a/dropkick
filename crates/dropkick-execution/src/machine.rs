//! Bounded routine tests on flat RAM. No implicit ROM, IRQ or peripheral simulation.
use super::*;
#[derive(serde::Deserialize)]
struct Test {
    prg: Vec<u8>,
    start: u16,
    stop: u16,
    initial: HashMap<String, u8>,
    memory: Vec<(u16, u8)>,
    limit: usize,
}
pub(super) fn execute(input: Value) -> Result<Value, String> {
    let test: Test = serde_json::from_value(input).map_err(|e| e.to_string())?;
    if test.prg.len() < 3 {
        return Err("Missing PRG".into());
    }
    let load = u16::from_le_bytes([test.prg[0], test.prg[1]]) as usize;
    let mut ram = vec![0u8; 65536];
    ram.get_mut(load..load + test.prg.len() - 2)
        .ok_or("PRG exceeds RAM")?
        .copy_from_slice(&test.prg[2..]);
    for (addr, v) in test.memory {
        ram[addr as usize] = v
    }
    let init = |r: &str, default| test.initial.get(r).copied().unwrap_or(default);
    let mut sp = init("SP", 255);
    let mut cpu = CpuState {
        a: Some(init("A", 0)),
        x: Some(init("X", 0)),
        y: Some(init("Y", 0)),
        c: Some(init("P", 0x24) & 1 != 0),
        z: Some(init("P", 0x24) & 2 != 0),
        n: Some(init("P", 0x24) & 128 != 0),
        v: Some(init("P", 0x24) & 64 != 0),
        d: Some(init("P", 0x24) & 8 != 0),
    };
    let flags = |s: CpuState, irq: bool| {
        0x20 | u8::from(s.c.unwrap())
            | (u8::from(s.z.unwrap()) << 1)
            | (u8::from(irq) << 2)
            | (u8::from(s.d.unwrap()) << 3)
            | (u8::from(s.v.unwrap()) << 6)
            | (u8::from(s.n.unwrap()) << 7)
    };
    let mut pc = test.start;
    let mut trace = Vec::new();
    let mut total = 0u32;
    let mut ops = HashMap::new();
    for name in Cpu::Legal6502.mnemonics() {
        for (mode, opcode) in Cpu::Legal6502.forms(&name) {
            ops.insert(opcode, (name.clone(), mode));
        }
    }
    let mut writes = HashMap::new();
    let mut irq = init("P", 0x24) & 4 != 0;
    while pc != test.stop {
        if trace.len() >= test.limit.min(100000) {
            return Err(format!("Instruction limit at ${pc:04X}"));
        }
        let from = pc;
        let opcode = ram[pc as usize];
        let (op, mode) = ops
            .get(&opcode)
            .ok_or_else(|| format!("Unsupported opcode ${opcode:02X} at ${pc:04X}"))?;
        let op = op.as_str();
        let bytes = (0..=mode.operand_size())
            .map(|i| ram[pc.wrapping_add(i as u16) as usize])
            .collect::<Vec<_>>();
        let ins = Instruction {
            cpu: Cpu::Legal6502,
            address: pc as u32,
            bytes: bytes.clone(),
            count: 1,
            mnemonic: op.into(),
        };
        let row = Row(
            pc as u32,
            op.into(),
            format!("{mode:?}"),
            bytes,
            cycles(&ins),
            true,
        );
        let (mut cost, high) = row.cost(cpu).ok_or("Unsupported timing")?;
        pc = row.next() as u16;
        let arg = row.3.get(1).copied().unwrap_or(0);
        let base = row.target() as u16;
        let x = cpu.x.ok_or("Unknown X")?;
        let y = cpu.y.ok_or("Unknown Y")?;
        let zp = |p: u8| u16::from_le_bytes([ram[p as usize], ram[p.wrapping_add(1) as usize]]);
        use AddrMode::*;
        let address = match mode {
            ZeroPage => Some(arg as u16),
            ZeroPageX => Some(arg.wrapping_add(x) as u16),
            ZeroPageY => Some(arg.wrapping_add(y) as u16),
            Absolute => Some(base),
            AbsoluteX => Some(base.wrapping_add(x as u16)),
            AbsoluteY => Some(base.wrapping_add(y as u16)),
            IndirectX => Some(zp(arg.wrapping_add(x))),
            IndirectY => {
                let b = zp(arg);
                let a = b.wrapping_add(y as u16);
                if a >> 8 != b >> 8 {
                    cost = high
                }
                Some(a)
            }
            Indirect => Some(u16::from_le_bytes([
                ram[base as usize],
                ram[((base & 0xff00) | ((base.wrapping_add(1)) & 255)) as usize],
            ])),
            _ => None,
        };
        let value = if *mode == Immediate {
            Some(arg)
        } else {
            address.map(|a| ram[a as usize])
        };
        let before = [cpu.a.unwrap(), x, y, sp];
        let mut store = None;
        let status = flags(cpu, irq);
        match op {
            "jmp" => pc = address.ok_or("Missing jump")?,
            "jsr" => {
                if sp < 2 {
                    return Err("Stack overflow".into());
                }
                let [lo, hi] = pc.wrapping_sub(1).to_le_bytes();
                ram[256 + sp as usize] = hi;
                ram[255 + sp as usize] = lo;
                sp -= 2;
                pc = base
            }
            "rts" => {
                if sp > 253 {
                    return Err("Stack underflow".into());
                }
                pc = u16::from_le_bytes([ram[257 + sp as usize], ram[258 + sp as usize]])
                    .wrapping_add(1);
                sp += 2
            }
            "pha" | "php" => {
                if sp == 0 {
                    return Err("Stack overflow".into());
                }
                ram[256 + sp as usize] = if op == "pha" {
                    before[0]
                } else {
                    status | 0x10
                };
                sp -= 1
            }
            "pla" | "plp" => {
                sp = sp.checked_add(1).ok_or("Stack underflow")?;
                let v = ram[256 + sp as usize];
                if op == "pla" {
                    cpu.apply("lda", Some(v), false)
                } else {
                    cpu.c = Some(v & 1 != 0);
                    cpu.z = Some(v & 2 != 0);
                    irq = v & 4 != 0;
                    cpu.d = Some(v & 8 != 0);
                    cpu.v = Some(v & 64 != 0);
                    cpu.n = Some(v & 128 != 0)
                }
            }
            "txs" => sp = x,
            "tsx" => cpu.apply("ldx", Some(sp), false),
            "sei" | "cli" => irq = op == "sei",
            "sta" | "stx" | "sty" => {
                store = Some(match op {
                    "sta" => before[0],
                    "stx" => x,
                    _ => y,
                })
            }
            "brk" | "rti" => return Err(format!("Unsupported interrupt at ${from:04X}")),
            "adc" | "sbc" if cpu.d == Some(true) => {
                return Err("Use VICE for decimal arithmetic".into())
            }
            _ if *mode == Relative => {
                if cpu.branch(op).ok_or("Unsupported condition")? {
                    pc = base;
                    cost = high
                }
            }
            "asl" | "lsr" | "rol" | "ror" | "inc" | "dec" if address.is_some() => {
                let a = cpu.a;
                cpu.a = value;
                cpu.apply(op, None, true);
                store = cpu.a;
                cpu.a = a
            }
            _ => cpu.apply(op, value, true),
        }
        if cpu.a.is_none() || cpu.x.is_none() || cpu.y.is_none() {
            return Err(format!("Unsupported instruction {op}"));
        }
        if let (Some(a), Some(v)) = (address, store) {
            ram[a as usize] = v;
            writes.insert(a, v);
        }
        total += cost;
        trace.push(json!([
            from,
            cost,
            before,
            if matches!(op, "jsr" | "jmp") {
                None
            } else {
                address
            },
            store,
            opcode,
            null,
            null,
            null,
            status
        ]));
    }
    Ok(
        json!({"cycles":total,"trace":trace,"writes":writes,"registers":{"A":cpu.a,"X":cpu.x,"Y":cpu.y,"SP":sp,"PC":pc,"P":flags(cpu,irq)},"ram":ram}),
    )
}
#[test]
fn routine() {
    let v=execute(json!({"prg":[0,16,169,3,10,141,0,192,96],"start":4096,"stop":4102,"limit":10,"initial":{},"memory":[]})).unwrap();
    assert_eq!(v["cycles"], 8);
    assert_eq!(v["ram"][49152], 6);
}

#[test]
fn adc_honors_initial_carry() {
    for c in [0, 1] {
        let result=execute(json!({"prg":[0,16,105,0],"start":4096,"stop":4098,"limit":10,"initial":{"P":36+c},"memory":[]})).unwrap();
        assert_eq!(result["registers"]["A"], c);
    }
}
