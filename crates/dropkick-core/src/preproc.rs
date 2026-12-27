use std::collections::HashSet;

use crate::limits::{MAX_IMPORTS, MAX_SOURCE_BYTES};
use crate::span::{Diagnostic, SourceSpan};
use crate::vfs::FileProvider;

/// A preprocessed source item preserving exact file boundaries so
/// `.filenamespace` applies strictly to the file it appears in.
#[derive(Debug, Clone)]
pub enum PreprocItem {
    /// Raw preprocessed lines belonging to `file`, starting at `start_line` (1-based).
    Lines {
        file: String,
        lines: Vec<(usize, String)>,
    },
    /// An imported file wrapped in its own file boundary.
    ImportedFile {
        file: String,
        items: Vec<PreprocItem>,
    },
}

const MAX_IMPORT_DEPTH: usize = 64;
const MAX_CONDITION_DEPTH: usize = 256;

pub struct Preprocessor<'a> {
    vfs: &'a dyn FileProvider,
    defines: HashSet<String>,
    imported_once: HashSet<String>,
    import_stack: Vec<String>,
    files_read: usize,
    bytes_read: usize,
    entry_file: Option<String>,
    lib_dirs: Vec<String>,
    pub diagnostics: Vec<Diagnostic>,
}

impl<'a> Preprocessor<'a> {
    pub fn new(
        vfs: &'a dyn FileProvider,
        initial_defines: impl IntoIterator<Item = String>,
        lib_dirs: Vec<String>,
    ) -> Self {
        Self {
            vfs,
            defines: initial_defines.into_iter().collect(),
            imported_once: HashSet::new(),
            import_stack: Vec::new(),
            files_read: 0,
            bytes_read: 0,
            entry_file: None,
            lib_dirs,
            diagnostics: Vec::new(),
        }
    }

    pub fn process_file(&mut self, file: &str) -> Vec<PreprocItem> {
        if self.entry_file.is_none() {
            self.entry_file = Some(file.to_string());
        }
        if self.over_limit() {
            return Vec::new();
        }
        if self.import_stack.len() >= MAX_IMPORT_DEPTH {
            self.diagnostics.push(
                Diagnostic::error(
                    format!("Maximum #import depth ({MAX_IMPORT_DEPTH}) exceeded at '{file}'"),
                    SourceSpan::new(file, 1, 1),
                )
                .with_code(crate::DiagnosticCode::ResourceLimit),
            );
            return Vec::new();
        }
        let id = self.vfs.canonical_id(file);
        if self.import_stack.iter().any(|f| f == &id) {
            self.diagnostics.push(
                Diagnostic::error(
                    format!("Circular #import detected for '{file}'"),
                    SourceSpan::new(file, 1, 1),
                )
                .with_code(crate::DiagnosticCode::CircularImport),
            );
            return Vec::new();
        }
        let content = match self.vfs.read_text(file) {
            Ok(c) => c,
            Err(e) => {
                self.diagnostics.push(
                    Diagnostic::error(e, SourceSpan::new(file, 1, 1))
                        .with_code(crate::DiagnosticCode::FileRead),
                );
                return Vec::new();
            }
        };
        self.files_read += 1;
        self.bytes_read = self.bytes_read.saturating_add(content.len());
        if self.over_limit() {
            self.diagnostics.push(
                Diagnostic::error(
                    format!("Imports exceed {MAX_IMPORTS} files or {MAX_SOURCE_BYTES} bytes"),
                    SourceSpan::new(file, 1, 1),
                )
                .with_code(crate::DiagnosticCode::ResourceLimit),
            );
            return Vec::new();
        }
        self.import_stack.push(id);
        let res = self.process_source(file, &content);
        self.import_stack.pop();
        res
    }

