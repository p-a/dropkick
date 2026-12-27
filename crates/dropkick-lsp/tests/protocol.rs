use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn editor_session_over_stdio() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_dropkick-lsp"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let uri = "untitled:edit";
    let doc = json!({"uri":uri,"version":2});
    let pos = json!({"textDocument":doc,"position":{"line":1,"character":6}});
    let messages = [
        json!({"method":"initialize","params":{"capabilities":{}},"id":1}),
        json!({"method":"initialized","params":{}}),
        json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"languageId":"dropkick","text":".const x = ("}}}),
        json!({"method":"textDocument/didChange","params":{"textDocument":doc,"contentChanges":[{"text":"start: nop\njmp start"}]}}),
        json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":1},"contentChanges":[{"text":""}]}}),
        json!({"method":"textDocument/definition","params":pos,"id":2}),
        json!({"method":"textDocument/hover","params":pos,"id":3}),
        json!({"method":"textDocument/references","params":pos,"id":4}),
        json!({"method":"textDocument/documentSymbol","params":pos,"id":5}),
        json!({"method":"textDocument/didClose","params":{"textDocument":doc}}),
        json!({"method":"textDocument/definition","params":pos,"id":6}),
        json!({"method":"shutdown","id":7,"params":null}),
        json!({"method":"exit","params":null}),
    ];
    for mut message in messages {
        message["jsonrpc"] = json!("2.0");
        let body = message.to_string();
        write!(input, "Content-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let mut reader = std::io::BufReader::new(&output.stdout[..]);
    let mut results = vec![];
    while let Some(message) = lsp_server::Message::read(&mut reader).unwrap() {
        results.push(serde_json::to_value(message).unwrap());
    }
    assert_eq!(results.len(), 10);
    assert_eq!(
        results[0]["result"]["capabilities"]["referencesProvider"],
        true
    );
    assert!(!results[1]["params"]["diagnostics"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(results[2]["params"]["diagnostics"], json!([]));
    assert_eq!(results[3]["result"]["range"]["start"]["line"], 0);
    assert_eq!(results[4]["result"]["contents"]["value"], "label start");
    assert_eq!(results[5]["result"].as_array().unwrap().len(), 1);
    assert_eq!(results[6]["result"][0]["name"], "start");
    assert_eq!(results[7]["params"]["diagnostics"], json!([]));
    assert_eq!(results[8]["result"], Value::Null);
    assert_eq!(results[9]["id"], 7);
}

#[test]
fn watcher_registration_and_background_hints() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_dropkick-lsp"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut reader = std::io::BufReader::new(child.stdout.take().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while let Some(m) = lsp_server::Message::read(&mut reader).unwrap() {
            tx.send(serde_json::to_value(m).unwrap()).unwrap();
        }
    });
    let read = || rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
    let mut send = |mut msg: Value| {
        msg["jsonrpc"] = json!("2.0");
        let body = msg.to_string();
        write!(input, "Content-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
    };
    send(
        json!({"method":"initialize","params":{"capabilities":{"workspace":{"didChangeWatchedFiles":{"dynamicRegistration":true}}}},"id":10}),
    );
    assert_eq!(
        read()["result"]["capabilities"]["workspace"]["workspaceFolders"]["supported"],
        true
    );
    send(json!({"method":"initialized","params":{}}));
    let registration = read();
    assert_eq!(registration["method"], "client/registerCapability");
    assert_eq!(
        registration["params"]["registrations"][0]["method"],
        "workspace/didChangeWatchedFiles"
    );
    send(json!({"result":null,"id":registration["id"]}));
    let uri = "untitled:code";
    send(
        json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"languageId":"dropkick","text":"*=$1000\nlda #42"}}}),
    );
    assert_eq!(read()["params"]["diagnostics"], json!([]));
    send(
        json!({"method":"textDocument/inlayHint","params":{"textDocument":{"uri":uri},"range":{"start":{"line":0,"character":0},"end":{"line":2,"character":0}}},"id":11}),
    );
    let response = read();
    assert_eq!(response["id"], 11);
    assert!(
        response["result"].to_string().contains("A9 2A"),
        "{response}"
    );
    send(json!({"method":"shutdown","id":12,"params":null}));
    assert_eq!(read()["id"], 12);
    send(json!({"method":"exit","params":null}));
    drop(input);
    assert!(child.wait().unwrap().success());
}
