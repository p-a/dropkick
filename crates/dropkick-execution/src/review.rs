//! Candidates only. External calls, interrupts and computed targets are not visible here.
use super::*;
pub fn inspect(value: Value) -> Value {
    let Ok(rows) = serde_json::from_value::<Vec<Row>>(value) else {
        return json!([]);
    };
    let map = rows
        .iter()
        .enumerate()
        .map(|(i, r)| (r.0, i))
        .collect::<HashMap<_, _>>();
    let mut work = vec![];
    let mut targets = HashSet::new();
    for (i, r) in rows.iter().enumerate() {
        if i == 0 || rows[i - 1].next() != r.0 {
            work.push(r.0)
        }
        if matches!(r.1.as_str(), "jsr" | "jmp") || r.2 == "Relative" {
            targets.insert(r.target());
        }
    }
    let mut reached = HashSet::new();
    while let Some(pc) = work.pop() {
        let Some(&n) = map.get(&pc) else { continue };
        if !reached.insert(n) {
            continue;
        }
        let r = &rows[n];
        if r.2 == "Relative" || matches!(r.1.as_str(), "jsr" | "jmp") && r.2 == "Absolute" {
            work.push(r.target())
        }
        if !matches!(r.1.as_str(), "jmp" | "bra" | "rts" | "brk" | "rti") {
            work.push(r.next())
        }
    }
    let mut notes = Vec::new();
    for (n, r) in rows.iter().enumerate() {
        let mut note = |text: &str| notes.push(json!([n, text]));
        if !reached.contains(&n) && (n == 0 || reached.contains(&(n - 1))) {
            note("No direct path from this block’s entry. Check IRQ vectors and indirect calls.")
        }
        if n > 0
            && rows[n - 1].next() == r.0
            && !targets.contains(&r.0)
            && r.3 == rows[n - 1].3
            && r.2 == "Immediate"
            && matches!(r.1.as_str(), "lda" | "ldx" | "ldy")
        {
            note("Repeated immediate load. Removing it saves 2 bytes and 2 cycles if there is no alternate entry.")
        }
        if r.1 == "jmp" && r.2 == "Absolute" && r.next() == r.target() {
            note("Jump to next instruction. Potential saving 3 bytes and 3 cycles.")
        }
        if r.2 == "Absolute"
            && (256..0xd000).contains(&r.target())
            && matches!(
                r.1.as_str(),
                "lda"
                    | "sta"
                    | "ldx"
                    | "ldy"
                    | "stx"
                    | "sty"
                    | "cmp"
                    | "adc"
                    | "sbc"
                    | "inc"
                    | "dec"
            )
        {
            note("Consider moving this operand to free zero page. Saves 1 byte and 1 cycle per access if relocatable.")
        }
    }
    Value::Array(notes)
}
#[test]
fn finds_redundant_load() {
    let issues = inspect(json!([
        [4096, "lda", "Immediate", [169, 0], "2", true],
        [4098, "lda", "Immediate", [169, 0], "2", true]
    ]));
    assert_eq!(issues[0][0], 1);
}