    pub fn process_source(&mut self, file: &str, source: &str) -> Vec<PreprocItem> {
        let mut items: Vec<PreprocItem> = Vec::new();
        let mut current_lines: Vec<(usize, String)> = Vec::new();
        // Stack of (parent_active, branch_active, any_branch_taken)
        let mut if_stack: Vec<(bool, bool, bool)> = Vec::new();
        let mut in_block_comment = false;

        let is_active = |stack: &[(bool, bool, bool)]| -> bool {
            stack.last().map(|&(_, active, _)| active).unwrap_or(true)
        };

        // Normalize CRLF and classic-Mac CR-only line endings to LF.
        let normalized = if source.contains('\r') {
            std::borrow::Cow::Owned(source.replace("\r\n", "\n").replace('\r', "\n"))
        } else {
            std::borrow::Cow::Borrowed(source)
        };
        let line_count = normalized.lines().count().max(1);

        for (idx, raw_line) in normalized.lines().enumerate() {
            let line_no = idx + 1;
            let stripped = strip_comments_for_preproc(raw_line, &mut in_block_comment);
            let trimmed = stripped.trim();

            // Support legacy KickAss `.import source "file"` and `.importonce`
            if is_active(&if_stack) {
                if trimmed.eq_ignore_ascii_case(".importonce") {
                    if !self.imported_once.insert(self.vfs.canonical_id(file)) {
                        return items;
                    }
                    continue;
                }
                if let Some(rest) = trimmed.strip_prefix(".import") {
                    if rest.starts_with(char::is_whitespace) {
                        let rest_trim = rest.trim_start();
                        if let Some(after_source) = rest_trim
                            .strip_prefix("source")
                            .or_else(|| rest_trim.strip_prefix("SOURCE"))
                        {
                            if after_source.starts_with(|c: char| c.is_whitespace() || c == '"') {
                                if let Some(import_path) = parse_quoted_path(after_source) {
                                    self.do_import(
                                        file,
                                        &import_path,
                                        &mut current_lines,
                                        &mut items,
                                    );
                                    continue;
                                }
                            }
                        }
                    }
                }
            }

            if let Some(rest) = trimmed.strip_prefix('#') {
                let rest = rest.trim_start();
                let (directive, arg) = split_first_word(rest);
                match directive {
                    "if" => {
                        let parent = is_active(&if_stack);
                        let cond = if parent {
                            self.eval_cond(arg, file, line_no)
                        } else {
                            false
                        };
                        if_stack.push((parent, parent && cond, cond));
                        continue;
                    }
                    "elif" => {
                        if let Some(top) = if_stack.last_mut() {
                            if top.0 && !top.2 {
                                let cond = self.eval_cond(arg, file, line_no);
                                top.1 = cond;
                                top.2 = cond;
                            } else {
                                top.1 = false;
                            }
                        } else {
                            self.diagnostics.push(Diagnostic::syntax_error(
                                "#elif without matching #if",
                                SourceSpan::new(file, line_no, 1),
                            ));
                        }
                        continue;
                    }
                    "else" => {
                        if let Some(top) = if_stack.last_mut() {
                            top.1 = top.0 && !top.2;
                            top.2 = true;
                        } else {
                            self.diagnostics.push(Diagnostic::syntax_error(
                                "#else without matching #if",
                                SourceSpan::new(file, line_no, 1),
                            ));
                        }
                        continue;
                    }
                    "endif" => {
                        if if_stack.pop().is_none() {
                            self.diagnostics.push(Diagnostic::syntax_error(
                                "#endif without matching #if",
                                SourceSpan::new(file, line_no, 1),
                            ));
                        }
                        continue;
                    }
                    "define" => {
                        if is_active(&if_stack) {
                            let name = arg.trim();
                            if !name.is_empty() {
                                self.defines.insert(name.to_string());
                            }
                        }
                        continue;
                    }
                    "undef" => {
                        if is_active(&if_stack) {
                            let name = arg.trim();
                            self.defines.remove(name);
                        }
                        continue;
                    }
                    "importonce" => {
                        if is_active(&if_stack)
                            && !self.imported_once.insert(self.vfs.canonical_id(file))
                        {
                            // Already imported once; skip rest of this file
                            return items;
                        }
                        continue;
                    }
                    "import" => {
                        if is_active(&if_stack) {
                            if let Some(import_path) = parse_quoted_path(arg) {
                                self.do_import(file, &import_path, &mut current_lines, &mut items);
                            } else {
                                self.diagnostics.push(Diagnostic::syntax_error(
                                    format!("Invalid #import path: {arg}"),
                                    SourceSpan::new(file, line_no, 1),
                                ));
                            }
                        }
                        continue;
                    }
                    "importif" => {
                        if is_active(&if_stack) {
                            if let Some((cond_str, path_str)) = split_importif(arg) {
                                if self.eval_cond(cond_str, file, line_no) {
                                    self.do_import(file, &path_str, &mut current_lines, &mut items);
                                }
                            } else {
                                self.diagnostics.push(Diagnostic::syntax_error(
                                    format!("Invalid #importif: {arg}"),
                                    SourceSpan::new(file, line_no, 1),
                                ));
                            }
                        }
                        continue;
                    }
                    _ => {
                        // Not a known preprocessor directive; fall through if active
                    }
                }
            }

            if is_active(&if_stack) {
                current_lines.push((line_no, raw_line.to_string()));
            }
        }

        if !if_stack.is_empty() {
            self.diagnostics.push(Diagnostic::syntax_error(
                "Unterminated #if block",
                SourceSpan::new(file, line_count, 1),
            ));
        }

        if !current_lines.is_empty() {
            items.push(PreprocItem::Lines {
                file: file.to_string(),
                lines: current_lines,
            });
        }

        items
    }

