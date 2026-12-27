//! Parameter names, valid contexts and conversions for .segment, .segmentdef and .file.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ParameterContext {
    Segment,
    File,
}
use ParameterContext::{File, Segment};

// Each group shares one conversion. The resulting enum carries the converted
// value, so applying a parameter cannot accidentally use another conversion.
macro_rules! parameters {
    ($($convert:ident -> $ty:ty { $($kind:ident => $name:literal in $allowed:pat),+ $(,)? })+) => {
        enum Parameter { $($($kind($ty),)+)+ }
        impl ExecCtx<'_> {
            fn parameter(
                &mut self,
                key: &str,
                context: ParameterContext,
                value: &Value,
                span: &SourceSpan,
            ) -> Option<Parameter> {
                let name = key.to_ascii_lowercase();
                match (name.as_str(), context) {
                    $($(
                        ($name, $allowed) => Some(Parameter::$kind(self.$convert(key, value, span))),
                    )+)+
                    _ => {
                        let message = match name.as_str() {
                            $($($name |)+)+ "mbfiles" =>
                                format!("Parameter '{key}' is not supported here"),
                            _ => format!("Unknown parameter '{key}'"),
                        };
                        self.error_code(DiagnosticCode::UnknownParameter, message, span);
                        None
                    }
                }
            }
        }
        pub const PARAMETERS: &[(&str,bool,bool)] = &[$($(($name,matches!(Segment,$allowed),matches!(File,$allowed)),)+)+];
    };
}

parameters! {
    address_param -> Option<u32> {
        Min => "min" in Segment | File,
        Max => "max" in Segment | File,
        Start => "start" in Segment,
        Align => "align" in Segment,
    }
    flag_param -> bool {
        Fill => "fill" in Segment | File,
        AllowOverlap => "allowoverlap" in Segment | File,
        Virtual => "virtual" in Segment,
    }
    byte_param -> u8 { FillByte => "fillbyte" in Segment | File }
    text_param -> String {
        Dest => "dest" in Segment,
        Name => "name" in File,
        Type => "type" in File,
        StartAfter => "startafter" in Segment,
        OutPrg => "outprg" in Segment,
        OutBin => "outbin" in Segment,
    }
    segment_list -> Vec<String> { Segments => "segments" in Segment | File }
    // Only affect KickAssembler's memory map and debug files.
    ignored_param -> () { Hide => "hide" in Segment }
}

