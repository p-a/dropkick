//! Resolve script names and argument rules together. Execution matches typed operations
//! exhaustively, so adding a supported name cannot fall through to an unrelated method.
use super::*;

#[derive(Debug, Clone, Copy)]
enum Argument {
    Any,
    Number,
    List,
    // These arguments accept any value through KickAssembler script conversion.
    Text,
}

use Argument::*;

pub(super) struct ArgumentSpec {
    required: &'static [Argument],
    tail: Tail,
}

enum Tail {
    None,
    Optional(Argument),
    Repeat(&'static [Argument]),
}

impl ArgumentSpec {
    fn new(required: &'static [Argument]) -> Self {
        Self {
            required,
            tail: Tail::None,
        }
    }

    fn optional(self, kind: Argument) -> Self {
        Self {
            tail: Tail::Optional(kind),
            ..self
        }
    }

    fn repeating(self, group: &'static [Argument]) -> Self {
        Self {
            tail: Tail::Repeat(group),
            ..self
        }
    }

    pub(super) fn check_count(
        &self,
        what: std::fmt::Arguments<'_>,
        count: usize,
    ) -> Result<(), String> {
        let min = self.required.len();
        let expected = match self.tail {
            Tail::None if count == min => return Ok(()),
            Tail::None => min.to_string(),
            Tail::Optional(_) if (min..=min + 1).contains(&count) => return Ok(()),
            Tail::Optional(_) => format!("{min} to {}", min + 1),
            Tail::Repeat(_) if count < min => format!("at least {min}"),
            Tail::Repeat(group) if (count - min).is_multiple_of(group.len()) => return Ok(()),
            Tail::Repeat(group) => {
                return Err(format!(
                    "{what} expects groups of {} arguments, found {count}",
                    group.len()
                ))
            }
        };
        Err(format!(
            "{what} expects {expected} argument(s), found {count}"
        ))
    }

    /// Called after checking arity and receiver locks. Preserve forward markers
    /// on unconstrained arguments, including keys and stored list elements.
    pub(super) fn prepare(
        &self,
        what: std::fmt::Arguments<'_>,
        args: &mut [Value],
    ) -> Result<(), String> {
        for (index, arg) in args.iter_mut().enumerate() {
            let kind = self
                .required
                .get(index)
                .copied()
                .unwrap_or_else(|| match self.tail {
                    Tail::Optional(kind) => kind,
                    Tail::Repeat(group) => group[(index - self.required.len()) % group.len()],
                    Tail::None => unreachable!("checked argument count"),
                });
            let expected = match kind {
                Number if arg.as_f64().is_none() => "a number",
                List if !matches!(arg, Value::List(_)) => "a list",
                Text if !matches!(arg, Value::String(_)) => {
                    *arg = Value::text(arg.try_script_string()?);
                    continue;
                }
                _ => continue,
            };
            return Err(format!(
                "{what} expects {expected}, found {} at argument {}",
                arg.type_name(),
                index + 1
            ));
        }
        Ok(())
    }
}

pub(super) fn text_arg(arg: &Value) -> &str {
    let Value::String(s) = arg else {
        unreachable!("prepared text argument")
    };
    s
}

use ArgumentSpec as Args;

// A declaration owns the enum, script spellings (including aliases), and
// validation rules. Implementations still match exhaustively on the enum.
macro_rules! operations {
    ($kind:ident { $($variant:ident => $name:literal $(| $alias:literal)* : $args:expr),+ $(,)? }) => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        pub(in crate::assembler) enum $kind { $($variant),+ }

        impl $kind {
            fn resolve(name: &str) -> Option<(Self, ArgumentSpec)> {
                match name {
                    $($name $(| $alias)* => Some((Self::$variant, $args)),)+
                    _ => None,
                }
            }

            pub(super) const NAMES: &'static [&'static str] = &[$($name, $($alias,)*)+];
        }
    };
}

