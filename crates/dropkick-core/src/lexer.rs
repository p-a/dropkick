use std::sync::Arc;

use crate::preproc::PreprocItem;
use crate::span::{Diagnostic, SourceSpan};

#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    Ident(String),
    Int(i64),
    Float(f64),
    StringLit(String),
    CharLit(char),

    // Punctuation
    Dot,
    Comma,
    Colon,
    Semi,
    Hash,
    Bang,
    At,
    Question,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,

    // Operators
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    PlusPlus,
    MinusMinus,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    AmpEq,
    PipeEq,
    CaretEq,
    ShlEq,
    ShrEq,
    Eq,
    EqEq,
    BangEq,
    Lt,
    Le,
    Gt,
    Ge,
    Shl,
    Shr,
    Amp,
    Pipe,
    Caret,
    Tilde,
    AmpAmp,
    PipePipe,

    Newline,
    /// Synthetic file boundary markers emitted by preprocessor.
    FileBegin(String),
    FileEnd,
    Eof,
}

#[derive(Debug, Clone)]
pub struct Token {
    pub kind: TokenKind,
    pub span: SourceSpan,
    /// True if there was whitespace immediately before this token on the same line.
    pub space_before: bool,
}

pub fn lex_items(items: &[PreprocItem], diagnostics: &mut Vec<Diagnostic>) -> Vec<Token> {
    lex_source(items, diagnostics, false)
}

pub(crate) fn lex_source(
    items: &[PreprocItem],
    diagnostics: &mut Vec<Diagnostic>,
    strict: bool,
) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut in_block_comment = false;
    lex_item_list(
        items,
        &mut tokens,
        &mut in_block_comment,
        diagnostics,
        strict,
    );
    tokens.push(Token {
        kind: TokenKind::Eof,
        span: tokens.last().map(|t| t.span.clone()).unwrap_or_default(),
        space_before: true,
    });
    tokens
}

fn lex_item_list(
    items: &[PreprocItem],
    out: &mut Vec<Token>,
    in_block_comment: &mut bool,
    diagnostics: &mut Vec<Diagnostic>,
    strict: bool,
) {
    for item in items {
        match item {
            PreprocItem::Lines { file, lines } => {
                let file: Arc<str> = file.as_str().into();
                for (line_no, text) in lines {
                    lex_line(
                        &file,
                        *line_no,
                        text,
                        out,
                        in_block_comment,
                        diagnostics,
                        strict,
                    );
                }
            }
            PreprocItem::ImportedFile { file, items: sub } => {
                out.push(Token {
                    kind: TokenKind::FileBegin(file.clone()),
                    span: SourceSpan::new(file.as_str(), 1, 1),
                    space_before: true,
                });
                let mut sub_comment = false;
                let start = out.len();
                lex_item_list(sub, out, &mut sub_comment, diagnostics, strict);
                let mut opens = Vec::new();
                let mut nested = 0;
                for token in &out[start..] {
                    match token.kind {
                        TokenKind::FileBegin(_) => nested += 1,
                        TokenKind::FileEnd => nested -= 1,
                        TokenKind::LBrace if nested == 0 => opens.push(&token.span),
                        TokenKind::RBrace if nested == 0 && opens.pop().is_none() => diagnostics
                            .push(Diagnostic::syntax_error(
                                "Unexpected '}' in imported file",
                                token.span.clone(),
                            )),
                        _ => {}
                    }
                }
                if let Some(span) = opens.pop() {
                    diagnostics.push(Diagnostic::syntax_error(
                        "Missing '}' in imported file",
                        span.clone(),
                    ))
                }

                out.push(Token {
                    kind: TokenKind::FileEnd,
                    span: SourceSpan::new(file.as_str(), 1, 1),
                    space_before: true,
                });
            }
        }
    }
}

fn can_end_value(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Ident(_)
            | TokenKind::Int(_)
            | TokenKind::Float(_)
            | TokenKind::StringLit(_)
            | TokenKind::CharLit(_)
            | TokenKind::RParen
            | TokenKind::RBracket
            | TokenKind::PlusPlus
            | TokenKind::MinusMinus
    )
}

