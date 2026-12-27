//! Standard input/output is reserved for LSP framing.
mod workspace;
use dropkick_analysis::{
    editor::{self, range},
    request,
};
use lsp_server::{Connection, ErrorCode, Message, Notification, Response};
use serde_json::{json, Value};
use workspace::Workspace;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn notify(ws: &mut Workspace, conn: &Connection, n: Notification) -> Result<()> {
    let p = n.params;
    if n.method == "workspace/didChangeWorkspaceFolders" {
        ws.folders(&p["event"]);
        return Ok(());
    }
    if n.method == "workspace/didChangeWatchedFiles" {
        for change in p["changes"].as_array().into_iter().flatten() {
            if let Some(uri) = change["uri"].as_str() {
                ws.invalidate(uri)
            }
        }
        ws.refresh();
        return Ok(());
    }
    let doc = &p["textDocument"];
    let Some(uri) = doc["uri"].as_str() else {
        return Ok(());
    };
    let mut diagnostics = vec![];
    let mut version = Value::Null;
    match n.method.as_str() {
        "textDocument/didOpen" | "textDocument/didChange" => {
            let text = if n.method == "textDocument/didOpen" {
                doc["text"].as_str()
            } else {
                p["contentChanges"]
                    .as_array()
                    .and_then(|c| c.last())
                    .and_then(|v| v["text"].as_str())
            };
            let (Some(text), Some(v)) = (text, doc["version"].as_i64()) else {
                return Ok(());
            };
            if !ws.edit(uri, v, text) {
                return Ok(());
            }
            version = json!(v);
            for issue in &ws.project.document(uri).unwrap().issues {
                diagnostics.push(json!({"range":range(issue.line,issue.character,issue.character),"source":"dropkick","message":issue.message,"severity":1}));
            }
        }
        "textDocument/didClose" => ws.close(uri),
        _ => return Ok(()),
    }
    let mut params = json!({"uri":uri,"diagnostics":diagnostics});
    if !version.is_null() {
        params["version"] = version;
    }
    conn.sender
        .send(Notification::new("textDocument/publishDiagnostics".into(), params).into())?;
    Ok(())
}

fn serve(conn: &Connection) -> Result<()> {
    let mut capabilities = editor::capabilities();
    capabilities["workspace"] =
        json!({"workspaceFolders":{"supported":true,"changeNotifications":true}});
    let init = conn.initialize(capabilities)?;
    // The VS Code bridge supplies ordered snapshots, including files outside the root.
    let mut bridge = dropkick_analysis::Project::default();
    let mut ws = Workspace::default();
    ws.folders(&json!({"added":init["workspaceFolders"]}));
    if ws.roots.is_empty() {
        ws.roots
            .extend(init["rootUri"].as_str().and_then(workspace::local_path));
    }
    if init.pointer("/capabilities/workspace/didChangeWatchedFiles/dynamicRegistration")
        == Some(&json!(true))
    {
        conn.sender.send(lsp_server::Request::new(1.into(),"client/registerCapability".into(),json!({"registrations":[{"id":"dropkick-imports","method":"workspace/didChangeWatchedFiles","registerOptions":{"watchers":[{"globPattern":"**/*.{asm,s,inc,lib,sym,json}"}]}}]})).into())?;
    }
    // A single worker and bounded queue keep navigation responsive during assembly.
    let (send, recv) = std::sync::mpsc::sync_channel::<Box<dyn FnOnce() + Send>>(2);
    std::thread::spawn(move || {
        for job in recv {
            job()
        }
    });
    for message in &conn.receiver {
        match message {
            Message::Request(r) => {
                if conn.handle_shutdown(&r)? {
                    break;
                }
                if r.method == "textDocument/inlayHint" {
                    let uri = r.params["textDocument"]["uri"].as_str().unwrap_or_default();
                    let settings = ws.settings(uri);
                    let entry = workspace::local_name(uri);
                    let sources: Vec<_> = ws
                        .files(uri)
                        .iter()
                        .filter_map(|f| {
                            Some((workspace::local_name(f), ws.project.text(f)?.to_owned()))
                        })
                        .collect();
                    let reply = conn.sender.clone();
                    let id = r.id.clone();
                    if send
                        .try_send(Box::new(move || {
                            let mut project = dropkick_analysis::Project::default();
                            for (file, text) in &sources {
                                project.update(file, text);
                            }
                            let files = sources.into_iter().map(|(f, _)| f).collect::<Vec<_>>();
                            let hints = dropkick_analysis::listing::project_hints(
                                &project, &files, &entry, &r.params, &settings,
                            );
                            let _ = reply.send(Response::new_ok(id, hints).into());
                        }))
                        .is_err()
                    {
                        conn.sender.send(Response::new_ok(r.id, json!([])).into())?;
                    }
                    continue;
                }
                let response = match r.method.as_str() {
                    "dropkick/analysis" => match serde_json::from_value(r.params)
                        .and_then(|req| request::run(&mut bridge, req))
                        .and_then(|v| serde_json::from_slice::<Value>(&v))
                    {
                        Ok(value) => Response::new_ok(r.id, value),
                        Err(err) => Response::new_err(
                            r.id,
                            ErrorCode::InvalidParams as i32,
                            err.to_string(),
                        ),
                    },
                    method if editor::supported(method) => {
                        let uri = r.params["textDocument"]["uri"].as_str().unwrap_or_default();
                        let files = ws.files(uri);
                        Response::new_ok(
                            r.id,
                            editor::query(&ws.project, &files, uri, method, &r.params),
                        )
                    }
                    _ => Response::new_err(r.id, ErrorCode::MethodNotFound as i32, r.method),
                };
                conn.sender.send(response.into())?;
            }
            Message::Notification(n) => notify(&mut ws, conn, n)?,
            Message::Response(_) => {}
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("{}", dropkick_analysis::TOOL_VERSION);
        return Ok(());
    }
    let (conn, io) = Connection::stdio();
    serve(&conn)?;
    drop(conn);
    io.join()?;
    Ok(())
}