operations! { Geometry {
Vector=>"Vector":Args::new(&[Number,Number,Number]),
Matrix=>"Matrix":Args::new(&[]),
Move=>"MoveMatrix":Args::new(&[Number,Number,Number]),
Scale=>"ScaleMatrix":Args::new(&[Number,Number,Number]),
Rotation=>"RotationMatrix":Args::new(&[Number,Number,Number]),
Perspective=>"PerspectiveMatrix":Args::new(&[Number]),
} }
operations! { VectorMethod {
X=>"getX":Args::new(&[]),Y=>"getY":Args::new(&[]),Z=>"getZ":Args::new(&[]),
Get=>"get":Args::new(&[Number]),Cross=>"X":Args::new(&[Any]),
} }
operations! { MatrixMethod {
Get=>"get":Args::new(&[Number,Number]),Set=>"set":Args::new(&[Number,Number,Number]),
} }
operations! { Constructor {
    List => "List": Args::new(&[]).optional(Number),
    Hashtable => "Hashtable": Args::new(&[]),
    CmdArgument => "CmdArgument": Args::new(&[Number, Any]),
    LoadSid => "LoadSid": Args::new(&[Text]),
    CreateFile=>"createFile":Args::new(&[Text]),LoadBinary => "LoadBinary"|"LoadFile": Args::new(&[Text]).optional(Text),
    LoadPicture => "LoadPicture": Args::new(&[Text]).optional(List),
} }

operations! { IntegerFormat {
    Decimal => "toIntString": Args::new(&[Number]).optional(Number),
    Octal=>"toOctalString":Args::new(&[Number]).optional(Number),Hex => "toHexString": Args::new(&[Number]).optional(Number),
    Binary => "toBinaryString": Args::new(&[Number]).optional(Number),
} }

operations! { MathFunction {
    Random=>"random":Args::new(&[]),
    Hypot=>"hypot":Args::new(&[Number,Number]),
    IeeeRemainder=>"IEEEremainder":Args::new(&[Number,Number]),
    Log1p=>"log1p":Args::new(&[Number]),
    Expm1=>"expm1":Args::new(&[Number]),
    Cosh=>"cosh":Args::new(&[Number]),
    Sinh=>"sinh":Args::new(&[Number]),
    Tanh=>"tanh":Args::new(&[Number]),
    Sin => "sin": Args::new(&[Number]),
    Cos => "cos": Args::new(&[Number]),
    Tan => "tan": Args::new(&[Number]),
    Asin => "asin": Args::new(&[Number]),
    Acos => "acos": Args::new(&[Number]),
    Atan => "atan": Args::new(&[Number]),
    Atan2 => "atan2": Args::new(&[Number, Number]),
    Sqrt => "sqrt": Args::new(&[Number]),
    AsmCommandSize => "asmCommandSize": Args::new(&[Number]),
    Cbrt => "cbrt": Args::new(&[Number]),
    Pow => "pow": Args::new(&[Number, Number]),
    Exp => "exp": Args::new(&[Number]),
    Log => "log": Args::new(&[Number]),
    Log10 => "log10": Args::new(&[Number]),
    Abs => "abs": Args::new(&[Number]),
    Floor => "floor": Args::new(&[Number]),
    Ceil => "ceil": Args::new(&[Number]),
    Round => "round": Args::new(&[Number]),
    Min => "min": Args::new(&[Number, Number]),
    Max => "max": Args::new(&[Number, Number]),
    ToRadians => "toRadians": Args::new(&[Number]),
    ToDegrees => "toDegrees": Args::new(&[Number]),
    Mod => "mod": Args::new(&[Number, Number]),
    Signum => "signum": Args::new(&[Number]),
} }

operations! { StructMethod {
Name=>"getStructName": Args::new(&[]),
Count=>"getNoOfFields":Args::new(&[]),
Fields=>"getFieldNames":Args::new(&[]),
Get=>"get":Args::new(&[Any]),
Set=>"set":Args::new(&[Any,Any]),
Lock=>"lock":Args::new(&[]),
} }

operations! { ListMethod {
    Add => "add": Args::new(&[]).repeating(&[Any]),
    AddAll => "addAll": Args::new(&[List]),
    Get => "get": Args::new(&[Number]),
    Set => "set": Args::new(&[Number, Any]),
    Remove => "remove": Args::new(&[Number]),
    Size => "size": Args::new(&[]),
    Contains => "contains": Args::new(&[Any]),
    Shuffle=>"shuffle":Args::new(&[]), Reverse => "reverse": Args::new(&[]),
    Sort => "sort": Args::new(&[]),
    Lock => "lock": Args::new(&[]),
} }

