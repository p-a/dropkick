use crate::{
    completion::{prefix, receiver},
    metadata, Project, Symbol,
};
use serde_json::{json, Value};

pub(crate) fn documentation(project: &Project, file: &str, s: &Symbol) -> String {
    let mut lines: Vec<_> = (0..s.line)
        .rev()
        .map_while(|i| {
            project
                .line(file, i)?
                .trim_start()
                .strip_prefix("///")
                .map(str::trim)
        })
        .collect();
    lines.reverse();
    lines.join("\n")
}

fn active_call(input: &str) -> Option<(&str, usize)> {
    let mut stack = vec![];
    let mut quote = None;
    let mut escape = false;
    for (i, c) in input.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if let Some(q) = quote {
            if c == q {
                quote = None
            }
            if c == '\\' {
                escape = true
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '/' if input[i..].starts_with("//") => return None,
            '(' | '[' => {
                let name = input[..i]
                    .trim_end()
                    .rsplit(|ch: char| !ch.is_ascii_alphanumeric() && !"_.@".contains(ch))
                    .next()?;
                stack.push((if c == '(' { name } else { "" }, 0));
            }
            ')' | ']' => {
                stack.pop();
            }
            ',' => {
                if let Some((_, n)) = stack.last_mut() {
                    *n += 1
                }
            }
            _ => {}
        }
    }
    stack.into_iter().rev().find(|(name, _)| !name.is_empty())
}

pub fn help(p: &Project, files: &[String], file: &str, params: &Value) -> Option<Value> {
    let line = params["position"]["line"].as_u64()? as usize;
    let col = params["position"]["character"].as_u64()? as usize;
    let before = prefix(p.line(file, line)?, col);
    let mut input = before.to_owned();
    for n in (line.saturating_sub(24)..line).rev() {
        if active_call(&input).is_some() {
            break;
        }
        let prev = p.line(file, n)?.split("//").next()?.trim_end();
        if !prev.ends_with([',', '(']) {
            break;
        }
        input = format!("{prev} {input}");
    }
    let (name, active) = active_call(&input).or_else(|| {
        let (cmd, args) = before.trim_start().split_once(char::is_whitespace)?;
        Some((cmd, args.matches(':').count()))
    })?;
    let (args, doc, separator) = if let Some(t) = p.resolve(files, file, line, name) {
        let s = &p.document(&t.file)?.symbols[t.index];
        if !matches!(s.kind.as_str(), "function" | "macro" | "pseudocommand") {
            return None;
        }
        let pseudo = s.kind == "pseudocommand";
        let args = s
            .detail
            .as_deref()
            .unwrap_or("")
            .trim_matches(['(', ')'])
            .split([',', ':'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        (
            args,
            documentation(p, &t.file, s),
            if pseudo { " : " } else { ", " },
        )
    } else {
        let (ty, leaf) = if let Some((owner, method)) = name.rsplit_once('.') {
            let ty = if owner == "cmdLineVars" {
                "Hashtable"
            } else {
                let t = p.resolve(files, file, line, owner)?;
                receiver(p, files, &t.file, &p.document(&t.file)?.symbols[t.index])?
            };
            (Some(ty), method)
        } else {
            (None, name)
        };
        let f = metadata::signatures()
            .iter()
            .find(|f| f.name == leaf && f.receiver == ty)?;
        (f.parameters.clone(), String::new(), ", ")
    };
    let label = if separator == " : " {
        format!("{name} {}", args.join(separator))
    } else {
        format!("{name}({})", args.join(separator))
    };
    let parameters = args
        .iter()
        .map(|arg| json!({"label":arg}))
        .collect::<Vec<_>>();
    Some(
        json!({"activeSignature":0,"activeParameter":active.min(args.len().saturating_sub(1)),
        "signatures":[{"label":label,"documentation":doc,"parameters":parameters}]}),
    )
}

#[test]
fn nested_arguments_and_optional_values() {
    let mut p = Project::default();
    let files = ["a".to_owned()];
    p.update(
        "a",
        "/// plot\n.macro draw(x,y,z) {}\ndraw(min(1,2), \"a,b\", \nLoadBinary(\"file\", ",
    );
    for (line, label, n) in [(2, "draw(x, y, z)", 2), (3, "LoadBinary(Text, [Text])", 1)] {
        let h = help(
            &p,
            &files,
            "a",
            &json!({"position":{"line":line,"character":99}}),
        )
        .unwrap();
        assert_eq!(h["signatures"][0]["label"], label);
        assert_eq!(h["activeParameter"], n);
    }
}