    fn do_import(
        &mut self,
        from_file: &str,
        import_path: &str,
        current_lines: &mut Vec<(usize, String)>,
        items: &mut Vec<PreprocItem>,
    ) {
        if !current_lines.is_empty() {
            items.push(PreprocItem::Lines {
                file: from_file.to_string(),
                lines: std::mem::take(current_lines),
            });
        }
        if self.over_limit() {
            return;
        }
        let resolved = crate::vfs::resolve_input(
            self.vfs,
            Some(from_file),
            self.entry_file.as_deref(),
            &self.lib_dirs,
            import_path,
        );
        let id = self.vfs.canonical_id(&resolved);
        if !self.imported_once.contains(&id) {
            let sub = self.process_file(&resolved);
            items.push(PreprocItem::ImportedFile {
                file: resolved,
                items: sub,
            });
        }
    }

    fn over_limit(&self) -> bool {
        self.files_read > MAX_IMPORTS || self.bytes_read > MAX_SOURCE_BYTES
    }

    fn eval_cond(&mut self, expr: &str, file: &str, line: usize) -> bool {
        let result = tokenize_preproc_expr(expr).and_then(|tokens| {
            let mut pos = 0usize;
            let value = self.parse_or(&tokens, &mut pos, 0)?;
            if pos < tokens.len() {
                return Err("Unexpected text after preprocessor #if expression".into());
            }
            Ok(value)
        });
        match result {
            Ok(v) => v,
            Err(e) => {
                self.diagnostics
                    .push(Diagnostic::syntax_error(e, SourceSpan::new(file, line, 1)));
                false
            }
        }
    }

    fn parse_or(&self, toks: &[PreTok], pos: &mut usize, depth: usize) -> Result<bool, String> {
        let mut left = self.parse_and(toks, pos, depth)?;
        while matches!(toks.get(*pos), Some(PreTok::Or)) {
            *pos += 1;
            let right = self.parse_and(toks, pos, depth)?;
            left = left || right;
        }
        Ok(left)
    }

    fn parse_and(&self, toks: &[PreTok], pos: &mut usize, depth: usize) -> Result<bool, String> {
        let mut left = self.parse_eq(toks, pos, depth)?;
        while matches!(toks.get(*pos), Some(PreTok::And)) {
            *pos += 1;
            let right = self.parse_eq(toks, pos, depth)?;
            left = left && right;
        }
        Ok(left)
    }

