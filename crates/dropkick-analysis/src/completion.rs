use crate::{metadata, Project, Symbol};
use dropkick_core::cpu::Cpu;
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(crate) fn prefix(text: &str, col: usize) -> &str {
    let mut width = 0;
    for (offset, ch) in text.char_indices() {
        width += ch.len_utf16();
        if width > col {
            return &text[..offset];
        }
    }
    text
}

pub(crate) fn cpu_at(project: &Project, file: &str, line: usize) -> Cpu {
    (0..=line)
        .rev()
        .find_map(|i| {
            let mut words = project.line(file, i)?.split_whitespace();
            if words.next()? != ".cpu" {
                return None;
            }
            Cpu::named(words.next()?)
        })
        .unwrap_or_default()
}

pub(crate) fn receiver<'a>(
    p: &'a Project,
    files: &[String],
    file: &str,
    mut symbol: &'a Symbol,
) -> Option<&'a str> {
    let mut owner = file.to_string();
    for _ in 0..8 {
        if let Some(ty) = direct_type(symbol) {
            return Some(ty);
        }
        let alias = symbol.detail.as_deref()?.strip_prefix('=')?.trim();
        let target = p.resolve(files, &owner, symbol.line, alias)?;
        symbol = &p.document(&target.file)?.symbols[target.index];
        owner = target.file;
    }
    None
}

fn direct_type(s: &Symbol) -> Option<&str> {
    let rhs = s.detail.as_deref()?.strip_prefix('=')?.trim();
    if rhs.starts_with('"') {
        return Some("String");
    }
    let (name, _) = rhs.split_once('(')?;
    Some(match name.trim() {
        "LoadFile" => "LoadBinary",
        name => name,
    })
}

fn canonical(key: &str) -> &str {
    match key {
        "fillbyte" => "fillByte",
        "allowoverlap" => "allowOverlap",
        "startafter" => "startAfter",
        "outprg" => "outPrg",
        "outbin" => "outBin",
        key => key,
    }
}

