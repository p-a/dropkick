use super::*;
use dropkick_core::lexer::TokenKind as K;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Occurrence {
    pub name: String,
    pub line: usize,
    pub start_col: usize,
    pub end_col: usize,
    pub scope: Vec<String>,
}

pub(crate) fn occurrences(
    raw: &str,
    row: &[Token],
    line: usize,
    scope: &[String],
    out: &mut Vec<Occurrence>,
) {
    let ascii = raw.is_ascii();
    let mut i = 0;
    while i < row.len() {
        let start = i;
        let mut name = String::new();
        if row[i].kind == K::At {
            name.push('@');
            i += 1;
        }
        let bang = row.get(i).is_some_and(|t| t.kind == K::Bang);
        if bang {
            i += 1;
        }
        if let Some(t) = row.get(i).filter(|t| !ident(t).is_empty()) {
            name.push_str(ident(t));
            i += 1;
            while i + 1 < row.len()
                && row[i].kind == K::Dot
                && !ident(&row[i + 1]).is_empty()
                && !row[i].space_before
            {
                name.push('.');
                name.push_str(ident(&row[i + 1]));
                i += 2;
            }
        }
        let mut first = start;
        if bang {
            let arrow = i;
            while let Some(t) = row.get(i).filter(|t| !t.space_before) {
                name.push_str(match t.kind {
                    K::Plus => "+",
                    K::Minus => "-",
                    K::PlusPlus => "++",
                    K::MinusMinus => "--",
                    _ => break,
                });
                i += 1;
            }
            if i > arrow || row.get(i).is_some_and(|t| t.kind == K::Colon) {
                name.insert(0, '!');
            } else {
                first += 1;
            }
        }
        if i == start {
            i += 1;
            continue;
        }
        if name.is_empty() || first >= row.len() {
            continue;
        }
        let directive = start == 1 && row[0].kind == K::Dot;
        if directive
            || (start == 0
                && dropkick_core::cpu::is_mnemonic(&name)
                && !row.get(i).is_some_and(|t| t.kind == K::Colon))
        {
            continue;
        }
        let start_col = if ascii {
            row[first].span.col - 1
        } else {
            column(raw, &row[first])
        };
        out.push(Occurrence {
            line,
            start_col,
            end_col: start_col + name.len(),
            name,
            scope: scope.to_vec(),
        });
    }
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Target {
    pub file: String,
    pub index: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    pub file: String,
    pub line: usize,
    pub start_col: usize,
    pub end_col: usize,
}

#[derive(Clone)]
struct Entry {
    text: String,
    doc: Document,
    by_path: HashMap<Vec<String>, usize>,
    by_name: HashMap<String, Vec<usize>>,
    starts: Vec<usize>,
}

/// Replacing one buffer never reparses its dependants. Queries resolve against
/// the caller's ordered import closure, so the same library can serve two roots.
#[derive(Default)]
pub struct Project {
    files: HashMap<String, Arc<Entry>>,
}

impl Project {
    /// Share ordinary documents, projecting only files with conditional definitions
    /// in the selected build. Keep symbol indices stable for the editor client.
    pub(crate) fn scoped(&self, files: &[String], context: &crate::semantic::Context) -> Self {
        let mut view = Self::default();
        for f in files {
            let Some(original) = self.files.get(f) else {
                continue;
            };
            let Some(active) = context.lines.get(f) else {
                continue;
            };
            let mut entry = Arc::clone(original);
            if entry.text.contains("#if") {
                let e = Arc::make_mut(&mut entry);
                e.by_path.clear();
                for (idx, s) in e.doc.symbols.iter_mut().enumerate() {
                    if active.contains(&s.line) {
                        e.by_path.entry(s.path.clone()).or_insert(idx);
                    }
                }
                for indices in e.by_name.values_mut() {
                    indices.retain(|&idx| active.contains(&e.doc.uses[idx].line));
                }
            }
            view.files.insert(f.clone(), entry);
        }
        view
    }

    pub fn update(&mut self, file: &str, text: &str) -> bool {
        if self.files.get(file).is_some_and(|e| e.text == text) {
            return false;
        }
        let doc = analyze(file, text);
        let mut by_path = HashMap::new();
        for (i, s) in doc.symbols.iter().enumerate() {
            by_path.entry(s.path.clone()).or_insert(i);
        }
        // A reference query should only visit occurrences of the requested leaf.
        let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, r) in doc.uses.iter().enumerate() {
            let leaf = r
                .name
                .trim_end_matches(['+', '-'])
                .trim_start_matches('@')
                .rsplit('.')
                .next()
                .unwrap();
            by_name.entry(leaf.to_owned()).or_default().push(i);
        }
        let starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        self.files.insert(
            file.into(),
            Arc::new(Entry {
                text: text.into(),
                doc,
                by_path,
                by_name,
                starts,
            }),
        );
        true
    }
    pub fn text(&self, file: &str) -> Option<&str> {
        Some(&self.files.get(file)?.text)
    }
    pub fn line(&self, file: &str, line: usize) -> Option<&str> {
        let entry = self.files.get(file)?;
        let start = *entry.starts.get(line)?;
        let end = entry
            .starts
            .get(line + 1)
            .copied()
            .unwrap_or(entry.text.len());
        Some(entry.text[start..end].trim_end_matches(['\r', '\n']))
    }
    pub fn remove(&mut self, file: &str) {
        self.files.remove(file);
    }
    pub fn document(&self, file: &str) -> Option<&Document> {
        Some(&self.files.get(file)?.doc)
    }

    pub fn resolve(&self, files: &[String], file: &str, line: usize, name: &str) -> Option<Target> {
        let doc = self.document(file)?;
        let scope = doc
            .line_scopes
            .get(line)
            .map(Vec::as_slice)
            .unwrap_or_default();
        self.lookup(files, doc, line, name, scope)
    }
    pub(crate) fn lookup(
        &self,
        files: &[String],
        doc: &Document,
        line: usize,
        name: &str,
        scope: &[String],
    ) -> Option<Target> {
        let scope = if name.starts_with('@') { &[] } else { scope };
        let name = name.trim_start_matches('@');
        for n in (0..=scope.len()).rev() {
            let prefix = &scope[..n];
            if name.starts_with('!') {
                let base = name.trim_end_matches(['+', '-']);
                let arrows = &name[base.len()..];
                let mut matches = doc.symbols.iter().enumerate().filter(|(_, s)| {
                    s.name == base
                        && s.path[..s.path.len() - 1]
                            .iter()
                            .filter(|p| !p.starts_with("{?"))
                            .eq(prefix.iter().filter(|p| !p.starts_with("{?")))
                });
                let found = match arrows.as_bytes().first() {
                    Some(b'+') => matches.filter(|(_, s)| s.line > line).nth(arrows.len() - 1),
                    Some(_) => matches
                        .rev()
                        .filter(|(_, s)| s.line <= line)
                        .nth(arrows.len() - 1),
                    None => matches.find(|(_, s)| s.line == line),
                };
                if let Some((index, _)) = found {
                    return Some(Target {
                        file: doc.file.clone(),
                        index,
                    });
                }
                continue;
            }
            let mut path = prefix.to_vec();
            path.extend(name.split('.').map(String::from));
            for file in std::iter::once(&doc.file).chain(files.iter().filter(|f| **f != doc.file)) {
                if let Some(&index) = self.files.get(file).and_then(|e| e.by_path.get(&path)) {
                    return Some(Target {
                        file: file.clone(),
                        index,
                    });
                }
            }
        }
        None
    }
    pub fn at(&self, files: &[String], file: &str, line: usize, col: usize) -> Option<Target> {
        let doc = self.document(file)?;
        let first = doc.symbols.partition_point(|s| s.line < line);
        if let Some(index) = doc.symbols[first..]
            .iter()
            .take_while(|s| s.line == line)
            .position(|s| (s.start_col..s.end_col).contains(&col))
            .map(|i| i + first)
        {
            return Some(Target {
                file: file.into(),
                index,
            });
        }
        let r = doc.uses[doc.uses.partition_point(|r| r.line < line)..]
            .iter()
            .take_while(|r| r.line == line)
            .find(|r| r.line == line && (r.start_col..r.end_col).contains(&col))?;
        self.lookup(files, doc, line, &r.name, &r.scope)
    }

    pub fn references(
        &self,
        files: &[String],
        target: &Target,
        include_decl: bool,
    ) -> Vec<Location> {
        let mut result = vec![];
        let Some(symbol) = self
            .document(&target.file)
            .and_then(|d| d.symbols.get(target.index))
        else {
            return result;
        };
        if include_decl {
            result.push(Location {
                file: target.file.clone(),
                line: symbol.line,
                start_col: symbol.start_col,
                end_col: symbol.end_col,
            });
        }
        for file in files {
            let Some(entry) = self.files.get(file) else {
                continue;
            };
            let d = &entry.doc;
            for &i in entry.by_name.get(&symbol.name).into_iter().flatten() {
                let r = &d.uses[i];
                let first = d.symbols.partition_point(|s| s.line < r.line);
                if d.symbols[first..]
                    .iter()
                    .take_while(|s| s.line == r.line)
                    .any(|s| s.end_col == r.end_col)
                {
                    continue;
                }
                if self.lookup(files, d, r.line, &r.name, &r.scope).as_ref() == Some(target) {
                    result.push(Location {
                        file: file.clone(),
                        line: r.line,
                        start_col: r.start_col,
                        end_col: r.end_col,
                    });
                }
            }
        }
        result
    }
}

#[test]
fn edits_rebind_without_reparsing_importers() {
    let mut p = Project::default();
    let files = ["main".into(), "lib".into()];
    let text = "#import \"lib\"\njsr foo\n{\nfoo: jsr foo\n}";
    assert!(p.update("main", text));
    assert!(!p.update("main", text));
    p.update("lib", "foo: rts");
    let target = p.at(&files, "main", 1, 5).unwrap();
    assert_eq!(target.file, "lib");
    assert_eq!(p.references(&files, &target, false).len(), 1);
    p.update("lib", "bar: nop");
    assert!(p.at(&files, "main", 1, 5).is_none());
    assert_eq!(p.at(&files, "main", 3, 10).unwrap().file, "main");
}
