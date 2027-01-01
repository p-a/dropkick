//! Builtin dispatch and argument validation shared by scripting functions and methods.
mod binary;
mod collections;
mod conversion;
mod geometry;
mod java_math;
mod math;
mod pictures;
mod sid;
mod signatures;
mod strings;
pub(super) use math::pure_math;
pub(super) use signatures::MathFunction;
use signatures::*;

use super::*;

impl<'a> ExecCtx<'a> {
    /// Convert a checked numeric argument to an index below `len`.
    fn index_arg(&mut self, arg: &Value, len: usize, span: &SourceSpan) -> Option<usize> {
        let raw = arg.as_i64()?;
        let index = usize::try_from(raw).ok().filter(|&i| i < len);
        if index.is_none() {
            self.error_code(
                DiagnosticCode::IndexOutOfBounds,
                format!("Index out of bounds: {raw} (size {len})"),
                span,
            );
        }
        index
    }

    fn check_args(
        &mut self,
        what: std::fmt::Arguments<'_>,
        spec: ArgumentSpec,
        args: &mut [Value],
        span: &SourceSpan,
        method: Option<(&Method<'_>, &str)>,
    ) -> bool {
        if let Err(message) = spec.check_count(what, args.len()) {
            self.error_code(DiagnosticCode::InvalidArgumentCount, message, span);
            return false;
        }
        if let Some((call, name)) = method {
            if let Some(receiver) = call.locked_receiver() {
                self.error_code(
                    DiagnosticCode::LockedCollection,
                    format!("Cannot '{name}' on a locked {receiver}"),
                    span,
                );
                return false;
            }
        }
        if let Err(message) = spec.prepare(what, args) {
            self.error_code(DiagnosticCode::TypeMismatch, message, span);
            return false;
        }
        true
    }

    pub(super) fn eval_method_call(
        &mut self,
        obj: Value,
        method: &str,
        args: &mut Vec<Value>,
        span: &SourceSpan,
    ) -> Value {
        if obj.is_unresolved() || args.iter().any(|a| a.is_unresolved()) {
            return Value::Unresolved;
        }
        if self.strict_kickass {
            let extension = match &obj {
                Value::String(_) => {
                    matches!(
                        method,
                        "length"
                            | "trim"
                            | "indexOf"
                            | "contains"
                            | "startsWith"
                            | "endsWith"
                            | "replace"
                            | "split"
                    ) || method == "substring" && args.len() == 1
                }
                Value::List(_) => method == "contains",
                Value::Hashtable(_) => method == "size",
                Value::OutputFile(_) => method == "writeln" && args.is_empty(),
                _ => false,
            };
            if extension {
                return self.fail_code(
                    DiagnosticCode::UnknownMethod,
                    format!("KickAssembler 5.25 does not support this call to '{method}'"),
                    span,
                );
            }
        }
        let receiver = obj.type_name();
        let Some((call, spec)) = resolve_method(obj, method) else {
            return self.fail_code(
                DiagnosticCode::UnknownMethod,
                format!("Unknown method '{method}' on {receiver}"),
                span,
            );
        };
        if !self.check_args(
            format_args!("Method '{method}'"),
            spec,
            args,
            span,
            Some((&call, method)),
        ) {
            return Value::Unresolved;
        }
        match call {
            Method::Vector(v, op) => self.vector_method(v, op, args, span),
            Method::Matrix(m, op) => self.matrix_method(m, op, args, span),
            Method::Struct(fields, op) => self.call_struct_method(fields, op, args, span),
            Method::List(list, op) => self.call_list_method(list, op, args, span),
            Method::Map(map, op) => self.call_hashtable_method(map, op, args, span),
            Method::String(s, op) => self.call_string_method(&s, op, args, span),
            Method::File(name, FileMethod::WriteLine) => {
                let line = args.first().map_or("", text_arg);
                self.charge(line.len() + 1);
                if self.budget.fatal {
                    return Value::Unresolved;
                }
                let Some(bytes) = self.pass.script_files.get_mut::<str>(&name) else {
                    return self.fail_code(
                        DiagnosticCode::TypeMismatch,
                        "File has not been created in this pass",
                        span,
                    );
                };
                if bytes.len().saturating_add(line.len()) >= MAX_OUTPUT_BYTES {
                    return self.fail_code(
                        DiagnosticCode::ResourceLimit,
                        "Script output too large",
                        span,
                    );
                }
                bytes.extend_from_slice(line.as_bytes());
                bytes.push(b'\n');
                Value::Null
            }
            Method::ArgumentType(tag) => Value::int(tag),
            Method::ArgumentValue(value) => *value,
            Method::SidData(sid) => self
                .index_arg(&args[0], sid.data.len(), span)
                .map_or(Value::Unresolved, |i| Value::int(sid.data[i] as i64)),
            Method::Binary(bin, op) => self.call_binary_method(&bin, op, args, span),
            Method::Section(bin, name) => self.call_section(&bin, name, args, span),
            Method::Picture(pic, op) => {
                let coord = |i: usize| args[i].as_i64().unwrap_or(0);
                let (x, y) = (coord(0), coord(1));
                let result = match op {
                    PictureMethod::Pixel => pic.get_pixel(x, y).map(i64::from),
                    PictureMethod::SinglecolorByte => pic.get_singlecolor_byte(x, y).map(i64::from),
                    PictureMethod::MulticolorByte => pic.get_multicolor_byte(x, y).map(i64::from),
                };
                match result {
                    Ok(n) => Value::int(n),
                    Err(e) => self.fail_code(DiagnosticCode::IndexOutOfBounds, e, span),
                }
            }
        }
    }

    pub(super) fn eval_builtin_call(
        &mut self,
        name: &str,
        args: &mut [Value],
        span: &SourceSpan,
    ) -> Value {
        if self.strict_kickass && name == "LoadFile" {
            return self.fail_code(
                DiagnosticCode::UnknownFunction,
                "Use LoadBinary in KickAssembler 5.25",
                span,
            );
        }
        let Some((operation, spec)) = builtin(name) else {
            // May be a forward-defined user `.function` later in the file!
            self.pass.convergence.unresolved += 1;
            return self.fail_code(
                DiagnosticCode::UnknownFunction,
                format!("Unknown function '{name}'"),
                span,
            );
        };
        if args.iter().any(|a| a.is_unresolved()) {
            return Value::Unresolved;
        }
        if !self.check_args(format_args!("Function '{name}'"), spec, args, span, None) {
            return Value::Unresolved;
        }
        let int = |i: usize| args.get(i).and_then(|v| v.as_i64()).unwrap_or(0);
        match operation {
            // Collections & constructors
            Builtin::Construct(Constructor::List) => match usize::try_from(int(0)) {
                Ok(n) if n <= MAX_LIST_SIZE => self.new_list(vec![Value::Null; n]),
                _ => self.fail_code(
                    DiagnosticCode::ResourceLimit,
                    format!(
                        "List size must be between 0 and {MAX_LIST_SIZE}, found {}",
                        int(0)
                    ),
                    span,
                ),
            },
            Builtin::Construct(Constructor::Hashtable) => {
                let map = HashData::new();
                self.containers.track_hash(&map);
                Value::Hashtable(map)
            }
            Builtin::Construct(Constructor::CmdArgument) => {
                let arg_type = int(0);
                if self.strict_kickass && args[1].as_f64().is_none() {
                    return self.fail_code(
                        DiagnosticCode::TypeMismatch,
                        "Expected a numeric command argument",
                        span,
                    );
                }
                if !(-5..=14).contains(&arg_type) {
                    return self.fail_code(
                        DiagnosticCode::InvalidAddressingMode,
                        "Invalid argument type constant",
                        span,
                    );
                }
                if args[1].cmd_arg_depth() > MAX_CMD_ARG_DEPTH {
                    return self.fail_code(
                        DiagnosticCode::ResourceLimit,
                        "CmdArgument values are nested too deeply",
                        span,
                    );
                }
                let value = self.read_element(args[1].clone());
                Value::CmdArg {
                    arg_type,
                    value: Box::new(value),
                }
            }

            Builtin::Construct(Constructor::CreateFile) => {
                let path = text_arg(&args[0]);
                self.charge(path.len() + 64);
                self.pass.script_files.insert(path.to_owned(), Vec::new());
                Value::OutputFile(path.to_owned().into())
            }
            Builtin::Construct(Constructor::LoadSid) => self.load_sid(text_arg(&args[0]), span),
            Builtin::Construct(Constructor::LoadBinary) => self.load_binary(
                text_arg(&args[0]),
                args.get(1).map(text_arg).unwrap_or_default().to_owned(),
                span,
            ),
            Builtin::Construct(Constructor::LoadPicture) => self.load_picture(
                text_arg(&args[0]),
                args.get(1).and_then(|v| match v {
                    Value::List(list) => Some(list.as_ref()),
                    _ => None,
                }),
                span,
            ),
            Builtin::Format(format) => self.format_integer(format, int(0), int(1)),
            Builtin::Geometry(op) => self.geometry(op, args),
            Builtin::Math(function) => self.eval_math(function, args, span),
        }
    }
}

pub(super) fn builtin_arity(name: &str, count: usize) -> Option<bool> {
    builtin(name).map(|(_, spec)| spec.check_count(format_args!("{name}"), count).is_ok())
}

/// The function `name` of the math library that depends on its arguments only.
pub(super) fn math_function(name: &str, args: usize) -> Option<MathFunction> {
    builtin(name).and_then(|(builtin, spec)| match builtin {
        Builtin::Math(function) if spec.check_count(format_args!("{name}"), args).is_ok() => {
            Some(function)
        }
        _ => None,
    })
}

pub(super) fn is_builtin(name: &str) -> bool {
    builtin(name).is_some()
}

pub(super) fn populate_builtin_constants(root: &mut Scope) {
    let mut define = |name: &str, value: Value| {
        root.symbols
            .insert(Name::new(name), Symbol::built_in(value));
    };

    define("null", Value::Null);

    // C64 VIC-II colors
    let colors = [
        ("BLACK", 0),
        ("WHITE", 1),
        ("RED", 2),
        ("CYAN", 3),
        ("PURPLE", 4),
        ("GREEN", 5),
        ("BLUE", 6),
        ("YELLOW", 7),
        ("ORANGE", 8),
        ("BROWN", 9),
        ("LIGHT_RED", 10),
        ("DARK_GRAY", 11),
        ("DARK_GREY", 11),
        ("GRAY", 12),
        ("GREY", 12),
        ("LIGHT_GREEN", 13),
        ("LIGHT_BLUE", 14),
        ("LIGHT_GRAY", 15),
        ("LIGHT_GREY", 15),
    ];
    for (k, v) in colors {
        define(k, Value::int(v));
    }

    // Math constants
    define("PI", Value::Number(std::f64::consts::PI));
    define("E", Value::Number(std::f64::consts::E));

    // Addressing mode type constants for CmdArgument
    for &(name, tag) in at::CONSTANTS {
        define(name, Value::int(tag));
    }

    // Binary file template constants
    define("BF_KOALA", Value::text("BF_KOALA"));
    define("BF_C64FILE", Value::text("BF_C64FILE"));

    // 6502/6510 opcode constants (LDA_IMM, JSR_ABS, BIT_ABS, RTS, ...)
    for (name, op) in builtin_opcode_constants() {
        define(&name, Value::int(op as i64));
    }
}

#[cfg(test)]
mod coverage;

pub use signatures::{script_signatures, ScriptSignature};
