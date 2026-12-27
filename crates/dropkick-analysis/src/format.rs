//! Conservative line edits. Unrecognized syntax, data tables and macros are opaque.
use crate::{editor::range, metadata};
use serde_json::{json, Value};

fn case(text: &str, style: &Value) -> String {
    match style.as_str() {
        Some("upper") => text.to_ascii_uppercase(),
        Some("lower") => text.to_ascii_lowercase(),
        _ => text.to_owned(),
    }
}
fn hex(text: &str, style: &Value) -> String {
    let mut result = String::new();
    let mut digits = false;
    for c in text.chars() {
        if digits && c.is_ascii_hexdigit() {
            result.push_str(&case(&c.to_string(), style))
        } else {
            digits = c == '$';
            result.push(c)
        }
    }
    result
}
fn pad(text: &mut String, col: usize) {
    text.push_str(&" ".repeat(col.saturating_sub(text.chars().count()).max(1)));
}

pub fn edits(text: &str, params: &Value) -> Value {
    let opts = &params["options"];
    let number = |key: &str, default| opts[key].as_u64().unwrap_or(default).min(160) as usize;
    let width = number("tabSize", 4);
    let tab = if opts["insertSpaces"] == false {
        "\t".into()
    } else {
        " ".repeat(width)
    };
    let start = params["range"]["start"]["line"].as_u64().unwrap_or(0) as usize;
    let end = params["range"]["end"]["line"].as_u64().unwrap_or(u64::MAX) as usize;
    let mut result = vec![];
    let mut depth = 0usize;
    let mut protect = None;
    let mut disabled = false;
    let mut comment = false;
    for (n, line) in text.lines().enumerate() {
        let raw = line.trim();
        if raw == "// format off" {
            disabled = true
        }
        if raw == "// format on" {
            disabled = false;
            continue;
        }
        if comment || raw.contains("/*") {
            comment = !raw.contains("*/");
            continue;
        }
        let (body, note) = raw
            .split_once("//")
            .map_or((raw, None), |(body, note)| (body.trim_end(), Some(note)));
        if body.is_empty() || body.starts_with('#') {
            continue;
        }
        let before = depth;
        let mut quote = None;
        let mut escape = false;
        for c in body.chars() {
            if escape {
                escape = false;
                continue;
            }
            if let Some(q) = quote {
                if c == '\\' {
                    escape = true
                }
                if c == q {
                    quote = None
                }
            } else {
                match c {
                    '"' | '\'' => quote = Some(c),
                    '{' => depth = (depth + 1).min(64),
                    '}' => depth = depth.saturating_sub(1),
                    _ => {}
                }
            }
        }
        if matches!(
            body.split_whitespace().next(),
            Some(".macro" | ".pseudocommand" | ".function")
        ) {
            protect = Some(before);
            if body.contains('{') && depth == before {
                protect = None
            }
            continue;
        }
        if let Some(level) = protect {
            if depth <= level && body.contains('}') {
                protect = None
            }
            continue;
        }
        if disabled || n < start || n > end || body.contains(['"', '\'', ';']) || !body.is_ascii() {
            continue;
        }
        let indent = tab.repeat(if body.starts_with('}') {
            before.saturating_sub(1)
        } else {
            before
        });
        let mut out = indent.clone();
        let mut words = body.split_whitespace();
        let mut rest = body;
        let mut op = words.next().unwrap();
        if op.ends_with(':') {
            out.push_str(op);
            rest = body[op.len()..].trim_start();
            op = words.next().unwrap_or("");
        }
        let operand = if op.is_empty() {
            ""
        } else {
            rest[op.len()..].trim_start()
        };
        if let Some(directive) = op.strip_prefix('.') {
            if !metadata::DIRECTIVES.contains(&directive)
                || matches!(
                    op,
                    ".byte" | ".word" | ".dword" | ".text" | ".fill" | ".import" | ".align"
                )
            {
                continue;
            }
            if out != indent {
                continue;
            }
            out.push_str(op);
            if !operand.is_empty() {
                out.push_str(&" ".repeat(number("directiveSpace", 1).max(1)));
                out.push_str(operand);
            }
            if out.ends_with(" {") && opts["braces"] == "nextLine" && note.is_none() {
                out.truncate(out.len() - 2);
                out.push_str(if text.contains("\r\n") { "\r\n" } else { "\n" });
                out.push_str(&indent);
                out.push('{');
            }
        } else if matches!(op, "{" | "}") && operand.is_empty() {
            if out != indent {
                out.push(' ');
            }
            out.push_str(op)
        } else if !op.is_empty() {
            if !dropkick_core::cpu::is_mnemonic(op) || body.contains(['{', '}']) {
                continue;
            }
            pad(&mut out, indent.len() + number("opcodeColumn", 8));
            // 5.25 parses upper-case opcodes as pseudocommands.
            if params["strict"] == true && opts["opcodeCase"] == "upper" {
                out.push_str(op);
            } else {
                out.push_str(&case(op, &opts["opcodeCase"]));
            }
            if !operand.is_empty() {
                pad(&mut out, indent.len() + number("operandColumn", 14));
                out.push_str(&hex(operand, &opts["hexCase"]));
            }
        }
        if let Some(note) = note {
            pad(&mut out, number("commentColumn", 36));
            out.push_str("//");
            out.push_str(note.trim_end());
        }
        if out != line {
            result.push(json!({"range":range(n,0,line.encode_utf16().count()),"newText":out}));
        }
    }
    Value::Array(result)
}

#[test]
fn keeps_verbatim_regions_and_respects_ranges() {
    let text="start: lda #$af // color\n.byte  1,  2\n.macro Draw() {\nlda #$ab\n}\n// format off\nlda #1\n// format on\nrts";
    let strict = edits(
        "lda #1",
        &json!({"strict":true,"options":{"opcodeCase":"upper"}}),
    );
    assert!(strict[0]["newText"].as_str().unwrap().contains("lda"));
    let opts = json!({"options":{"opcodeCase":"upper","hexCase":"upper"}});
    let r = edits(text, &opts);
    assert_eq!(r.as_array().unwrap().len(), 2);
    assert!(r[0]["newText"]
        .as_str()
        .unwrap()
        .starts_with("start:  LDA   #$AF"));
    assert_eq!(edits(r[0]["newText"].as_str().unwrap(), &opts), json!([]));
    assert_eq!(
        edits(
            text,
            &json!({"range":{"start":{"line":1},"end":{"line":7}}})
        ),
        json!([])
    );
}
