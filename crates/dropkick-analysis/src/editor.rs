//! Language Server Protocol results shared by both transports.
use crate::{Project, Symbol};
use serde_json::{json, Value};
pub fn capabilities() -> Value {
    json!({
        "textDocumentSync":1,
        "documentFormattingProvider":true,"documentRangeFormattingProvider":true,
        "inlayHintProvider":true,
        "codeActionProvider":{"codeActionKinds":["quickfix"]},
        "renameProvider":{"prepareProvider":true},
        "semanticTokensProvider":{"full":true,"legend":crate::semantic::legend()},
        "signatureHelpProvider":{"triggerCharacters":["(",",",":"]},
        "completionProvider":{"triggerCharacters":[".","#","[",",","\"","/"]},
        "definitionProvider":true,
        "documentSymbolProvider":true,
        "hoverProvider":true,
        "referencesProvider":true
    })
}
pub fn supported(method: &str) -> bool {
    matches!(
        method,
        "textDocument/formatting"
            | "textDocument/rangeFormatting"
            | "textDocument/inlayHint"
            | "textDocument/codeAction"
            | "textDocument/prepareRename"
            | "textDocument/rename"
            | "textDocument/semanticTokens/full"
            | "textDocument/signatureHelp"
            | "textDocument/completion"
            | "textDocument/definition"
            | "textDocument/hover"
            | "textDocument/documentSymbol"
            | "textDocument/references"
    )
}
pub fn range(line: usize, start: usize, end: usize) -> Value {
    json!({"start":{"line":line,"character":start},"end":{"line":line,"character":end}})
}

fn location(uri: &str, s: &Symbol) -> Value {
    json!({"uri":uri,"range":range(s.line,s.start_col,s.end_col)})
}

pub fn query(
    project: &Project,
    files: &[String],
    uri: &str,
    method: &str,
    params: &Value,
) -> Option<Value> {
    if matches!(method, "textDocument/rename" | "textDocument/prepareRename")
        && files.iter().any(|f| {
            project
                .text(f)
                .is_some_and(|s| s.contains("#if") || s.contains("#importif"))
        })
    {
        // Mask inactive lines without moving UTF-16 ranges. Recheck capture on
        // the same projection, never rewriting another profile's source.
        let ctx = crate::semantic::Context::new(project, files, uri, params);
        let mut view = Project::default();
        let mut active = vec![];
        for file in files {
            if let Some(lines) = ctx.lines.get(file) {
                let masked = project
                    .text(file)?
                    .split('\n')
                    .enumerate()
                    .map(|(n, s)| if lines.contains(&n) { s } else { "" })
                    .collect::<Vec<_>>()
                    .join("\n");
                view.update(file, &masked);
                active.push(file.clone());
            }
        }
        return crate::rename::edit(
            &view,
            &active,
            uri,
            params,
            method == "textDocument/prepareRename",
        );
    }
    let scoped;
    let project = if matches!(
        method,
        "textDocument/definition"
            | "textDocument/references"
            | "textDocument/hover"
            | "textDocument/signatureHelp"
    ) && files.iter().any(|file| {
        project.text(file).is_some_and(|s| {
            s.contains("#if") || s.contains("#importif") || s.contains(".namespace")
        })
    }) {
        let context = crate::semantic::Context::new(project, files, uri, params);
        scoped = project.scoped(files, &context);
        &scoped
    } else {
        project
    };
    let doc = project.document(uri)?;
    if matches!(
        method,
        "textDocument/formatting" | "textDocument/rangeFormatting"
    ) {
        return Some(crate::format::edits(project.text(uri)?, params));
    }
    if method == "textDocument/inlayHint" {
        return Some(crate::listing::hints(project, files, uri, params));
    }
    if method == "textDocument/codeAction" {
        return Some(crate::actions::actions(project, files, uri, params));
    }
    if method == "textDocument/prepareRename" {
        return crate::rename::edit(project, files, uri, params, true);
    }
    if method == "textDocument/rename" {
        return crate::rename::edit(project, files, uri, params, false);
    }
    if method == "textDocument/semanticTokens/full" {
        return Some(crate::semantic::tokens(project, files, uri, params));
    }
    if method == "textDocument/signatureHelp" {
        return crate::signature::help(project, files, uri, params);
    }
    if method == "textDocument/documentSymbol" {
        return Some(Value::Array(
            doc.symbols
                .iter()
                .map(|s| {
                    let kind = match s.kind.as_str() {
                        "function" | "macro" | "pseudocommand" => 12,
                        "const" => 14,
                        "namespace" => 3,
                        "struct" => 23,
                        _ => 13,
                    };
                    json!({"name":s.name,"kind":kind,"location":location(uri,s)})
                })
                .collect(),
        ));
    }
    let pos = &params["position"];
    let line = pos["line"].as_u64()? as usize;
    let col = pos["character"].as_u64()? as usize;
    if method == "textDocument/completion" {
        return Some(crate::completion::complete(
            project, files, uri, line, col, params,
        ));
    }

    if method == "textDocument/hover" {
        return crate::hover::hover(project, files, uri, line, col, params);
    }
    let target = project.at(files, uri, line, col)?;
    let symbol = &project.document(&target.file)?.symbols[target.index];
    match method {
        "textDocument/definition" => Some(location(&target.file, symbol)),
        "textDocument/references" => Some(Value::Array(
            project
                .references(
                    files,
                    &target,
                    params["context"]["includeDeclaration"] == true,
                )
                .iter()
                .map(|r| json!({"uri":r.file,"range":range(r.line,r.start_col,r.end_col)}))
                .collect(),
        )),
        _ => None,
    }
}

#[test]
fn imports_begin_in_global_scope() {
    let mut p = Project::default();
    let files = vec!["main.asm".into(), "lib.asm".into()];
    p.update(
        "main.asm",
        ".namespace Game {\n#import \"lib.asm\"\n}\njsr init\nGame.\njsr Game.init",
    );
    p.update("lib.asm", "#if NEVER\ninit: nop\n#else\ninit: rts\n#endif");
    assert!(query(
        &p,
        &files,
        "main.asm",
        "textDocument/definition",
        &json!({"position":{"line":5,"character":10}})
    )
    .is_none());
    let pos = json!({"entry":"main.asm","position":{"line":3,"character":5}});
    let d = query(&p, &files, "main.asm", "textDocument/definition", &pos).unwrap();
    assert_eq!(d["uri"], "lib.asm");
    assert_eq!(d["range"]["start"]["line"], 3);
    let list = query(
        &p,
        &files,
        "main.asm",
        "textDocument/completion",
        &json!({"position":{"line":4,"character":5}}),
    )
    .unwrap();
    assert!(!list
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["label"] == "init"));
    assert_eq!(p.document("lib.asm").unwrap().symbols[0].path, ["init"]);
}

#[test]
fn profile_rename_skips_disabled_bindings() {
    let mut p = Project::default();
    p.update(
        "a",
        "#if DEV\nvalue: nop\n#else\nvalue: rts\n#endif\njmp value",
    );
    let v = query(
        &p,
        &["a".into()],
        "a",
        "textDocument/rename",
        &json!({"position":{"line":5,"character":6},"defines":["DEV"],"newName":"handler"}),
    )
    .unwrap();
    assert_eq!(v["changes"]["a"].as_array().unwrap().len(), 2);
    assert!(v["changes"]["a"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["range"]["start"]["line"] != 3));
}
