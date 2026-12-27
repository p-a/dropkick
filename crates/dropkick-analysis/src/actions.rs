use crate::{completion::cpu_at, editor::range, metadata, Project};
use serde_json::{json, Value};

fn distance(a: &str, b: &str) -> usize {
    if a.len() > 128 || b.len() > 128 {
        return usize::MAX;
    }
    let mut scores: Vec<_> = (0..=b.len()).collect();
    for (i, c) in a.bytes().enumerate() {
        let mut diagonal = i;
        scores[0] = i + 1;
        for (j, d) in b.bytes().enumerate() {
            let next = (diagonal + usize::from(!c.eq_ignore_ascii_case(&d)))
                .min(1 + scores[j].min(scores[j + 1]));
            diagonal = std::mem::replace(&mut scores[j + 1], next);
        }
    }
    scores[b.len()]
}

fn near<'a>(name: &str, names: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    names
        .filter(|s| *s != name)
        .map(|s| (distance(name, s), s))
        .filter(|(d, _)| *d <= name.len().div_ceil(4).min(3))
        .min()
        .map(|(_, s)| s)
}

fn expand(raw: &str) -> Option<String> {
    let (source, comment) = raw.split_once("//").unwrap_or((raw, ""));
    let code = source.trim_start();
    let indent = &source[..source.len() - code.len()];
    let (op, operand) = code.split_once(char::is_whitespace)?;
    let inv = match op.to_ascii_lowercase().as_str() {
        "beq" => "bne",
        "bne" => "beq",
        "bcc" => "bcs",
        "bcs" => "bcc",
        "bmi" => "bpl",
        "bpl" => "bmi",
        "bvc" => "bvs",
        "bvs" => "bvc",
        _ => return None,
    };
    let operand = operand.trim();
    if operand.is_empty()
        || !operand
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.$@".contains(c))
    {
        return None;
    }
    let suffix = if comment.is_empty() {
        String::new()
    } else {
        format!(" //{comment}")
    };
    Some(format!("{indent}{inv} *+5\n{indent}jmp {operand}{suffix}"))
}

pub fn actions(p: &Project, files: &[String], file: &str, params: &Value) -> Value {
    let mut result = vec![];
    for diag in params["context"]["diagnostics"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let Some(line) = diag["range"]["start"]["line"].as_u64().map(|n| n as usize) else {
            continue;
        };
        let Some(raw) = p.line(file, line) else {
            continue;
        };
        let message = diag["message"].as_str().unwrap_or_default();
        let name = message.split('\'').nth(1).unwrap_or_default();
        let cpu = cpu_at(p, file, line);
        let change = |title: String, a, b, new: &str| json!({"kind":"quickfix","title":title,"edit":{"changes":{(file):[{"range":range(line,a,b),"newText":new}]}}});
        let explain = |title: &str, reason: String| json!({"title":title,"kind":"quickfix","disabled":{"reason":reason}});
        if message.contains("Branch target out of range") {
            if let Some(new) = expand(raw) {
                result.push(change(
                    "Invert branch and jump to target".into(),
                    0,
                    raw.encode_utf16().count(),
                    &new,
                ))
            }
            continue;
        }
        if message.contains("Invalid addressing mode") {
            let forms = cpu
                .forms(name)
                .iter()
                .map(|(m, _)| format!("{m:?}"))
                .collect::<Vec<_>>()
                .join(", ");
            if !forms.is_empty() {
                result.push(explain(
                    "Show valid addressing modes",
                    format!("{name}: {forms}"),
                ))
            }
        }
        if message.contains("5.25") || message.contains("KickAssembler") {
            result.push(explain("Explain compatibility restriction",format!("{message}. Strict mode checks portability to KickAssembler 5.25. Disable dropkick.strictKickass only for Dropkick-specific projects.")))
        }
        if message.starts_with("Unknown instruction") {
            let cpus = dropkick_core::cpu::Cpu::NAMES
                .iter()
                .filter(|(_, c)| c.recognizes(name))
                .map(|(n, _)| *n)
                .collect::<Vec<_>>();
            if !cpus.is_empty() {
                result.push(explain(
                    "Show compatible CPUs",
                    format!("{name} is supported by {}", cpus.join(", ")),
                ))
            }
        }
        let mut old = name;
        let new = if message.starts_with("Unknown directive") {
            near(
                name.trim_start_matches('.'),
                metadata::DIRECTIVES.iter().copied(),
            )
            .map(|s| format!(".{s}"))
        } else if message.starts_with("Unknown symbol") {
            near(
                name,
                files
                    .iter()
                    .filter_map(|f| p.document(f))
                    .flat_map(|d| &d.symbols)
                    .map(|s| s.name.as_str())
                    .filter(|s| p.resolve(files, file, line, s).is_some()),
            )
            .map(str::to_owned)
        } else if message.starts_with("Unknown instruction") {
            near(name, metadata::instructions(cpu).iter().map(String::as_str)).map(str::to_owned)
        } else if message.starts_with("File not found") || message.starts_with("Could not read") {
            let Some(path) = raw.split('"').nth(1) else {
                continue;
            };
            old = path;
            let paths = params["paths"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str);
            paths
                .clone()
                .find(|s| s.rsplit('/').next() == path.rsplit('/').next() && *s != path)
                .or_else(|| near(path, paths))
                .map(str::to_owned)
        } else {
            None
        };
        if let Some(new) = new {
            if old.is_empty() {
                continue;
            }
            let Some((idx, _)) = raw.match_indices(old).min_by_key(|(i, _)| {
                raw[..*i]
                    .encode_utf16()
                    .count()
                    .abs_diff(diag["range"]["start"]["character"].as_u64().unwrap_or(0) as usize)
            }) else {
                continue;
            };
            let col = raw[..idx].encode_utf16().count();
            result.push(change(
                format!("Replace {old} with {new}"),
                col,
                col + old.encode_utf16().count(),
                &new,
            ));
        }
    }
    Value::Array(result)
}

#[test]
fn only_expand_simple_branches() {
    assert_eq!(
        expand("  beq done // far").unwrap(),
        "  bne *+5\n  jmp done // far"
    );
    assert!(expand("bne *+200").is_none());
    assert_eq!(
        near("BORDER_COLOUR", ["BORDER_COLOR"].into_iter()),
        Some("BORDER_COLOR")
    );
}
