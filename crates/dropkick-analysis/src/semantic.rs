use crate::{ident, metadata, rows, scan, Project, Symbol};
use dropkick_core::{
    cpu::Cpu,
    lexer::TokenKind as K,
    preproc::{PreprocItem, Preprocessor},
    MemoryFileProvider,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

const TYPES: [&str; 10] = [
    "variable",
    "parameter",
    "function",
    "macro",
    "namespace",
    "struct",
    "enumMember",
    "keyword",
    "comment",
    "label",
];
pub fn legend() -> Value {
    json!({"tokenTypes":TYPES,"tokenModifiers":["declaration","readonly","defaultLibrary"]})
}

/// Preprocess the entry point in assembly order so imports inherit defines and CPU.
#[derive(Default)]
pub(crate) struct Context {
    pub lines: std::collections::BTreeMap<String, BTreeSet<usize>>,
    pub cpus: std::collections::BTreeMap<usize, Cpu>,
}
impl Context {
    pub fn new(p: &Project, files: &[String], file: &str, params: &Value) -> Self {
        let mut vfs = MemoryFileProvider::new();
        for f in files {
            if let Some(text) = p.text(f) {
                vfs.add_text(f, text)
            }
        }
        let strings = |key: &str| {
            params[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let mut pre = Preprocessor::new(&vfs, strings("defines"), strings("libDirs"));
        let root = params["entry"]
            .as_str()
            .filter(|s| p.text(s).is_some())
            .unwrap_or(file);
        let mut ctx = Self::default();
        let mut cpu = Cpu::default();
        // FileBlock enters ROOT in the assembler. Only the CPU and defines persist.
        let mut stack = vec![pre.process_file(root).into_iter()];
        while let Some(items) = stack.last_mut() {
            match items.next() {
                None => {
                    stack.pop();
                }
                Some(PreprocItem::ImportedFile { items, .. }) => stack.push(items.into_iter()),
                Some(PreprocItem::Lines { file: f, lines }) => {
                    let active = ctx.lines.entry(f.clone()).or_default();
                    for (n, text) in lines {
                        active.insert(n - 1);
                        let mut words = text.split_whitespace();
                        if words.next() == Some(".cpu") {
                            cpu = words.next().and_then(Cpu::named).unwrap_or(cpu);
                        }
                        if f == file {
                            ctx.cpus.entry(n - 1).or_insert(cpu);
                        }
                    }
                }
            }
        }
        if !ctx.lines.contains_key(file) && root != file {
            let mut local = params.clone();
            local["entry"] = json!(file);
            return Self::new(p, files, file, &local);
        }
        ctx
    }
    pub fn cpu(&self, line: usize) -> Cpu {
        self.cpus
            .range(..=line)
            .next_back()
            .map(|(_, c)| *c)
            .unwrap_or_default()
    }
}

fn class(s: &Symbol) -> (&'static str, usize) {
    match s.kind.as_str() {
        "macro" | "pseudocommand" => ("macro", 0),
        "function" => ("function", 0),
        "namespace" | "segment" => ("namespace", 0),
        "struct" => ("struct", 0),
        "enum" => ("enumMember", 2),
        "const" => ("variable", 2),
        "var" if s.detail.is_none() && s.parent.is_some() => ("parameter", 0),
        "var" => ("variable", 0),
        _ => ("label", 0),
    }
}

pub fn tokens(p: &Project, files: &[String], file: &str, params: &Value) -> Value {
    let text = p.text(file).unwrap_or_default();
    let source = scan(file, text);
    let context = Context::new(p, files, file, params);
    let active = context.lines.get(file).cloned().unwrap_or_default();
    let mut data = vec![];
    let (mut last, mut previous) = (0, 0);
    for (line, (raw, row)) in text.lines().zip(rows(&source.tokens)).enumerate() {
        let mut push = |col: usize, len: usize, kind: &str, flags: usize| {
            let delta = if last == line { col - previous } else { col };
            data.extend([
                line - last,
                delta,
                len,
                TYPES.iter().position(|&s| s == kind).unwrap(),
                flags,
            ]);
            last = line;
            previous = col;
        };
        if raw.trim_start().starts_with('#') {
            continue;
        }
        if !active.contains(&line) {
            if !raw.trim().is_empty() {
                push(0, raw.encode_utf16().count(), "comment", 0)
            }
            continue;
        }
        let cpu = context.cpu(line);
        let ascii = raw.is_ascii();
        for (i, t) in row.iter().enumerate() {
            let name = ident(t);
            if name.is_empty() {
                continue;
            }
            let col = if ascii {
                t.span.col - 1
            } else {
                crate::column(raw, t)
            };
            if i == 1 && row[0].kind == K::Dot {
                push(col, name.len(), "keyword", 0);
                continue;
            }
            if let Some(target) = p.at(files, file, line, col) {
                let symbol = &p.document(&target.file).unwrap().symbols[target.index];
                let (kind, flags) = class(symbol);
                let declared = target.file == file
                    && line == symbol.line
                    && symbol.end_col == col + name.len();
                push(
                    col,
                    name.len(),
                    if row.get(i + 1).is_some_and(|t| t.kind == K::Dot) {
                        "namespace"
                    } else {
                        kind
                    },
                    flags | usize::from(declared),
                );
            } else if cpu.recognizes(name) && (i == 0 || row[i - 1].kind == K::Colon) {
                push(col, name.len(), "keyword", 4)
            } else if metadata::signatures().iter().any(|f| f.name == name)
                && row.get(i + 1).is_some_and(|t| t.kind == K::LParen)
            {
                push(col, name.len(), "function", 4)
            }
        }
    }
    json!({"data":data})
}

#[test]
fn distinguishes_parameters_instructions_and_inactive_code() {
    let mut p = Project::default();
    p.update(
        "a",
        ".macro draw(color) {\nlda #color\n}\n#if DEBUG\nnop\n#endif",
    );
    let result = tokens(&p, &["a".into()], "a", &Value::Null);
    let data = result["data"].as_array().unwrap();
    let kinds = data
        .as_chunks::<5>()
        .0
        .iter()
        .map(|a| TYPES[a[3].as_u64().unwrap() as usize])
        .collect::<Vec<_>>();
    assert_eq!(
        kinds,
        [
            "keyword",
            "macro",
            "parameter",
            "keyword",
            "parameter",
            "comment"
        ]
    );
}
