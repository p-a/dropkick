use crate::{listing, metadata, signature::documentation, Project};
use serde_json::{json, Value};

fn description(name: &str) -> (&'static str, &'static str) {
    match name {
        "lda" => ("Load accumulator", "N Z"),
        "ldx" => ("Load X register", "N Z"),
        "ldy" => ("Load Y register", "N Z"),
        "sta" => ("Store accumulator", "none"),
        "stx" => ("Store X register", "none"),
        "sty" => ("Store Y register", "none"),
        "stz" => ("Store zero", "none"),
        "adc" => ("Add with carry", "N V Z C"),
        "sbc" => ("Subtract with carry", "N V Z C"),
        "and" => ("Logical AND", "N Z"),
        "ora" => ("Logical OR", "N Z"),
        "eor" => ("Exclusive OR", "N Z"),
        "asl" => ("Shift left", "N Z C"),
        "lsr" => ("Shift right", "N Z C"),
        "rol" => ("Rotate left", "N Z C"),
        "ror" => ("Rotate right", "N Z C"),
        "cmp" => ("Compare accumulator", "N Z C"),
        "cpx" => ("Compare X", "N Z C"),
        "cpy" => ("Compare Y", "N Z C"),
        "bit" => ("Test bits", "N V Z"),
        "inc" => ("Increment", "N Z"),
        "dec" => ("Decrement", "N Z"),
        "inx" => ("Increment X", "N Z"),
        "iny" => ("Increment Y", "N Z"),
        "dex" => ("Decrement X", "N Z"),
        "dey" => ("Decrement Y", "N Z"),
        "jmp" => ("Jump", "none"),
        "jsr" => ("Jump to subroutine", "none"),
        "rts" => ("Return from subroutine", "none"),
        "rti" => ("Return from interrupt", "restored"),
        "brk" => ("Software interrupt", "I"),
        "nop" => ("No operation", "none"),
        "beq" => ("Branch if zero", "none"),
        "bne" => ("Branch if nonzero", "none"),
        "bcc" => ("Branch if carry clear", "none"),
        "bcs" => ("Branch if carry set", "none"),
        "bpl" => ("Branch if positive or zero", "none"),
        "bmi" => ("Branch if negative", "none"),
        "bvc" => ("Branch if overflow clear", "none"),
        "bvs" => ("Branch if overflow set", "none"),
        "bra" => ("Branch always", "none"),
        "clc" => ("Clear carry", "C"),
        "sec" => ("Set carry", "C"),
        "cli" => ("Enable maskable interrupts", "I"),
        "sei" => ("Disable maskable interrupts", "I"),
        "clv" => ("Clear overflow", "V"),
        "sed" => ("Set decimal mode", "D"),
        "cld" => ("Clear decimal mode", "D"),
        "tax" => ("Transfer A to X", "N Z"),
        "tay" => ("Transfer A to Y", "N Z"),
        "txa" => ("Transfer X to A", "N Z"),
        "tya" => ("Transfer Y to A", "N Z"),
        "tsx" => ("Transfer stack pointer to X", "N Z"),
        "txs" => ("Transfer X to stack pointer", "none"),
        "pha" => ("Push accumulator", "none"),
        "pla" => ("Pull accumulator", "N Z"),
        "php" => ("Push processor status", "none"),
        "plp" => ("Pull processor status", "restored"),
        _ => ("Instruction", ""),
    }
}

pub fn hover(
    p: &Project,
    files: &[String],
    file: &str,
    line: usize,
    col: usize,
    params: &Value,
) -> Option<Value> {
    let response = |s: String| json!({"contents":{"kind":"plaintext","value":s}});
    if let Some(t) = p.at(files, file, line, col) {
        let s = &p.document(&t.file)?.symbols[t.index];
        let full = s
            .path
            .iter()
            .filter(|x| !x.starts_with('{'))
            .cloned()
            .collect::<Vec<_>>()
            .join(".");
        let mut text = format!("{} {}", s.kind, full);
        if let Some(d) = &s.detail {
            text.push(' ');
            text.push_str(d)
        }
        if let Some(addr) = params["address"].as_i64() {
            text.push_str(&format!("\nAddress: ${addr:04x} ({addr})"))
        }
        let doc = documentation(p, &t.file, s);
        if !doc.is_empty() {
            text.push_str("\n\n");
            text.push_str(&doc)
        }
        if !t.file.starts_with("untitled:") {
            text.push_str(&format!(
                "\nDefined in {}:{}",
                t.file.rsplit('/').next()?,
                s.line + 1
            ))
        }
        return Some(response(text));
    }
    let raw = p.line(file, line)?;
    let tokens = crate::scan(file, raw);
    let t = tokens.tokens.iter().find(|t| {
        let name = crate::ident(t);
        if name.is_empty() {
            return false;
        }
        let start = crate::column(raw, t);
        (start..start + name.len()).contains(&col)
    })?;
    let word = crate::ident(t);
    if let Some(f) = metadata::signatures()
        .iter()
        .find(|s| s.name == word && s.receiver.is_none())
    {
        return Some(response(format!("{}({})", word, f.parameters.join(", "))));
    }
    if let Some(address) = params["address"].as_i64() {
        return Some(response(format!(
            "Assembled label {word}\nAddress: ${address:04x} ({address})"
        )));
    }
    let name = word.to_ascii_lowercase();
    let cpu = crate::semantic::Context::new(p, files, file, params).cpu(line);
    let forms = cpu.forms(&name);
    if forms.is_empty() {
        return None;
    }
    let (desc, flags) = description(&name);
    let mut text = format!("{} — {}", name.to_uppercase(), desc);
    let listing;
    let row = if let Some(row) = params.get("instruction") {
        Some(row)
    } else {
        listing = listing::assemble(p, files, file);
        listing
            .iter()
            .find(|r| r["file"] == file && r["line"] == line)
    };
    if let Some(r) = row.filter(|r| r["mnemonic"] == name) {
        let bytes = r["bytes"].as_str()?;
        let size = bytes.split_whitespace().count();
        let mode = r["mode"].as_str().unwrap_or("extended");
        text.push_str(&format!(
            "\n{}  {mode}  {bytes} ({size} byte{})",
            r["address"].as_str()?,
            if size == 1 { "" } else { "s" }
        ));
        if let Some(c) = r["cycles"].as_str() {
            text.push_str(&format!("\nCycles: {c}"))
        }
        let flags = if name == "bit" && mode == "Immediate" {
            "Z"
        } else {
            flags
        };
        if !flags.is_empty() {
            text.push_str(&format!("\nFlags: {flags}"))
        }
    } else {
        text.push_str("\nModes: ");
        text.push_str(
            &forms
                .iter()
                .map(|(m, _)| format!("{m:?}"))
                .collect::<Vec<_>>()
                .join(", "),
        );
    }
    Some(response(text))
}

#[test]
fn actual_instruction_and_documentation() {
    let mut p = Project::default();
    p.update(
        "a",
        "*=$1000\n/// screen RAM\n.const screen=$0400\nlda screen,x",
    );
    let show = |col| {
        hover(&p, &["a".into()], "a", 3, col, &Value::Null).unwrap()["contents"]["value"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert!(show(2).contains("BD 00 04"));
    assert!(show(5).contains("screen RAM"));
}
