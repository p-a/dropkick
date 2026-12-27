use crate::{completion::prefix, editor::range, metadata, Project, Target};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn valid(name: &str) -> bool {
    name.starts_with(|c: char| c == '_' || c.is_ascii_alphabetic())
        && name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric())
        && !matches!(name, "true" | "false" | "null" | "cmdLineVars" | "PI" | "E")
        && !metadata::signatures()
            .iter()
            .any(|f| f.receiver.is_none() && f.name == name)
        && !dropkick_core::cpu::Cpu::NAMES
            .iter()
            .any(|(_, cpu)| cpu.recognizes(name))
}

// Resolve each prefix of a dotted path independently, preserving @ and qualifiers.
fn bindings(
    p: &Project,
    files: &[String],
    file: &str,
) -> Vec<(usize, usize, usize, Option<Target>)> {
    let mut result = vec![];
    let Some(doc) = p.document(file) else {
        return result;
    };
    for r in &doc.uses {
        let mut start = usize::from(r.name.starts_with('@'));
        for part in r.name[start..].split('.') {
            let end = start + part.len();
            let target = p.lookup(files, doc, r.line, &r.name[..end], &r.scope);
            result.push((r.line, r.start_col + start, r.start_col + end, target));
            start = end + 1;
        }
    }
    result
}

pub fn edit(
    p: &Project,
    files: &[String],
    uri: &str,
    params: &Value,
    prepare: bool,
) -> Option<Value> {
    let line = params["position"]["line"].as_u64()? as usize;
    let col = params["position"]["character"].as_u64()? as usize;
    let doc = p.document(uri)?;
    let (start, end, target) = if let Some((index, s)) = doc
        .symbols
        .iter()
        .enumerate()
        .find(|(_, s)| s.line == line && (s.start_col..s.end_col).contains(&col))
    {
        (
            s.start_col,
            s.end_col,
            Target {
                file: uri.into(),
                index,
            },
        )
    } else {
        let (_, start, end, binding) = bindings(p, files, uri)
            .into_iter()
            .find(|(l, a, b, _)| *l == line && (*a..*b).contains(&col))?;
        (start, end, binding?)
    };
    let s = &p.document(&target.file)?.symbols[target.index];
    if matches!(
        s.kind.as_str(),
        "segment" | "multilabel" | "struct" | "enum"
    ) || !valid(&s.name)
    {
        return None;
    }
    let all = || {
        files
            .iter()
            .filter_map(|f| p.document(f))
            .flat_map(|d| &d.symbols)
    };
    if all().filter(|other| other.path == s.path).count() != 1 {
        return None;
    }
    if prepare {
        return Some(json!({"range":range(line,start,end),"placeholder":s.name}));
    }
    let name = params["newName"].as_str()?;
    if !valid(name) || name == s.name {
        return None;
    }
    let mut path = s.path.clone();
    *path.last_mut()? = name.to_owned();
    if all().any(|other| other.path == path) {
        return None;
    }
    let mut changes = BTreeMap::new();
    let mut candidate = Project::default();
    for file in files {
        let mut spans = BTreeSet::new();
        if *file == target.file {
            spans.insert((s.line, s.start_col, s.end_col));
        }
        for (row, a, b, resolved) in bindings(p, files, file) {
            if resolved.as_ref() == Some(&target) {
                spans.insert((row, a, b));
            }
        }
        let mut text = p.text(file)?.to_string();
        let starts: Vec<_> = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let mut edits = vec![];
        for (row, a, b) in spans.into_iter().rev() {
            let raw = p.line(file, row)?;
            let bytes = starts[row] + prefix(raw, a).len()..starts[row] + prefix(raw, b).len();
            if text.get(bytes.clone())? != s.name {
                return None;
            }
            text.replace_range(bytes, name);
            edits.push(json!({"range":range(row,a,b),"newText":name}));
        }
        if !edits.is_empty() {
            changes.insert(file, edits);
        }
        candidate.update(file, &text);
    }
    // Reject capture in either direction, including references in nested scopes.
    for file in files {
        let before = p.document(file)?;
        let after = candidate.document(file)?;
        if after.symbols.len() != before.symbols.len() || after.issues.len() > before.issues.len() {
            return None;
        }
        let targets = |project: &Project| {
            bindings(project, files, file)
                .into_iter()
                .map(|(_, _, _, t)| t)
        };
        if !targets(p).eq(targets(&candidate)) {
            return None;
        }
    }
    Some(json!({"changes":changes}))
}

#[test]
fn rename_preserves_scope_and_strings() {
    let mut p = Project::default();
    let files = ["a".into(), "b".into()];
    p.update("a", ".namespace Game { init: rts }");
    p.update("b", "jsr Game.init // init\n.text \"init\"");
    let rename = |new| {
        edit(
            &p,
            &files,
            "b",
            &json!({"position":{"line":0,"character":10},"newName":new}),
            false,
        )
    };
    let result = rename("start").unwrap();
    assert_eq!(result["changes"]["b"].as_array().unwrap().len(), 1);
    assert_eq!(result["changes"]["b"][0]["range"]["start"]["character"], 9);
    assert!(rename("lda").is_none());
    p.update("a", ".const n=4\n.macro paint(x){ lda #n }");
    assert!(edit(
        &p,
        &files,
        "a",
        &json!({"position":{"line":0,"character":7},"newName":"x"}),
        false
    )
    .is_none());
}