    fn parse_eq(&self, toks: &[PreTok], pos: &mut usize, depth: usize) -> Result<bool, String> {
        let mut left = self.parse_unary(toks, pos, depth)?;
        loop {
            match toks.get(*pos) {
                Some(PreTok::Eq) => {
                    *pos += 1;
                    let right = self.parse_unary(toks, pos, depth)?;
                    left = left == right;
                }
                Some(PreTok::Ne) => {
                    *pos += 1;
                    let right = self.parse_unary(toks, pos, depth)?;
                    left = left != right;
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_unary(&self, toks: &[PreTok], pos: &mut usize, depth: usize) -> Result<bool, String> {
        let mut negate = false;
        while matches!(toks.get(*pos), Some(PreTok::Not)) {
            *pos += 1;
            negate = !negate;
        }
        let value = match toks.get(*pos) {
            Some(PreTok::LParen) => {
                if depth >= MAX_CONDITION_DEPTH {
                    return Err("Preprocessor #if expression is nested too deeply".into());
                }
                *pos += 1;
                let v = self.parse_or(toks, pos, depth + 1)?;
                if !matches!(toks.get(*pos), Some(PreTok::RParen)) {
                    return Err("Expected ')' in preprocessor #if expression".into());
                }
                *pos += 1;
                v
            }
            Some(PreTok::Ident(name)) => {
                *pos += 1;
                match name.as_str() {
                    "true" => true,
                    "false" => false,
                    _ => self.defines.contains(name),
                }
            }
            _ => return Err("Unexpected token in preprocessor #if expression".into()),
        };
        Ok(value != negate)
    }
}

#[derive(Debug, Clone)]
enum PreTok {
    Ident(String),
    Not,
    And,
    Or,
    Eq,
    Ne,
    LParen,
    RParen,
}

fn tokenize_preproc_expr(s: &str) -> Result<Vec<PreTok>, String> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'!' && bytes.get(i + 1) == Some(&b'=') {
            out.push(PreTok::Ne);
            i += 2;
        } else if b == b'!' {
            out.push(PreTok::Not);
            i += 1;
        } else if b == b'&' && bytes.get(i + 1) == Some(&b'&') {
            out.push(PreTok::And);
            i += 2;
        } else if b == b'|' && bytes.get(i + 1) == Some(&b'|') {
            out.push(PreTok::Or);
            i += 2;
        } else if b == b'=' && bytes.get(i + 1) == Some(&b'=') {
            out.push(PreTok::Eq);
            i += 2;
        } else if b == b'(' {
            out.push(PreTok::LParen);
            i += 1;
        } else if b == b')' {
            out.push(PreTok::RParen);
            i += 1;
        } else if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push(PreTok::Ident(s[start..i].to_string()));
        } else {
            let c = s[i..].chars().next().unwrap_or('?');
            return Err(format!("Unexpected '{c}' in preprocessor #if expression"));
        }
    }
    Ok(out)
}

fn split_first_word(s: &str) -> (&str, &str) {
    for (i, ch) in s.char_indices() {
        if ch.is_whitespace() || ch == '"' {
            return (&s[..i], s[i..].trim_start());
        }
    }
    (s, "")
}

fn parse_quoted_path(s: &str) -> Option<String> {
    let s = s.trim();
    let start = s.find('"')?;
    let rest = &s[start + 1..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn split_importif(s: &str) -> Option<(&str, String)> {
    let q = s.find('"')?;
    let cond = s[..q].trim();
    let path = parse_quoted_path(&s[q..])?;
    Some((cond, path))
}

fn strip_comments_for_preproc(line: &str, in_block: &mut bool) -> String {
    let mut out = String::with_capacity(line.len());
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    let mut in_str = false;
    while i < chars.len() {
        if *in_block {
            if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                *in_block = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if in_str {
            out.push(chars[i]);
            if chars[i] == '\\' && i + 1 < chars.len() {
                out.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if chars[i] == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if chars[i] == '\'' {
            let last = if chars.get(i + 1) == Some(&'\\') {
                i + 3
            } else {
                i + 2
            };
            if chars.get(last) == Some(&'\'') {
                out.extend(&chars[i..=last]);
                i = last + 1;
                continue;
            }
        }
        if chars[i] == '"' {
            in_str = true;
            out.push('"');
            i += 1;
        } else if chars[i] == '/' && chars.get(i + 1) == Some(&'/') {
            break;
        } else if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
            *in_block = true;
            i += 2;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}