pub fn complete(
    project: &Project,
    files: &[String],
    file: &str,
    line: usize,
    col: usize,
    params: &Value,
) -> Value {
    let Some(raw) = project.line(file, line) else {
        return json!([]);
    };
    let before = prefix(raw, col);
    let mut items = BTreeMap::new();
    let mut add = |name: &str, kind: u8, detail: &str| {
        items
            .entry(name.to_string())
            .or_insert_with(|| json!({"label":name,"kind":kind,"detail":detail}));
    };
    let code = before.trim_start();
    let directive = code.split_whitespace().next().unwrap_or("");
    let field = code.rsplit(['[', ',']).next().unwrap_or("").trim();
    let segment = code.contains("segments=") || field.starts_with("segments ");
    let context = crate::semantic::Context::new(project, files, file, params);
    let scoped = project.scoped(files, &context);
    let project = &scoped;
    let mut symbols = files
        .iter()
        .filter_map(|f| project.document(f))
        .flat_map(|d| {
            let active = context.lines.get(&d.file);
            d.symbols
                .iter()
                .filter(move |s| active.is_some_and(|lines| lines.contains(&s.line)))
        });
    let tail = before
        .rsplit(|c: char| !c.is_ascii_alphanumeric() && !"_@.".contains(c))
        .next()
        .unwrap_or("");
    if before.contains("//") {
        return json!([]);
    }
    if directive == ".cpu" && code.contains(char::is_whitespace) {
        for &(name, _) in Cpu::NAMES {
            if name != "_45gs02" || params["strict"] != true {
                add(name, 20, "CPU")
            }
        }
    } else if segment && (code.matches('"').count() % 2 == 1 || field.ends_with('=')) {
        for s in symbols.filter(|s| s.kind == "segment") {
            add(&s.name, 9, "segment");
        }
    } else if field.starts_with("type=") && directive == ".file" {
        for name in ["prg", "bin"] {
            add(name, 12, "output type")
        }
    } else if field.starts_with("format=") && directive == ".disk" {
        for name in ["d64", "g64", "d81", "speeddos", "dolphindos"] {
            add(name, 12, "disk format")
        }
    } else if before.matches('"').count() % 2 == 1 {
        for path in params["paths"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            add(path, if path.ends_with('/') { 19 } else { 17 }, "import")
        }
    } else if code.contains('[') && !code.contains(']') && !field.contains('=') {
        for &(name, seg, f) in dropkick_core::assembler::PARAMETERS {
            if (seg && matches!(directive, ".segment" | ".segmentdef"))
                || (f && directive == ".file")
            {
                add(canonical(name), 10, "parameter")
            }
        }
        let extra: &[&str] = match directive {
            ".disk" => &["filename", "tracks", "format", "name", "id"],
            ".segmentout" => &["segments"],
            ".segment" | ".segmentdef" | ".file" => &["modify", "prgFiles", "sidFiles"],
            _ => &[],
        };
        for key in extra {
            add(key, 10, "parameter")
        }
    } else if code.starts_with('#') && !code.contains(char::is_whitespace) {
        for key in [
            "import",
            "importif",
            "importonce",
            "define",
            "undef",
            "if",
            "else",
            "elif",
            "endif",
        ] {
            add(key, 14, "preprocessor")
        }
    } else if tail.starts_with('.') {
        for key in metadata::DIRECTIVES {
            add(key, 14, "directive")
        }
    } else if let Some((owner, _)) = tail.rsplit_once('.') {
        if let Some(target) = project.resolve(files, file, line, owner) {
            let s = &project.document(&target.file).unwrap().symbols[target.index];
            for member in symbols
                .by_ref()
                .filter(|m| m.path.len() == s.path.len() + 1 && m.path.starts_with(&s.path))
            {
                add(&member.name, 5, &member.kind)
            }
            if let Some(ty) = receiver(project, files, &target.file, s) {
                for method in metadata::signatures()
                    .iter()
                    .filter(|m| m.receiver == Some(ty))
                {
                    add(
                        method.name,
                        2,
                        &format!("{ty}.{}({})", method.name, method.parameters.join(", ")),
                    )
                }
            }
        }
        if owner == "cmdLineVars" {
            for m in metadata::signatures()
                .iter()
                .filter(|m| m.receiver == Some("Hashtable"))
            {
                add(m.name, 2, "Hashtable")
            }
        }
    } else {
        let local_scope = project
            .document(file)
            .and_then(|d| d.line_scopes.get(line))
            .map(Vec::as_slice)
            .unwrap_or_default();
        let scope = local_scope;
        let explicit = tail.starts_with('@');
        for s in symbols {
            let parent = &s.path[..s.path.len() - 1];
            if (explicit && !parent.is_empty()) || !scope.starts_with(parent) {
                continue;
            }
            let kind = match s.kind.as_str() {
                "function" | "macro" | "pseudocommand" => 3,
                "namespace" => 9,
                "const" => 21,
                _ => 6,
            };
            add(&s.name, kind, &s.kind)
        }
        if code == tail
            || code
                .rsplit_once(':')
                .is_some_and(|(_, rest)| rest.trim_start() == tail)
        {
            for name in metadata::instructions(context.cpu(line)) {
                add(name, 14, "instruction")
            }
        }
        for name in params["labels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !name.contains('.') {
                add(name, 6, "assembled label")
            }
        }
        for f in metadata::signatures()
            .iter()
            .filter(|f| f.receiver.is_none())
        {
            add(
                f.name,
                3,
                &format!("{}({})", f.name, f.parameters.join(", ")),
            );
        }
        for name in ["true", "false", "PI", "E", "cmdLineVars"] {
            add(name, 21, "built-in")
        }
    }
    Value::Array(items.into_values().collect())
}

#[test]
fn namespace_cpu_and_receivers() {
    let mut p = Project::default();
    let files = ["a".to_owned()];
    p.update("a",".namespace Game { init: rts }\n.var xs=List()\nGame.\nxs.\n.cpu _65c02\nst\n.segment Code [start=$4000]\n.file [segments=\"C");
    for (line, name) in [(2, "init"), (3, "shuffle"), (5, "stz"), (7, "Code")] {
        let list = complete(&p, &files, "a", line, 99, &Value::Null);
        assert!(
            list.as_array().unwrap().iter().any(|v| v["label"] == name),
            "{name}"
        );
    }
}

#[test]
fn active_imports_inherit_cpu_and_defines() {
    let mut p = Project::default();
    let files = vec!["lib.asm".to_string(), "main.asm".to_string()];
    p.update("main.asm",".cpu _65c02\n#define YES\n.namespace Game {\n.const visible=2\n#import \"lib.asm\"\n}\n#importif NEVER \"off.asm\"");
    p.update(
        "lib.asm",
        "#if YES\n.var xs=List()\n.var alias=xs\n#else\n.const hidden=0\n#endif\nst\nalias.",
    );
    let params = json!({"entry":"main.asm"});
    let names = complete(&p, &files, "lib.asm", 6, 2, &params);
    for expected in ["stz", "xs"] {
        assert!(
            names
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["label"] == expected),
            "{expected}"
        );
    }
    assert!(!names
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["label"] == "hidden" || v["label"] == "visible"));
    let methods = complete(&p, &files, "lib.asm", 7, 6, &params);
    assert!(methods
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["label"] == "shuffle"));
}