operations! { MapMethod {
    Put => "put": Args::new(&[Any, Any]).repeating(&[Any, Any]),
    Get => "get": Args::new(&[Any]),
    Remove => "remove": Args::new(&[Any]),
    ContainsKey => "containsKey": Args::new(&[Any]),
    Keys => "keys": Args::new(&[]),
    Size => "size": Args::new(&[]),
    Lock => "lock": Args::new(&[]),
} }

operations! { FileMethod { WriteLine=>"writeln":Args::new(&[]).optional(Text), } }
operations! { StringMethod {
    Size => "size" | "length": Args::new(&[]),
    Substring => "substring": Args::new(&[Number]).optional(Number),
    CharAt => "charAt": Args::new(&[Number]),
    ToUpperCase => "toUpperCase": Args::new(&[]),
    ToLowerCase => "toLowerCase": Args::new(&[]),
    Trim => "trim": Args::new(&[]),
    IndexOf => "indexOf": Args::new(&[Text]),
    Contains => "contains": Args::new(&[Text]),
    StartsWith => "startsWith": Args::new(&[Text]),
    EndsWith => "endsWith": Args::new(&[Text]),
    Replace => "replace": Args::new(&[Text, Text]),
    Split => "split": Args::new(&[Text]),
    AsBoolean=>"asBoolean":Args::new(&[]), AsNumber => "asNumber": Args::new(&[]).optional(Number),
} }

operations! { PictureMethod {
    Pixel => "getPixel": Args::new(&[Number, Number]),
    SinglecolorByte => "getSinglecolorByte": Args::new(&[Number, Number]),
    MulticolorByte => "getMulticolorByte": Args::new(&[Number, Number]),
} }

operations! { BinaryMethod {
    Size => "getSize": Args::new(&[]),
    Signed => "get": Args::new(&[Number]),
    Unsigned => "uget": Args::new(&[Number]),
} }

operations! { ArgumentMethod {
    Type => "getType": Args::new(&[]),
    Value => "getValue": Args::new(&[]),
} }

operations! { SidMethod {
    Data => "getData": Args::new(&[Number]),
} }

pub(super) enum Builtin {
    Geometry(Geometry),
    Construct(Constructor),
    Format(IntegerFormat),
    Math(MathFunction),
}

pub(super) fn builtin(name: &str) -> Option<(Builtin, ArgumentSpec)> {
    Constructor::resolve(name)
        .map(|(op, spec)| (Builtin::Construct(op), spec))
        .or_else(|| Geometry::resolve(name).map(|(op, s)| (Builtin::Geometry(op), s)))
        .or_else(|| IntegerFormat::resolve(name).map(|(op, spec)| (Builtin::Format(op), spec)))
        .or_else(|| MathFunction::resolve(name).map(|(op, spec)| (Builtin::Math(op), spec)))
}

pub(super) enum Method<'a> {
    Vector([f64; 3], VectorMethod),
    Matrix(Rc<std::cell::Cell<[[f64; 4]; 4]>>, MatrixMethod),
    Struct(Rc<StructData>, StructMethod),
    List(Rc<ListData>, ListMethod),
    Map(Rc<HashData>, MapMethod),
    String(crate::value::Text, StringMethod),
    File(crate::value::Text, FileMethod),
    ArgumentType(i64),
    ArgumentValue(Box<Value>),
    SidData(Rc<SidData>),
    Binary(Rc<BinaryData>, BinaryMethod),
    Section(Rc<BinaryData>, &'a str),
    Picture(Rc<PictureData>, PictureMethod),
}

impl Method<'_> {
    pub(super) fn locked_receiver(&self) -> Option<&'static str> {
        match self {
            Method::List(
                list,
                ListMethod::Add
                | ListMethod::AddAll
                | ListMethod::Set
                | ListMethod::Reverse
                | ListMethod::Remove
                | ListMethod::Shuffle
                | ListMethod::Sort,
            ) if list.is_locked() => Some("list"),
            Method::Map(map, MapMethod::Put | MapMethod::Remove) if map.is_locked() => {
                Some("hashtable")
            }
            _ => None,
        }
    }
}

