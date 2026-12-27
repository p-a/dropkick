//! C64 Debugger XML derived from the final assembly pass.
use super::*;
use std::fmt::Write;

#[derive(Default)]
pub(super) struct DebugInfo {
    labels: String,
    auto_labels: String,
    breaks: String,
    watches: String,
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

impl ExecCtx<'_> {
    pub(super) fn record_label(
        &mut self,
        name: &str,
        addr: i64,
        span: &SourceSpan,
        kind: SymbolKind,
        root: bool,
    ) {
        self.charge(name.len() + self.memory.current_segment.len() + 96);
        let (file, line, labels) = if span.file.as_ref() == "<autoinclude>" {
            (
                0,
                crate::autoinclude::debug_location(span.line).0,
                &mut self.pass.debug.auto_labels,
            )
        } else {
            (
                self.lines.line_file(&span.file) + 1,
                span.line,
                &mut self.pass.debug.labels,
            )
        };
        let name = if root {
            format!("@{name}")
        } else {
            name.to_owned()
        };
        let end = span.col + name.chars().count() - usize::from(kind != SymbolKind::Label);
        let (col, end) = if kind == SymbolKind::Operand {
            self.debug_columns
                .get(span)
                .copied()
                .unwrap_or((span.col, end))
        } else {
            (span.col, end)
        };
        let _ = writeln!(
            labels,
            "      {},${addr:04x},{},{file},{line},{col},{line},{}",
            escape(&self.memory.current_segment),
            escape(&name),
            end
        );
    }

    pub(super) fn debug_marker<'b>(
        &mut self,
        watch: bool,
        args: impl Iterator<Item = Option<&'b Expr>>,
        span: &SourceSpan,
    ) {
        if !(self.debug_dump || self.strict_kickass) || self.pass.phase != Phase::Emit {
            return;
        }
        let values: Vec<_> = args
            .map(|arg| arg.map(|expr| self.eval_expr(expr)))
            .collect();
        if self.strict_kickass
            && watch
            && values
                .iter()
                .take(2)
                .flatten()
                .any(|v| !v.is_unresolved() && v.as_f64().is_none())
        {
            self.error_code(
                DiagnosticCode::TypeMismatch,
                "Watch addresses must be numeric",
                span,
            );
            return;
        }

        let address = |i: usize| {
            values
                .get(i)
                .and_then(Option::as_ref)
                .and_then(Value::as_i64)
                .map_or_else(String::new, |v| format!("${v:04x}"))
        };
        let arg = values
            .get(if watch { 2 } else { 0 })
            .and_then(Option::as_ref)
            .or_else(|| {
                if watch && !self.strict_kickass {
                    values
                        .get(1)?
                        .as_ref()
                        .filter(|v| matches!(v, Value::String(_)))
                } else {
                    None
                }
            })
            .and_then(|v| self.checked_text(v, span))
            .unwrap_or_default();
        if !self.debug_dump || self.pass.expects_error {
            return;
        }
        let segment = escape(&self.memory.current_segment);
        let arg = escape(&arg);
        self.charge(segment.len() + arg.len() + 64);
        if watch {
            let _ = writeln!(
                self.pass.debug.watches,
                "      {segment},{},{},{arg}",
                address(0),
                address(1)
            );
        } else {
            let _ = writeln!(
                self.pass.debug.breaks,
                "      {segment},${:04x},{arg}",
                self.memory.logical_pc()
            );
        }
    }

    pub(super) fn debug_document(&self) -> String {
        let mut out = String::from(
            r#"<C64debugger version="1.0">
   <Sources values="INDEX,FILE">
      0,KickAss.jar:/include/autoinclude.asm
"#,
        );
        for (i, file) in self.lines.files.iter().enumerate() {
            if file.as_ref() == "<autoinclude>" {
                continue;
            }
            let _ = writeln!(
                out,
                "      {},{}",
                i + 1,
                escape(&self.vfs.debug_path(file))
            );
        }
        out.push_str("   </Sources>\n\n");
        for name in &self.memory.segment_order {
            let segment = &self.memory.segments[name];
            let _ = writeln!(
                out,
                r#"   <Segment name="{}" dest="{}" values="START,END,FILE_IDX,LINE1,COL1,LINE2,COL2">"#,
                escape(name),
                escape(&segment.dest)
            );
            for block in &segment.blocks {
                if block.lines.is_empty() {
                    continue;
                }
                let _ = writeln!(
                    out,
                    r#"      <Block name="{}">"#,
                    escape(if block.name.is_empty() {
                        "Unnamed"
                    } else {
                        &block.name
                    })
                );
                for record in &block.lines {
                    let e = record.entry;
                    // XML maps file bytes, while labels, breakpoints and the
                    // embedding API keep the logical address inside .pseudopc.
                    let start = block.start.saturating_add(record.offset);
                    let file = &self.lines.files[e.file as usize];
                    let line = e.line;
                    let key = SourceSpan::new(file.clone(), line as usize, record.column);
                    let (col, end) = self
                        .debug_columns
                        .get(&key)
                        .copied()
                        .unwrap_or((record.column, record.column));
                    let (index, line, col, end) = if file.as_ref() == "<autoinclude>" {
                        let (line, col, end) = crate::autoinclude::debug_location(line as usize);
                        (0, line, col, end)
                    } else {
                        (e.file + 1, line as usize, col, end)
                    };
                    let _ = writeln!(
                        out,
                        "         ${:04x},${:04x},{},{line},{col},{line},{end}",
                        start,
                        start.saturating_add(e.len.saturating_sub(1)),
                        index
                    );
                }
                out.push_str("      </Block>\n");
            }
            out.push_str("   </Segment>\n\n");
        }
        let debug = &self.pass.debug;
        let labels = format!("{}{}", debug.labels, debug.auto_labels);
        for (tag, columns, content) in [
            (
                "Labels",
                "SEGMENT,ADDRESS,NAME,START,END,FILE_IDX,LINE1,COL1,LINE2,COL2",
                &labels,
            ),
            ("Breakpoints", "SEGMENT,ADDRESS,ARGUMENT", &debug.breaks),
            (
                "Watchpoints",
                "SEGMENT,ADDRESS1,ADDRESS2,ARGUMENT",
                &debug.watches,
            ),
        ] {
            let _ = writeln!(
                out,
                "   <{tag} values=\"{columns}\">\n{content}   </{tag}>\n"
            );
        }
        out.push_str("</C64debugger>\n");
        out
    }
}
