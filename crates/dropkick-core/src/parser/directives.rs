use super::*;

// Keep aliases and parser selection together. The typed dispatch is exhaustive.
macro_rules! directives {
    ($($kind:ident => $name:literal $(| $alias:literal)* : $parse:ident $(($arg:expr))?),+ $(,)?) => {
        enum Directive { $($kind,)+ }
        impl Directive {
            fn resolve(name: &str) -> Option<Self> {
                match name {
                    $($name $(| $alias)* => Some(Self::$kind),)+
                    _ => None,
                }
            }

            fn parse(self, parser: &mut Parser, span: SourceSpan) -> Option<Stmt> {
                match self { $(Self::$kind => parser.$parse(span $(, $arg)?),)+ }
            }
        }
        pub const DIRECTIVES: &[&str] = &[$($name, $($alias,)*)+];
    };
}

directives! {
    Byte => "byte" | "by": parse_data(DataKind::Byte),
    Word => "word" | "wo": parse_data(DataKind::Word),
    Dword => "dword" | "dw": parse_data(DataKind::Dword),
    Text => "text" | "te": parse_data(DataKind::Text),
    Fill => "fill": parse_fill(FillKind::Byte),
    FillWord => "fillword": parse_fill(FillKind::Word),
    LoHiFill => "lohifill": parse_fill(FillKind::LoHi),
    Align => "align": parse_align,
    Pc => "pc": parse_pc,
    PseudoPc => "pseudopc": parse_pseudo_pc,
    Label => "label": parse_label,
    Define => "define": parse_define,
    Const => "const": parse_const,
    Var => "var": parse_var,
    Eval => "eval": parse_eval,
    If => "if": parse_if_stmt,
    For => "for": parse_for,
    While => "while": parse_while,
    Function => "function": parse_function,
    Return => "return": parse_return,
    Macro => "macro": parse_macro,
    PseudoCommand => "pseudocommand": parse_pseudo_command,
    Namespace => "namespace": parse_namespace,
    FileNamespace => "filenamespace": parse_file_namespace,
    Import => "import": parse_import,
    Encoding => "encoding": parse_encoding,
    Segment => "segment": parse_segment,
    SegmentDef => "segmentdef": parse_segment_def,
    Disk => "disk": parse_disk,
    SegmentOut => "segmentout": parse_segment_out,
    File => "file": parse_file,
    Struct => "struct": parse_struct,
    Enum => "enum": parse_enum,
    Print => "print": parse_print(false),
    PrintNow => "printnow": parse_print(true),
    Error => "error": parse_error,
    ErrorIf => "errorif": parse_error_if,
    Assert => "assert": parse_assert,
    AssertError => "asserterror": parse_assert_error,
    Modify => "modify": parse_modify(false),
    FileModify => "filemodify": parse_modify(true),
    Plugin => "plugin": parse_plugin,
    Break => "break": parse_break,
    Watch => "watch": parse_watch,
    ZeroPage => "zp": parse_zp,
    MemBlock => "memblock": parse_memblock,
    Cpu => "cpu": parse_cpu,
}

#[test]
fn directive_names_are_unique() {
    let mut names = std::collections::HashSet::new();
    for &name in DIRECTIVES {
        assert!(
            names.insert(name) && Directive::resolve(name).is_some(),
            "{name}"
        );
    }
}

impl Parser {
    pub(super) fn parse_directive(&mut self, span: SourceSpan) -> Option<Stmt> {
        let name = self.expect_ident().ok()?;
        let canonical = name.to_ascii_lowercase();
        match Directive::resolve(if self.strict_kickass {
            &name
        } else {
            &canonical
        }) {
            Some(
                Directive::Function
                | Directive::Macro
                | Directive::PseudoCommand
                | Directive::Struct
                | Directive::Byte
                | Directive::Text
                | Directive::Word
                | Directive::Dword
                | Directive::Fill
                | Directive::FillWord
                | Directive::LoHiFill
                | Directive::Align
                | Directive::Label,
            ) if self.strict_kickass && self.inside_function => {
                self.diagnostics
                    .push(Diagnostic::syntax_error("Invalid directive", span));
                None
            }
            Some(directive) => directive.parse(self, span),
            None => {
                self.diagnostics.push(Diagnostic::syntax_error(
                    format!("Unknown directive '.{name}'"),
                    span,
                ));
                None
            }
        }
    }