pub(super) fn resolve_method(obj: Value, name: &str) -> Option<(Method<'_>, ArgumentSpec)> {
    match obj {
        Value::Vector(v) => VectorMethod::resolve(name).map(|(op, s)| (Method::Vector(v, op), s)),
        Value::Matrix(m) => MatrixMethod::resolve(name).map(|(op, s)| (Method::Matrix(m, op), s)),
        Value::StructInstance(fields) => {
            StructMethod::resolve(name).map(|(op, s)| (Method::Struct(fields, op), s))
        }
        Value::OutputFile(obj) => {
            FileMethod::resolve(name).map(|(op, s)| (Method::File(obj, op), s))
        }
        Value::List(obj) => ListMethod::resolve(name).map(|(op, s)| (Method::List(obj, op), s)),
        Value::Hashtable(obj) => MapMethod::resolve(name).map(|(op, s)| (Method::Map(obj, op), s)),
        Value::String(obj) => {
            StringMethod::resolve(name).map(|(op, s)| (Method::String(obj, op), s))
        }
        Value::Picture(obj) => {
            PictureMethod::resolve(name).map(|(op, s)| (Method::Picture(obj, op), s))
        }
        Value::CmdArg { arg_type, value } => ArgumentMethod::resolve(name).map(|(op, s)| {
            (
                match op {
                    ArgumentMethod::Type => Method::ArgumentType(arg_type),
                    ArgumentMethod::Value => Method::ArgumentValue(value),
                },
                s,
            )
        }),
        Value::Sid(obj) => {
            SidMethod::resolve(name).map(|(SidMethod::Data, s)| (Method::SidData(obj), s))
        }
        Value::Binary(obj) => match BinaryMethod::resolve(name) {
            Some((op, s)) => Some((Method::Binary(obj, op), s)),
            // Templates create section getters at assembly time.
            None if name.starts_with("get") => {
                Some((Method::Section(obj, name), Args::new(&[]).optional(Number)))
            }
            None => None,
        },
        _ => None,
    }
}

#[test]
fn registered_names_are_unique_within_each_receiver() {
    let mut names = HashSet::new();
    for &name in Constructor::NAMES
        .iter()
        .chain(Geometry::NAMES)
        .chain(IntegerFormat::NAMES)
        .chain(MathFunction::NAMES)
    {
        assert!(names.insert(name) && builtin(name).is_some(), "{name}");
    }
    for methods in [
        VectorMethod::NAMES,
        MatrixMethod::NAMES,
        StructMethod::NAMES,
        FileMethod::NAMES,
        ListMethod::NAMES,
        MapMethod::NAMES,
        StringMethod::NAMES,
        PictureMethod::NAMES,
        BinaryMethod::NAMES,
        ArgumentMethod::NAMES,
        SidMethod::NAMES,
    ] {
        names.clear();
        for &name in methods {
            assert!(names.insert(name), "{name}");
        }
    }
}

pub struct ScriptSignature {
    pub receiver: Option<&'static str>,
    pub name: &'static str,
    pub parameters: Vec<String>,
}

/// Reflect the dispatch table, including aliases, optional arguments and repeated groups.
pub fn script_signatures() -> Vec<ScriptSignature> {
    let mut result = vec![];
    macro_rules! group {
        ($receiver:expr, $kind:ident) => {
            for &name in $kind::NAMES {
                let (_, spec) = $kind::resolve(name).unwrap();
                let mut parameters: Vec<_> =
                    spec.required.iter().map(|arg| format!("{arg:?}")).collect();
                match spec.tail {
                    Tail::Optional(arg) => parameters.push(format!("[{arg:?}]")),
                    Tail::Repeat(args) => {
                        parameters.extend(args.iter().map(|a| format!("{a:?}...")))
                    }
                    Tail::None => {}
                }
                result.push(ScriptSignature {
                    receiver: $receiver,
                    name,
                    parameters,
                });
            }
        };
    }
    group!(None, Constructor);
    group!(None, Geometry);
    group!(None, MathFunction);
    group!(None, IntegerFormat);
    group!(Some("List"), ListMethod);
    group!(Some("Hashtable"), MapMethod);
    group!(Some("Vector"), VectorMethod);
    group!(Some("Matrix"), MatrixMethod);
    group!(Some("Struct"), StructMethod);
    group!(Some("String"), StringMethod);
    group!(Some("createFile"), FileMethod);
    group!(Some("LoadPicture"), PictureMethod);
    group!(Some("LoadBinary"), BinaryMethod);
    group!(Some("LoadSid"), SidMethod);
    group!(Some("CmdArgument"), ArgumentMethod);
    result
}
