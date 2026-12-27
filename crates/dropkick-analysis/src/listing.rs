//! CPU timing at instruction boundaries. No assumption about VIC-II stalls.
//! NMOS reference: https://www.oxyron.de/html/opcodes02.html
use crate::Project;
use dropkick_core::{
    assembler::{assemble_with_listing, Instruction, Listing},
    cpu::Cpu,
    AssembleOptions, MemoryFileProvider, NoopPluginHost,
};
use serde_json::{json, Value};

pub use dropkick_execution::{cycles, mode};
fn row(file: &str, line: usize, i: &Instruction) -> Value {
    let cpu = Cpu::NAMES
        .iter()
        .find(|(_, c)| *c == i.cpu)
        .map(|(name, _)| name);
    let bytes = i
        .bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ");
    json!({"file":file,"cpu":cpu,"line":line.saturating_sub(1),"address":format!("${:04X}",i.address),
            "bytes":bytes,"cycles":cycles(i),"count":i.count,"mnemonic":i.mnemonic,
            "mode":mode(i).map(|m|format!("{m:?}"))})
}
pub fn rows(list: &Listing) -> Vec<Value> {
    list.first.iter().map(|((f, l), i)| row(f, *l, i)).collect()
}
pub fn snapshot(list: &Listing) -> Value {
    use dropkick_core::preproc::PreprocItem;
    fn flatten(items: &[PreprocItem], result: &mut Vec<Value>) {
        for item in items {
            match item {
                PreprocItem::ImportedFile { items, .. } => flatten(items, result),
                PreprocItem::Lines { file, lines } => result.extend(
                    lines
                        .iter()
                        .map(|(line, text)| json!({"file":file,"line":line-1,"text":text})),
                ),
            }
        }
    }
    let mut source = vec![];
    flatten(&list.source, &mut source);
    let emissions = list
        .emissions
        .iter()
        .map(|(span, i, call)| {
            let mut r = row(&span.file, span.line, i);
            r["call"] = json!(call);
            r
        })
        .collect::<Vec<_>>();
    let blocks = list
        .blocks
        .iter()
        .zip(&list.block_bytes)
        .map(|((segment, name, start, size, virtual_, span),data)| {
            let bytes=data.iter().map(|b|format!("{b:02X}")).collect::<String>();
            json!({"bytes":bytes,"segment":segment,"name":name,"start":start,"size":size,"virtual":virtual_,
        "file":span.file.as_ref(),"line":span.line.saturating_sub(1)})
        })
        .collect::<Vec<_>>();
    let definitions=list.definitions.iter().map(|(name,s)|(name.clone(),json!({"file":s.file.as_ref(),"line":s.line.saturating_sub(1),"column":s.col.saturating_sub(1)}))).collect::<serde_json::Map<_,_>>();
    let checks=list.checks.iter().map(|(s,name,passed,message)|json!({"file":s.file.as_ref(),"line":s.line.saturating_sub(1),"name":name,"passed":passed,"message":message})).collect::<Vec<_>>();
    json!({"checks":checks,"definitions":definitions,"listing":rows(list),"emissions":emissions,"blocks":blocks,"source":source,"truncated":list.truncated})
}

// Standalone LSP only. The extension supplies its live build, including unsaved dependencies.
pub fn assemble(p: &Project, files: &[String], file: &str) -> Vec<Value> {
    configured(p, files, file, &crate::profile::Settings::default())
}
fn configured(
    p: &Project,
    files: &[String],
    file: &str,
    settings: &crate::profile::Settings,
) -> Vec<Value> {
    let mut vfs = MemoryFileProvider::new();
    for f in files {
        if let Some(source) = p.text(f) {
            vfs.add_text(f, source)
        }
    }
    let mut out = Listing::new();
    assemble_with_listing(
        file,
        &vfs,
        &mut NoopPluginHost,
        &AssembleOptions {
            defines: settings.defines.clone().unwrap_or_default(),
            lib_dirs: settings.lib_dirs.clone().unwrap_or_default(),
            strict_kickass: settings.strict_kickass.unwrap_or_default(),
            ..Default::default()
        },
        Some(&mut out),
    );
    rows(&out)
}

pub fn hints(p: &Project, files: &[String], file: &str, params: &Value) -> Value {
    project_hints(p, files, file, params, &crate::profile::Settings::default())
}
pub fn project_hints(
    p: &Project,
    files: &[String],
    file: &str,
    params: &Value,
    settings: &crate::profile::Settings,
) -> Value {
    let start = params["range"]["start"]["line"].as_u64().unwrap_or(0);
    let end = params["range"]["end"]["line"].as_u64().unwrap_or(u64::MAX);
    let mut result = vec![];
    for row in configured(p, files, file, settings) {
        let Some(line) = row["line"].as_u64() else {
            continue;
        };
        if row["file"] != file || line < start || line > end {
            continue;
        }
        let character = p
            .line(file, line as usize)
            .unwrap_or_default()
            .encode_utf16()
            .count();
        let mut label = format!(
            "{}  {}",
            row["address"].as_str().unwrap(),
            row["bytes"].as_str().unwrap()
        );
        if let Some(c) = row["cycles"].as_str() {
            label.push_str(&format!("  {c}c"))
        }
        result.push(json!({"position":{"line":line,"character":character},"label":label,"paddingLeft":true}));
    }
    Value::Array(result)
}

#[test]
fn uses_real_bytes_and_branch_pages() {
    let mut p = Project::default();
    p.update("a", "*=$10fb\nlda $1234,x\nbne next\nnext: .byte $60");
    let rows = assemble(&p, &["a".into()], "a");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["bytes"], "BD 34 12");
    assert_eq!(rows[0]["cycles"], "4–5");
    assert_eq!(rows[1]["cycles"], "2–3");
    // $a9 is also the immediate LDA opcode, but here it is an operand.
    p.update("a", "*=$1000\nlda $12a9,x");
    assert_eq!(assemble(&p, &["a".into()], "a")[0]["mode"], "AbsoluteX");
    p.update("a", "*=$10fe\nbne $10fd");
    assert_eq!(assemble(&p, &["a".into()], "a")[0]["cycles"], "2–4");
}

#[test]
fn configured_hints_use_defines_and_library_imports() {
    let mut p = Project::default();
    p.update(
        "src/main.asm",
        "*=$1000\n#if FLAG\n#import \"lib.asm\"\nlda #num\n#endif",
    );
    p.update("inc/lib.asm", ".const num=42");
    let settings = crate::profile::Settings {
        defines: Some(vec!["FLAG".into()]),
        lib_dirs: Some(vec!["inc".into()]),
        ..Default::default()
    };
    let rows = project_hints(
        &p,
        &["src/main.asm".into(), "inc/lib.asm".into()],
        "src/main.asm",
        &json!({}),
        &settings,
    );
    assert!(rows.to_string().contains("A9 2A"), "{rows}");
}

#[test]
fn wdc_bit_indexed_page_crossing() {
    let mut p = Project::default();
    p.update("a", ".cpu _65c02\n*=$1000\nbit $20ff,x\nbit $2000,x");
    let rows = assemble(&p, &["a".into()], "a");
    assert_eq!(rows[0]["bytes"], "3C FF 20");
    assert_eq!(rows[0]["cycles"], "4–5");
    assert_eq!(rows[1]["cycles"], "4");
}