impl ExecCtx<'_> {
    pub(super) fn eval_segment_params(
        &mut self,
        params: &[(String, Expr)],
        context: ParameterContext,
    ) -> SegmentParams {
        use Parameter::*;
        let mut p = SegmentParams::default();
        let mut keys = HashSet::new();
        for (key, expr) in params {
            if self.strict_kickass && !keys.insert(key) {
                self.error_code(
                    DiagnosticCode::UnknownParameter,
                    format!("Duplicate parameter '{key}'"),
                    &expr.span,
                );
                continue;
            }
            let value = self.eval_expr(expr);
            if value.is_unresolved() {
                self.pass.convergence.unresolved += 1;
                continue;
            }
            let span = &expr.span;
            let lower = key.to_ascii_lowercase();
            if self.strict_kickass && !key.starts_with('_') {
                let spelling = match lower.as_str() {
                    "allowoverlap" => "allowOverlap",
                    "fillbyte" => "fillByte",
                    "startafter" => "startAfter",
                    "outprg" => "outPrg",
                    "prgfiles" => "prgFiles",
                    "sidfiles" => "sidFiles",
                    "outbin" => "outBin",
                    _ => &lower,
                };
                if spelling != key {
                    self.error_code(
                        DiagnosticCode::UnknownParameter,
                        format!("Expected parameter '{spelling}'"),
                        span,
                    );
                    continue;
                }
            }
            if matches!(lower.as_str(), "prgfiles" | "sidfiles") {
                if let Some(files) = self.checked_text(&value, span) {
                    p.imports
                        .extend(self.imported_blocks(&files, lower == "sidfiles", span));
                }
                continue;
            }
            if lower == "modify" {
                p.rules.modifier = self.checked_text(&value, span);
                continue;
            }
            if lower.starts_with('_')
                || matches!(
                    lower.as_str(),
                    "marg1" | "marg2" | "marg3" | "marg4" | "marg5"
                )
            {
                if let Some(arg) = self.modifier_arg(&value, span) {
                    p.rules.arguments.push((lower, arg));
                }
                continue;
            }
            let Some(param) = self.parameter(key, context, &value, span) else {
                continue;
            };
            match param {
                Min(v) => p.rules.min = v,
                Max(v) => p.rules.max = v,
                Start(v) => p.start = v,
                Align(Some(0)) => {
                    self.error_code(
                        DiagnosticCode::InvalidAlignment,
                        "'align' must be positive",
                        span,
                    );
                    p.align = None;
                }
                Align(v) => p.align = v,
                Fill(v) => p.rules.fill = v,
                AllowOverlap(v) => p.rules.allow_overlap = v,
                Virtual(v) => p.is_virtual = v,
                FillByte(v) => p.rules.fill_byte = v,
                Name(v) => p.name = Some(v),
                Type(v) => match v.to_ascii_lowercase().as_str() {
                    "prg" => p.format = Some(OutputFormat::Prg),
                    "bin" => p.format = Some(OutputFormat::Bin),
                    other => self.error_code(
                        DiagnosticCode::UnknownFileType,
                        format!("Unknown file type '{other}' (expected \"prg\" or \"bin\")"),
                        span,
                    ),
                },
                StartAfter(v) => p.start_after = Some(v),
                OutPrg(v) => p.out_prg = Some(v),
                OutBin(v) => p.out_bin = Some(v),
                Segments(v) => p.segments.extend(v),
                Hide(()) => (),
                Dest(dest) => p.dest = dest,
            }
        }
        if self.strict_kickass {
            for (key, expr) in params {
                if !key.starts_with('_')
                    && !matches!(
                        key.as_str(),
                        "marg1" | "marg2" | "marg3" | "marg4" | "marg5"
                    )
                {
                    continue;
                }
                match p.rules.modifier.as_deref() {
                    Some("BasicUpstart") if key == "_start" => (),
                    None | Some("BasicUpstart") => self.error_code(
                        DiagnosticCode::UnknownParameter,
                        format!("Unexpected modifier argument '{key}'"),
                        &expr.span,
                    ),
                    Some(_) => (),
                }
            }
        }
        p
    }

    fn byte_param(&mut self, _: &str, v: &Value, span: &SourceSpan) -> u8 {
        self.number_from(v, "'fillByte'", span).unwrap_or(0) as u8
    }

    fn text_param(&mut self, _: &str, v: &Value, span: &SourceSpan) -> String {
        self.script_text(v, span)
    }

    fn segment_list(&mut self, _: &str, v: &Value, span: &SourceSpan) -> Vec<String> {
        self.script_text(v, span)
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect()
    }

    fn ignored_param(&mut self, _: &str, _: &Value, _: &SourceSpan) {}

    fn address_param(&mut self, key: &str, v: &Value, span: &SourceSpan) -> Option<u32> {
        let what = format!("'{key}'");
        let n = self.number_from(v, &what, span)?;
        self.address_from(n, &what, span)
    }

    pub(super) fn flag_param(&mut self, key: &str, v: &Value, span: &SourceSpan) -> bool {
        if let Value::Bool(b) = v {
            return *b;
        }
        self.error_code(
            DiagnosticCode::TypeMismatch,
            format!("'{key}' must be true or false, found {}", v.type_name()),
            span,
        );
        false
    }
}

#[test]
fn parameter_names_are_unique() {
    let mut seen = HashSet::new();
    for &(name, segment, file) in PARAMETERS {
        assert!(seen.insert(name) && (segment || file), "{name}");
    }
}

#[test]
fn parameter_contexts_and_conversions() {
    use crate::{assemble, MemoryFileProvider};
    let mut files = MemoryFileProvider::new();
    for &(key, segment, file) in PARAMETERS {
        let (valid, invalid) = match key {
            "min" | "max" | "start" | "align" | "fillbyte" => ("8", Some("true")),
            "fill" | "allowoverlap" | "virtual" => ("false", Some("42")),
            "type" => ("\"bin\"", Some("\"other\"")),
            "name" | "outprg" | "outbin" => ("\"a.bin\"", None),
            "segments" | "startafter" => ("\"Default\"", None),
            "hide" | "dest" => ("true", None),
            _ => panic!("Missing parameter example for {key}"),
        };
        for (context, allowed) in [(Segment, segment), (File, file)] {
            let source = |value: &str| match context {
                Segment => format!(".segmentdef S [{key}={value}]"),
                File if key == "name" => format!(".file [name={value}]"),
                File => format!(".file [name=\"test.prg\",{key}={value}]"),
            };
            let mut check = |value: &str, expected: Option<DiagnosticCode>| {
                let program = source(value);
                files.add_text("test.asm", program.clone());
                let result = assemble("test.asm", &files, &Default::default());
                assert_eq!(
                    result.first_error().map(|d| d.code),
                    expected,
                    "{program}: {:?}",
                    result.diagnostics
                );
            };
            check(
                valid,
                (!allowed).then_some(DiagnosticCode::UnknownParameter),
            );
            if allowed {
                if let Some(bad) = invalid {
                    check(
                        bad,
                        Some(if key == "type" {
                            DiagnosticCode::UnknownFileType
                        } else {
                            DiagnosticCode::TypeMismatch
                        }),
                    );
                } else {
                    // Text and ignored options accept any resolved value.
                    check(")", Some(DiagnosticCode::Syntax));
                }
            }
        }
    }
}