fn lex_line(
    file: &Arc<str>,
    line_no: usize,
    text: &str,
    out: &mut Vec<Token>,
    in_block_comment: &mut bool,
    diagnostics: &mut Vec<Diagnostic>,
    strict: bool,
) {
    let mut statement_start = out.len();
    let mut parens = 0usize;
    let mut ternaries = 0usize;
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    let mut had_space = true;

    while i < chars.len() {
        if *in_block_comment {
            if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                *in_block_comment = false;
                i += 2;
                had_space = true;
            } else {
                i += 1;
            }
            continue;
        }

        let ch = chars[i];
        if ch.is_whitespace() {
            had_space = true;
            i += 1;
            continue;
        }

        let col = i + 1;
        let span = SourceSpan::new(file.clone(), line_no, col);

        // Comments
        if ch == '/' && chars.get(i + 1) == Some(&'/') {
            break;
        }
        if ch == '/' && chars.get(i + 1) == Some(&'*') {
            *in_block_comment = true;
            i += 2;
            had_space = true;
            continue;
        }

        // Hex literal $xxxx
        if ch == '$' {
            i += 1;
            let start = i;
            while i < chars.len() && chars[i].is_ascii_hexdigit() {
                i += 1;
            }
            if i == start {
                diagnostics.push(Diagnostic::syntax_error(
                    "Expected hex digits after '$'",
                    span,
                ));
            } else {
                let s: String = chars[start..i].iter().collect();
                let v = i64::from_str_radix(&s, 16).unwrap_or_else(|_| {
                    diagnostics.push(Diagnostic::syntax_error(
                        format!("Number '${s}' is too large"),
                        span.clone(),
                    ));
                    0
                });
                out.push(Token {
                    kind: TokenKind::Int(v),
                    span,
                    space_before: had_space,
                });
            }
            had_space = false;
            continue;
        }

        // Binary literal %0101 vs modulo %
        if ch == '%' && chars.get(i + 1) != Some(&'=') {
            // Only a directive or a forced instruction mode introduces an
            // operand here. A qualified name such as foo.x ends a value.
            let prev_is_directive = match &out[statement_start..] {
                [Token {
                    kind: TokenKind::Dot,
                    ..
                }, Token {
                    kind: TokenKind::Ident(_),
                    ..
                }] => true,
                [Token {
                    kind: TokenKind::Ident(op),
                    ..
                }, Token {
                    kind: TokenKind::Dot,
                    ..
                }, Token {
                    kind: TokenKind::Ident(_),
                    ..
                }] => crate::cpu::supported_mnemonic(op),
                _ => false,
            };
            let prev_is_mnemonic = match out.last().map(|t| &t.kind) {
                Some(TokenKind::Ident(s)) => {
                    // In an expression, an identifier like tab or stz may be a variable.
                    out.len() == statement_start + 1 && crate::cpu::supported_mnemonic(s)
                }
                _ => false,
            };
            let prev_val = out.last().map(|t| can_end_value(&t.kind)).unwrap_or(false)
                && !prev_is_directive
                && !prev_is_mnemonic;
            if !prev_val && matches!(chars.get(i + 1), Some('0' | '1')) {
                i += 1;
                let start = i;
                while i < chars.len() && matches!(chars[i], '0' | '1') {
                    i += 1;
                }
                let s: String = chars[start..i].iter().collect();
                let v = i64::from_str_radix(&s, 2).unwrap_or_else(|_| {
                    diagnostics.push(Diagnostic::syntax_error(
                        format!("Number '%{s}' is too large"),
                        span.clone(),
                    ));
                    0
                });
                out.push(Token {
                    kind: TokenKind::Int(v),
                    span,
                    space_before: had_space,
                });
            } else {
                i += 1;
                out.push(Token {
                    kind: TokenKind::Percent,
                    span,
                    space_before: had_space,
                });
            }
            had_space = false;
            continue;
        }

        // Number literal (int or float)
        if ch.is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let mut is_float = false;
            if chars.get(i) == Some(&'.') && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit()) {
                is_float = true;
                i += 1;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if matches!(chars.get(i), Some('e' | 'E')) {
                let mut j = i + 1;
                if matches!(chars.get(j), Some('+' | '-')) {
                    j += 1;
                }
                if chars.get(j).is_some_and(|c| c.is_ascii_digit()) {
                    if strict {
                        diagnostics.push(Diagnostic::syntax_error(
                            "Exponent literals require Dropkick mode",
                            span.clone(),
                        ));
                    }
                    is_float = true;
                    i = j;
                    while i < chars.len() && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let s: String = chars[start..i].iter().collect();
            let kind = if is_float {
                TokenKind::Float(s.parse::<f64>().unwrap_or(0.0))
            } else {
                TokenKind::Int(s.parse::<i64>().unwrap_or_else(|_| {
                    diagnostics.push(Diagnostic::syntax_error(
                        format!("Number '{s}' is too large"),
                        span.clone(),
                    ));
                    0
                }))
            };
            out.push(Token {
                kind,
                span,
                space_before: had_space,
            });
            had_space = false;
            continue;
        }

        // String literal
        let escaped = ch == '@' && chars.get(i + 1) == Some(&'"');
        if ch == '"' || escaped {
            i += 1 + usize::from(escaped);
            let mut s = String::new();
            let mut closed = false;
            let mut warned = false;
            while i < chars.len() {
                let c = chars[i];
                if c == '"' {
                    i += 1;
                    closed = true;
                    break;
                }
                if (escaped || !strict) && c == '\\' && i + 1 < chars.len() {
                    i += 1;
                    if !escaped && !warned && diagnostics.len() < crate::limits::MAX_DIAGNOSTICS {
                        diagnostics.push(Diagnostic::warning("Plain string contains a Dropkick escape. Use strict mode for literal backslashes or an @ string for KickAssembler escapes",span.clone()));
                        warned = true;
                    }
                    match chars[i] {
                        'b' if escaped => s.push('\x08'),
                        'f' if escaped => s.push('\x0c'),
                        'n' => s.push('\n'),
                        'r' => s.push('\r'),
                        't' => s.push('\t'),
                        '"' => s.push('"'),
                        '\\' => s.push('\\'),
                        '$' if i + 2 < chars.len() => {
                            let h: String = chars[i + 1..i + 3].iter().collect();
                            if let Ok(v) = u8::from_str_radix(&h, 16) {
                                // 5.25 tags raw bytes as U+0800..U+08FF so
                                // later encoding changes cannot translate them.
                                s.push(if escaped {
                                    char::from_u32(0x800 + u32::from(v)).unwrap()
                                } else {
                                    v as char
                                });
                                i += 2;
                            } else {
                                if escaped {
                                    diagnostics.push(Diagnostic::syntax_error(
                                        "Unknown escape code",
                                        span.clone(),
                                    ));
                                } else {
                                    s.push('$');
                                }
                            }
                        }
                        _ if escaped => diagnostics.push(Diagnostic::syntax_error(
                            "Unknown escape code",
                            span.clone(),
                        )),
                        other => s.push(other),
                    }
                    i += 1;
                } else {
                    s.push(c);
                    i += 1;
                }
            }
            if !closed {
                diagnostics.push(Diagnostic::syntax_error(
                    "Unterminated string literal",
                    span.clone(),
                ));
            }
            out.push(Token {
                kind: TokenKind::StringLit(s),
                span,
                space_before: had_space,
            });
            had_space = false;
            continue;
        }

        // Char literal
        if ch == '\'' {
            i += 1;
            let c = if i < chars.len() && chars[i] == '\\' && i + 1 < chars.len() {
                i += 1;
                let esc = match chars[i] {
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    '\'' => '\'',
                    '\\' => '\\',
                    other => other,
                };
                i += 1;
                esc
            } else if i < chars.len() {
                let c = chars[i];
                i += 1;
                c
            } else {
                '\0'
            };
            if chars.get(i) == Some(&'\'') {
                i += 1;
            } else {
                diagnostics.push(Diagnostic::syntax_error(
                    "Unterminated character literal",
                    span.clone(),
                ));
            }
            out.push(Token {
                kind: TokenKind::CharLit(c),
                span,
                space_before: had_space,
            });
            had_space = false;
            continue;
        }

        // Identifier
        if ch.is_ascii_alphabetic() || ch == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let s: String = chars[start..i].iter().collect();
            out.push(Token {
                kind: TokenKind::Ident(s),
                span,
                space_before: had_space,
            });
            had_space = false;
            continue;
        }

        // Three-char, two-char, and single-char operators
        let next = chars.get(i + 1).copied();
        let next2 = chars.get(i + 2).copied();
        let (kind, adv) = match (ch, next, next2) {
            ('<', Some('<'), Some('=')) => (TokenKind::ShlEq, 3),
            ('>', Some('>'), Some('=')) => (TokenKind::ShrEq, 3),
            ('+', Some('+'), _) => (TokenKind::PlusPlus, 2),
            ('-', Some('-'), _) => (TokenKind::MinusMinus, 2),
            ('+', Some('='), _) => (TokenKind::PlusEq, 2),
            ('-', Some('='), _) => (TokenKind::MinusEq, 2),
            ('*', Some('='), _) => (TokenKind::StarEq, 2),
            ('/', Some('='), _) => (TokenKind::SlashEq, 2),
            ('%', Some('='), _) => (TokenKind::PercentEq, 2),
            ('&', Some('='), _) => (TokenKind::AmpEq, 2),
            ('|', Some('='), _) => (TokenKind::PipeEq, 2),
            ('^', Some('='), _) => (TokenKind::CaretEq, 2),
            ('=', Some('='), _) => (TokenKind::EqEq, 2),
            ('!', Some('='), _) => (TokenKind::BangEq, 2),
            ('<', Some('='), _) => (TokenKind::Le, 2),
            ('>', Some('='), _) => (TokenKind::Ge, 2),
            ('<', Some('<'), _) => (TokenKind::Shl, 2),
            ('>', Some('>'), _) => (TokenKind::Shr, 2),
            ('&', Some('&'), _) => (TokenKind::AmpAmp, 2),
            ('|', Some('|'), _) => (TokenKind::PipePipe, 2),
            ('.', _, _) => (TokenKind::Dot, 1),
            (',', _, _) => (TokenKind::Comma, 1),
            (':', _, _) => (TokenKind::Colon, 1),
            (';', _, _) => (TokenKind::Semi, 1),
            ('#', _, _) => (TokenKind::Hash, 1),
            ('!', _, _) => (TokenKind::Bang, 1),
            ('@', _, _) => (TokenKind::At, 1),
            ('?', _, _) => (TokenKind::Question, 1),
            ('(', _, _) => (TokenKind::LParen, 1),
            (')', _, _) => (TokenKind::RParen, 1),
            ('[', _, _) => (TokenKind::LBracket, 1),
            (']', _, _) => (TokenKind::RBracket, 1),
            ('{', _, _) => (TokenKind::LBrace, 1),
            ('}', _, _) => (TokenKind::RBrace, 1),
            ('+', _, _) => (TokenKind::Plus, 1),
            ('-', _, _) => (TokenKind::Minus, 1),
            ('*', _, _) => (TokenKind::Star, 1),
            ('/', _, _) => (TokenKind::Slash, 1),
            ('=', _, _) => (TokenKind::Eq, 1),
            ('<', _, _) => (TokenKind::Lt, 1),
            ('>', _, _) => (TokenKind::Gt, 1),
            ('&', _, _) => (TokenKind::Amp, 1),
            ('|', _, _) => (TokenKind::Pipe, 1),
            ('^', _, _) => (TokenKind::Caret, 1),
            ('~', _, _) => (TokenKind::Tilde, 1),
            _ => {
                diagnostics.push(Diagnostic::syntax_error(
                    format!("Unexpected character '{ch}'"),
                    span,
                ));
                i += 1;
                had_space = false;
                continue;
            }
        };
        // A ternary colon and the separators in a for header do not start instructions.
        match kind {
            TokenKind::LParen => parens += 1,
            TokenKind::RParen => {
                parens = parens.saturating_sub(1);
                if parens == 0 {
                    statement_start = out.len() + 1;
                }
            }
            TokenKind::Question => ternaries += 1,
            TokenKind::Colon if ternaries > 0 => ternaries -= 1,
            TokenKind::LBrace | TokenKind::RBrace | TokenKind::Colon | TokenKind::Semi
                if parens == 0 =>
            {
                statement_start = out.len() + 1
            }
            _ => {}
        }
        i += adv;
        out.push(Token {
            kind,
            span,
            space_before: had_space,
        });
        had_space = false;
    }

    // End of line
    out.push(Token {
        kind: TokenKind::Newline,
        span: SourceSpan::new(file.clone(), line_no, text.len() + 1),
        space_before: false,
    });
}
