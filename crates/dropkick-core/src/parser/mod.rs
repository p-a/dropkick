use crate::ast::*;
use crate::cpu::{force_mode, is_mnemonic};
use crate::lexer::{Token, TokenKind};
use crate::limits::{with_stack, MAX_EXPR_HEIGHT, MAX_PARSE_DEPTH};
use crate::name::Name;
use crate::span::{Diagnostic, SourceSpan};

mod checks;
mod control;
mod data;
mod declarations;
mod directives;
mod expressions;
mod instructions;
mod recovery;
mod statements;
mod tokens;

/// Inclusive source columns of the opcode or directive that emits bytes.
/// Indexed by the statement location, which can include a leading label.
pub(crate) type DebugColumns = std::collections::HashMap<SourceSpan, (usize, usize)>;

pub struct Parser {
    pub(crate) columns: Option<DebugColumns>,
    pub(crate) strict_kickass: bool,
    pub(crate) pseudo_c3x: bool,
    tokens: Vec<Token>,
    pos: usize,
    /// Nesting of statements, parentheses and prefix operators being parsed.
    inside_function: bool,
    depth: usize,
    /// Height of the expression tree that was parsed last.
    height: usize,
    pub diagnostics: Vec<Diagnostic>,
}

impl Parser {
    pub fn new(tokens: Vec<Token>) -> Self {
        Self {
            tokens,
            columns: None,
            strict_kickass: false,
            pseudo_c3x: false,
            pos: 0,
            inside_function: false,
            depth: 0,
            height: 0,
            diagnostics: Vec::new(),
        }
    }

    pub fn parse_program(&mut self) -> Vec<Stmt> {
        let mut stmts = Vec::new();
        while !self.at_eof() {
            self.skip_separators();
            if self.at_eof() {
                break;
            }
            let before = self.pos;
            if let Some(s) = self.parse_stmt() {
                stmts.push(s);
            } else {
                self.sync_to_newline();
                if self.pos == before {
                    self.advance();
                }
            }
        }
        stmts
    }

    /// Parse one nesting level deeper, within the limit and with enough stack.
    fn nested<T>(&mut self, parse: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        if self.depth >= MAX_PARSE_DEPTH {
            return self.reject("Source is nested too deeply");
        }
        self.depth += 1;
        let result = with_stack(|| parse(self));
        self.depth -= 1;
        result
    }
}

pub use directives::DIRECTIVES;
