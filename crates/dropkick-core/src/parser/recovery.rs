use super::*;

impl Parser {
    pub(super) fn reject<T>(&mut self, message: &str) -> Option<T> {
        let span = self.peek().span.clone();
        self.diagnostics
            .push(Diagnostic::syntax_error(message, span));
        None
    }

    pub(super) fn sync_to_newline(&mut self) {
        while !self.at_stmt_end() {
            self.pos += 1;
        }
        if matches!(self.peek().kind, TokenKind::Newline | TokenKind::Semi) {
            self.pos += 1;
        }
    }
}