    pub(super) fn parse_bracket_params(
        &mut self,
        span: &SourceSpan,
    ) -> Option<Vec<(String, Expr)>> {
        let mut params = Vec::new();
        if matches!(self.peek().kind, TokenKind::LBracket) {
            self.pos += 1;
            loop {
                self.skip_newlines();
                if matches!(self.peek().kind, TokenKind::RBracket | TokenKind::Eof) {
                    break;
                }
                let k = self.expect_ident().ok()?;
                let v = if matches!(self.peek().kind, TokenKind::Eq) {
                    self.pos += 1;
                    self.parse_expr()?
                } else {
                    Expr {
                        kind: ExprKind::Bool(true),
                        span: span.clone(),
                    }
                };
                params.push((k.to_string(), v));
                self.skip_newlines();
                if matches!(self.peek().kind, TokenKind::Comma) {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            self.expect(&TokenKind::RBracket).ok()?;
        }
        Some(params)
    }

    pub(super) fn parse_opt_root_ident(&mut self) -> Option<(Name, bool)> {
        let root = if matches!(self.peek().kind, TokenKind::At) {
            self.pos += 1;
            true
        } else {
            false
        };
        let name = self.expect_ident().ok()?;
        Some((name, root))
    }

    pub(super) fn parse_param_list(&mut self) -> Option<Vec<Name>> {
        self.expect(&TokenKind::LParen).ok()?;
        let mut params = Vec::new();
        self.skip_newlines();
        if !matches!(self.peek().kind, TokenKind::RParen) {
            loop {
                self.skip_newlines();
                params.push(self.expect_ident().ok()?);
                self.skip_newlines();
                if matches!(self.peek().kind, TokenKind::Comma) {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }
        self.expect(&TokenKind::RParen).ok()?;
        Some(params)
    }
}

#[cfg(test)]
mod coverage {
    use super::*;
    use crate::{lexer::lex_items, preproc::PreprocItem};

    fn parse(source: &str) -> (Vec<Stmt>, Vec<Diagnostic>) {
        let mut errors = Vec::new();
        let items = [PreprocItem::Lines {
            file: "test.asm".into(),
            lines: vec![(1, source.into())],
        }];
        let mut parser = Parser::new(lex_items(&items, &mut errors));
        let statements = parser.parse_program();
        errors.extend(parser.diagnostics);
        (statements, errors)
    }

    #[test]
    fn valid_and_malformed_syntax_for_every_directive() {
        for &name in DIRECTIVES {
            let args = match name {
                "byte" | "by" | "word" | "wo" | "dword" | "dw" | "eval" | "return" | "print"
                | "printnow" | "break" | "watch" => "1",
                "text" | "te" | "error" => "\"a\"",
                "fill" | "fillword" | "lohifill" => "1,2",
                "align" => "16",
                "pc" => "=$1000",
                "pseudopc" => "$1000 {}",
                "label" | "var" | "const" => "v=1",
                "if" | "while" => "(false) {}",
                "for" => "(var i=0;i<2;i++) {}",
                "function" | "macro" | "modify" => "f() {}",
                "filemodify" => "f()",
                "pseudocommand" => "f x {}",
                "namespace" => "f {}",
                "filenamespace" | "segment" => "f",
                "segmentout" => r#"[segments="S"]"#,
                "segmentdef" => "f [start=$1000]",
                "disk" => r#"[filename="x.d64"] {}"#,
                "file" => "[name=\"test.prg\"]",
                "import" => "binary \"bin\"",
                "encoding" => "\"ascii\"",
                "define" => "x { .var x=1 }",
                "struct" => "S { x }",
                "enum" => "{ x=1 }",
                "errorif" => "false,\"no\"",
                "assert" => "\"test\",1,1",
                "asserterror" => "\"test\",missing",
                "plugin" => "\"test.wasm\"",
                "zp" => "{}",
                "memblock" => r#""block""#,
                "cpu" => "_6502",
                _ => panic!("Missing syntax sample for .{name}"),
            };
            let (stmts, errors) = parse(&format!(".{name} {args}"));
            assert!(
                errors.is_empty() && stmts.len() == 1,
                ".{name} {args}: {errors:?}"
            );
            if name == "cpu" {
                assert!(matches!(stmts[0].kind, StmtKind::Cpu { .. }));
            }
            let (_, errors) = parse(&format!(".{name} )"));
            assert!(
                errors
                    .iter()
                    .any(|e| e.code == crate::DiagnosticCode::Syntax),
                ".{name}"
            );
        }
    }
}
