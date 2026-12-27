//! Same editor protocol for the worker and native service.
use crate::{Project, Target};
use serde::Deserialize;
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Request {
    Version,
    Capabilities,
    CompilerArgs {
        settings: crate::profile::Settings,
    },
    Reference {
        cpu: String,
    },
    Execution {
        input: serde_json::Value,
    },
    Profile {
        #[serde(default)]
        target: String,
        text: String,
        name: String,
    },
    Query {
        method: String,
        files: Vec<String>,
        file: String,
        params: serde_json::Value,
    },
    Update {
        file: String,
        text: String,
    },
    Remove {
        file: String,
    },
    Imports {
        text: String,
    },
    Resolve {
        files: Vec<String>,
        file: String,
        line: usize,
        name: String,
    },
    At {
        files: Vec<String>,
        file: String,
        line: usize,
        column: usize,
    },
    References {
        files: Vec<String>,
        file: String,
        index: usize,
        include: bool,
    },
}

pub fn run(p: &mut Project, req: Request) -> serde_json::Result<Vec<u8>> {
    use serde_json::to_vec;
    match req {
        Request::Capabilities => to_vec(&crate::capabilities()),
        Request::Version => to_vec(crate::TOOL_VERSION),
        Request::Execution { input } => to_vec(&dropkick_execution::run(input)),
        Request::Reference { cpu } => {
            let cpu = dropkick_core::cpu::Cpu::named(&cpu).unwrap_or_default();
            let mut items = vec![];
            for name in cpu.mnemonics() {
                for (mode, opcode) in cpu.forms(&name) {
                    items.push(serde_json::json!([name, format!("{mode:?}"), opcode]));
                }
            }
            for d in crate::metadata::DIRECTIVES {
                items.push(serde_json::json!([format!(".{d}"), "Directive", null]));
            }
            to_vec(&items)
        }
        Request::CompilerArgs { settings } => to_vec(&settings.compiler_args()),
        Request::Profile { text, name, target } => {
            match crate::profile::parse_target(&text, &name, &target) {
                Ok(profile) => to_vec(&profile),
                Err(error) => to_vec(&serde_json::json!({"error":error})),
            }
        }
        Request::Query {
            method,
            files,
            file,
            params,
        } => to_vec(&crate::editor::query(p, &files, &file, &method, &params)),
        Request::Update { file, text } => {
            p.update(&file, &text);
            to_vec(&p.document(&file))
        }
        Request::Remove { file } => {
            p.remove(&file);
            to_vec(&())
        }
        Request::Imports { text } => to_vec(&crate::scan("", &text).imports),
        Request::Resolve {
            files,
            file,
            line,
            name,
        } => to_vec(&p.resolve(&files, &file, line, &name)),
        Request::At {
            files,
            file,
            line,
            column,
        } => to_vec(&p.at(&files, &file, line, column)),
        Request::References {
            files,
            file,
            index,
            include,
        } => to_vec(&p.references(&files, &Target { file, index }, include)),
    }
}
