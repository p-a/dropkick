use super::*;

impl Parser {
    pub(super) fn peek(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().unwrap())
    }

    pub(super) fn peek_at(&self, offset: usize) -> &Token {
        self.tokens
            .get(self.pos + offset)
            .unwrap_or_else(|| self.tokens.last().unwrap())
    }

    pub(super) fn at_eof(&self) -> bool {
        matches!(self.peek().kind, TokenKind::Eof)
    }

    pub(super) fn at_stmt_end(&self) -> bool {
        matches!(
            self.peek().kind,
            TokenKind::Newline
                | TokenKind::Semi
                | TokenKind::RBrace
                | TokenKind::FileEnd
                | TokenKind::Eof
        )
    }

    pub(super) fn advance(&mut self) -> Token {
        let tok = self.peek().clone();
        if !matches!(tok.kind, TokenKind::Eof) {
            self.pos += 1;
        }
        tok
    }

    pub(super) fn skip_separators(&mut self) {
        while matches!(self.peek().kind, TokenKind::Newline | TokenKind::Semi) {
            self.pos += 1;
        }
    }

    pub(super) fn skip_newlines(&mut self) {
        while matches!(self.peek().kind, TokenKind::Newline) {
            self.pos += 1;
        }
    }

    pub(super) fn expect(&mut self, expected: &TokenKind) -> Result<Token, ()> {
        if &self.peek().kind == expected {
            Ok(self.advance())
        } else {
            let tok = self.peek().clone();
            self.diagnostics.push(Diagnostic::syntax_error(
                format!("Expected {:?}, found {:?}", expected, tok.kind),
                tok.span,
            ));
            Err(())
        }
    }

    pub(super) fn expect_ident(&mut self) -> Result<Name, ()> {
        match &self.peek().kind {
            TokenKind::Ident(s) => {
                let s = Name::new(s);
                self.pos += 1;
                Ok(s)
            }
            _ => {
                let tok = self.peek().clone();
                self.diagnostics.push(Diagnostic::syntax_error(
                    format!("Expected identifier, found {:?}", tok.kind),
                    tok.span,
                ));
                Err(())
            }
        }
    }
}
