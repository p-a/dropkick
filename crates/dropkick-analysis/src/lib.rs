//! Editor analysis over original source, before preprocessing or macro expansion.
//! Lines and columns are zero-based. Columns count UTF-16 code units.
use dropkick_core::{
    lexer::{lex_items, Token, TokenKind},
    preproc::PreprocItem,
    Diagnostic,
};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Import {
    pub path: String,
    pub line: usize,
    pub start_col: usize,
    pub end_col: usize,
    pub source: bool,
}

pub struct Source {
    pub tokens: Vec<Token>,
    pub diagnostics: Vec<Diagnostic>,
    pub imports: Vec<Import>,
}

/// Lex the entire buffer at once so multiline comments retain their state.
pub fn scan(file: &str, text: &str) -> Source {
    let lines: Vec<_> = text
        .split('\n')
        .enumerate()
        .map(|(i, s)| (i + 1, s.trim_end_matches('\r').to_owned()))
        .collect();
    let item = PreprocItem::Lines {
        file: file.into(),
        lines,
    };
    let mut diagnostics = Vec::new();
    let tokens = lex_items(&[item], &mut diagnostics);
    let mut imports = Vec::new();
    for (line, (raw, row)) in text.split('\n').zip(rows(&tokens)).enumerate() {
        for (i, t) in row.iter().enumerate() {
            let TokenKind::StringLit(path) = &t.kind else {
                continue;
            };
            let source = match &row[..i] {
                [Token {
                    kind: TokenKind::Hash,
                    ..
                }, name, ..]
                    if matches!(ident(name), "import" | "importif") =>
                {
                    true
                }
                [Token {
                    kind: TokenKind::Dot,
                    ..
                }, name, mode, ..]
                    if ident(name) == "import" =>
                {
                    ident(mode) == "source"
                }
                [Token {
                    kind: TokenKind::Dot,
                    ..
                }, name, ..]
                    if ident(name) == "plugin" =>
                {
                    false
                }
                [.., name, Token {
                    kind: TokenKind::LParen,
                    ..
                }] if matches!(ident(name), "LoadSid" | "LoadBinary" | "LoadPicture") => false,
                _ => continue,
            };
            let start_col = column(raw, t) + 1;
            imports.push(Import {
                path: path.clone(),
                line,
                start_col,
                end_col: start_col + path.encode_utf16().count(),
                source,
            });
        }
    }
    Source {
        tokens,
        diagnostics,
        imports,
    }
}

fn rows(tokens: &[Token]) -> impl Iterator<Item = &[Token]> {
    tokens.split(|t| t.kind == TokenKind::Newline)
}

fn ident(t: &Token) -> &str {
    if let TokenKind::Ident(s) = &t.kind {
        s
    } else {
        ""
    }
}

fn column(line: &str, t: &Token) -> usize {
    line.chars()
        .take(t.span.col.saturating_sub(1))
        .map(char::len_utf16)
        .sum()
}

#[test]
fn distinguishes_source_from_assets() {
    let s = scan(
        "a",
        "/* #import \"x\" */\n#importif DEBUG \"lib.asm\"\n.var a=LoadSid(\"x.sid\")",
    );
    assert_eq!(s.imports.len(), 2);
    assert!(s.imports[0].source);
    assert!(!s.imports[1].source);
    assert_eq!(s.imports[1].start_col, 16);
}

mod document;
pub use document::*;

mod project;
pub use project::*;

pub mod metadata;

pub mod editor;
pub mod request;

mod completion;

mod signature;

mod semantic;

mod rename;

mod actions;

pub mod listing;

mod hover;

mod format;
pub mod profile;

/// Version shared by the CLI, editor service and bundled WASM runtime.
pub const TOOL_VERSION: &str = concat!(
    env!("CARGO_PKG_VERSION"),
    " / analysis 5 / ",
    env!("DROPKICK_SOURCE")
);

pub fn capabilities() -> serde_json::Value {
    serde_json::json!({"product":env!("CARGO_PKG_VERSION"),"source":env!("DROPKICK_SOURCE"),
 "analysis":5,"buildReport":1,"execution":1,"features":["listing","profile","compilerArgs","frames","symbols","lineTables"]})
}
