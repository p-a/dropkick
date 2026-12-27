use super::*;
use dropkick_core::{lexer::TokenKind as K, parser::Parser};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Symbol {
    pub name: String,
    pub kind: String,
    pub path: Vec<String>,
    pub parent: Option<usize>,
    pub line: usize,
    pub end_line: usize,
    pub start_col: usize,
    pub end_col: usize,
    pub is_code_label: bool,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Issue {
    pub line: usize,
    pub character: usize,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub file: String,
    pub symbols: Vec<Symbol>,
    pub imports: Vec<Import>,
    pub line_scopes: Vec<Vec<String>>,
    pub issues: Vec<Issue>,
    #[serde(skip)]
    pub uses: Vec<Occurrence>,
}

#[derive(Default)]
struct Block {
    owner: Option<usize>,
    directive: String,
    parameters: Vec<usize>,
}

struct Indexer {
    doc: Document,
    // Length of the enclosing path, before entering each block.
    stack: Vec<(usize, Block)>,
    path: Vec<String>,
    pending: Block,
    line: usize,
}

fn name_at(row: &[Token], i: usize) -> &str {
    row.get(i).map(ident).unwrap_or_default()
}

impl Indexer {
    fn declare(&mut self, raw: &str, token: &Token, name: String, kind: &str, root: bool) -> usize {
        let start_col = column(raw, token);
        let mut path = if root { vec![] } else { self.path.clone() };
        path.push(name.clone());
        let parent = if root {
            None
        } else {
            self.stack.iter().rev().find_map(|(_, b)| b.owner)
        };
        let idx = self.doc.symbols.len();
        self.doc.symbols.push(Symbol {
            name: name.clone(),
            kind: kind.into(),
            path,
            parent,
            line: self.line,
            end_line: self.line,
            start_col,
            end_col: start_col + name.len(),
            is_code_label: false,
            detail: None,
        });
        idx
    }

    fn open(&mut self, col: usize) {
        let block = std::mem::take(&mut self.pending);
        let old = self.path.len();
        let anonymous = |prefix: &str| format!("{{{prefix}{}:{}:{col}", self.doc.file, self.line);
        match block.directive.as_str() {
            "enum" | "modify" | "pseudopc" | "zp" => {}
            "if" | "else" | "while" | "for" => self.path.push(anonymous("?")),
            "macro" | "function" | "pseudocommand" => self.path.push(anonymous("")),
            _ => self.path.push(
                block
                    .owner
                    .map(|i| self.doc.symbols[i].name.clone())
                    .unwrap_or_else(|| anonymous("")),
            ),
        }
        // The parameters are declared before the opening brace, which can
        // live on a different line. Bind them to the body, even during edits.
        for &idx in &block.parameters {
            let parameter = &mut self.doc.symbols[idx];
            parameter.path = self.path.clone();
            parameter.path.push(parameter.name.clone());
        }
        self.stack.push((old, block));
    }

    fn close(&mut self) {
        if let Some((len, b)) = self.stack.pop() {
            self.path.truncate(len);
            if let Some(id) = b.owner {
                self.doc.symbols[id].end_line = self.line;
            }
        }
    }

    // Use tokens for declaration ranges even when parser recovery discards a statement.
    fn statement(&mut self, raw: &str, row: &[Token], opens: bool) {
        if row.is_empty() {
            return;
        }
        project::occurrences(raw, row, self.line, &self.path, &mut self.doc.uses);
        self.pending = Block::default();
        if self
            .stack
            .last()
            .is_some_and(|(_, b)| b.directive == "enum")
        {
            for part in row.split(|t| t.kind == K::Comma) {
                if let Some(t) = part.first().filter(|t| !ident(t).is_empty()) {
                    self.declare(raw, t, ident(t).into(), "enum", false);
                }
            }
            return;
        }
        let is = |i: usize, k: K| row.get(i).is_some_and(|t| t.kind == k);
        let mut start = 0;
        if !is(0, K::Dot) && !is(0, K::Hash) {
            let root = is(0, K::At);
            let i = usize::from(root);
            let bang = is(i, K::Bang);
            let name = name_at(row, i + usize::from(bang));
            let colon = i + usize::from(bang) + usize::from(!name.is_empty());
            if (bang || !name.is_empty()) && is(colon, K::Colon) {
                let id = if bang {
                    self.declare(raw, &row[i], format!("!{name}"), "multilabel", root)
                } else {
                    let id = self.declare(raw, &row[i], name.into(), "label", root);
                    self.doc.symbols[id].is_code_label = true;
                    id
                };
                start = colon + 1;
                if start == row.len() {
                    self.pending.owner = Some(id);
                    return;
                }
            }
        }
        if !is(start, K::Dot) {
            if name_at(row, start) == "else" {
                self.pending.directive = "else".into();
            }
            if dropkick_core::cpu::is_mnemonic(name_at(row, start)) {
                let pos = start + 1 + if is(start + 1, K::Dot) { 2 } else { 0 };
                let i = pos + usize::from(is(pos, K::At));
                let name = name_at(row, i);
                if !name.is_empty() && is(i + 1, K::Colon) {
                    let id = self.declare(raw, &row[i], name.into(), "label", i != pos);
                    self.doc.symbols[id].detail = Some("inline SMC label (PC+1)".into());
                }
            }
            return;
        }
        let directive = name_at(row, start + 1);
        self.pending.directive = directive.into();
        let root = is(start + 2, K::At);
        let i = start + 2 + usize::from(root);
        let name = name_at(row, i);
        if name.is_empty() {
            return;
        }
        let kind = match directive {
            "filenamespace" => "namespace",
            "segmentdef" => "segment",
            "segment" if is(i + 1, K::LBracket) => "segment",
            "const" | "var" | "label" | "namespace" | "macro" | "function" | "pseudocommand"
            | "struct" => directive,
            _ => return,
        };
        let id = self.declare(raw, &row[i], name.into(), kind, root);
        let tail = raw
            .chars()
            .skip(row[i].span.col - 1 + name.len())
            .collect::<String>();
        let detail = tail.split(['{', '}']).next().unwrap_or_default().trim();
        if !detail.is_empty() {
            self.doc.symbols[id].detail = Some(detail.into());
        }
        if matches!(kind, "macro" | "function" | "pseudocommand") {
            for param in row[i + 1..]
                .iter()
                .take_while(|t| t.kind != K::RParen)
                .filter(|t| !ident(t).is_empty())
            {
                let index = self.declare(raw, param, ident(param).into(), "var", false);
                let symbol = &mut self.doc.symbols[index];
                symbol.parent = Some(id);
                // Even if the brace is missing, never export a partial parameter.
                symbol
                    .path
                    .insert(0, format!("{{param:{}:{id}", self.doc.file));
                self.pending.parameters.push(index);
            }
        }
        match directive {
            "filenamespace" => {
                self.pending.owner = Some(id);
                self.open(0);
            }
            "label" if opens => self.pending.owner = Some(id),
            "namespace" | "macro" | "function" | "pseudocommand" | "struct" => {
                self.pending.owner = Some(id)
            }
            _ => {}
        }
    }

    fn row(&mut self, raw: &str, row: &[Token]) {
        self.doc.line_scopes.push(self.path.clone());
        let mut start = 0;
        for (i, t) in row.iter().enumerate() {
            if matches!(t.kind, K::LBrace | K::RBrace) {
                self.statement(raw, &row[start..i], t.kind == K::LBrace);
                if t.kind == K::LBrace {
                    if self.stack.len() >= dropkick_core::limits::MAX_PARSE_DEPTH {
                        return;
                    }
                    self.open(i);
                } else {
                    self.pending = Block::default();
                    self.close();
                }
                start = i + 1;
            }
        }
        self.statement(raw, &row[start..], false);
    }
}

/// Parse without executing user code, following imports or expanding macros.
pub fn analyze(file: &str, text: &str) -> Document {
    let Source {
        tokens,
        imports,
        mut diagnostics,
    } = scan(file, text);
    let lines: Vec<_> = text.split('\n').collect();
    let mut idx = Indexer {
        doc: Document {
            file: file.into(),
            symbols: vec![],
            imports,
            line_scopes: vec![],
            issues: vec![],
            uses: vec![],
        },
        path: vec![],
        stack: vec![],
        pending: Block::default(),
        line: 0,
    };
    let mut input = vec![];
    for (n, (raw, row)) in lines.iter().zip(rows(&tokens)).enumerate() {
        idx.line = n;
        if idx.stack.len() >= dropkick_core::limits::MAX_PARSE_DEPTH {
            idx.doc.issues.push(Issue {
                line: n,
                character: 0,
                message: "Analysis nesting limit reached".into(),
            });
            break;
        }
        if row.first().is_some_and(|t| t.kind == K::Hash) {
            idx.doc.line_scopes.push(idx.path.clone());
        } else {
            idx.row(raw, row);
            input.extend_from_slice(row);
        }
        input.push(Token {
            kind: K::Newline,
            span: dropkick_core::SourceSpan::new(file, n + 1, raw.chars().count() + 1),
            space_before: true,
        });
    }
    while !idx.stack.is_empty() {
        idx.close()
    }
    input.push(tokens.last().unwrap().clone());
    let mut parser = Parser::new(input);
    parser.parse_program();
    diagnostics.extend(parser.diagnostics);
    idx.doc.issues.extend(diagnostics.into_iter().map(|d| {
        let line = d.span.line.checked_sub(1).unwrap_or(idx.line).min(idx.line);
        let character = lines[line]
            .chars()
            .take(d.span.col.saturating_sub(1))
            .map(char::len_utf16)
            .sum();
        Issue {
            line,
            character,
            message: d.message,
        }
    }));
    idx.doc
}

#[test]
fn broken_expression_does_not_hide_later_symbols() {
    let doc = analyze("a", ".namespace Game {\n.const x = (\n/* 😀 */ loop: nop\n");
    assert!(!doc.issues.is_empty());
    assert_eq!(doc.symbols[2].path, ["Game", "loop"]);
    assert_eq!(doc.symbols[2].start_col, 9);
    assert_eq!(doc.symbols[0].end_line, 3);
}
