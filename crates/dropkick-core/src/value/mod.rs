//! Runtime values and conversions shared by the evaluator and host interfaces.
mod comparison;
mod containers;
mod formatting;
mod java_map;
mod memory;

pub(crate) use comparison::Change;
pub use containers::{ContainerTracker, HashData, ListData, StructData, StructLayout};
pub use java_map::JavaMap;
pub(crate) use memory::Footprint;
pub use memory::{live_value_bytes, Text};

use crate::binary::BinaryData;
use crate::picture::PictureData;
use crate::sid::SidData;
use std::rc::Rc;

/// Runtime value in Dropkick's expression & scripting engine.
#[derive(Debug, Clone)]
pub enum Value {
    Number(f64),
    Vector([f64; 3]),
    Matrix(Rc<std::cell::Cell<[[f64; 4]; 4]>>),
    Character {
        unit: u16,
        code: u8,
    },
    Bool(bool),
    String(Text),
    List(Rc<ListData>),
    Hashtable(Rc<HashData>),
    CmdArg {
        arg_type: i64,
        value: Box<Value>,
    },
    Sid(Rc<SidData>),
    Binary(Rc<BinaryData>),
    OutputFile(Text),
    Picture(Rc<PictureData>),
    /// Index of a scope and its serial number: the index is reused once a scope is gone.
    ScopeRef(usize, u64),
    StructInstance(Rc<StructData>),
    /// Container element that depends on a forward reference. Only stored inside
    /// lists, hashtables and structs; reading the element unwraps it.
    Forward(Box<Value>),
    Null,
    /// Sentinel during early passes when an expression depends on a forward label.
    Unresolved,
}

// Lists store values directly, so this size decides how many fit in memory
const _: () = assert!(std::mem::size_of::<Value>() <= 32);

/// Shared depth bound for printing and script equality.
const MAX_WALK_DEPTH: usize = 16;

impl Value {
    /// Drop this value, but keep the memory of a text for the next one.
    pub(crate) fn recycle(self) {
        if let Self::String(text) = self {
            text.recycle();
        }
    }

    pub fn character(unit: u16, encoding: crate::encoding::TextEncoding) -> Self {
        Self::Character {
            unit,
            code: encoding.encode_unit(unit),
        }
    }
    pub fn text(s: impl Into<String>) -> Self {
        Self::String(Text::from(s.into()))
    }

    /// How many `CmdArgument` values are nested in this one.
    pub fn cmd_arg_depth(&self) -> usize {
        std::iter::successors(Some(self), |v| match v {
            Self::CmdArg { value, .. } | Self::Forward(value) => Some(value),
            _ => None,
        })
        .count()
    }

    pub fn int(v: i64) -> Self {
        Self::Number(v as f64)
    }

    pub fn is_unresolved(&self) -> bool {
        matches!(self, Self::Unresolved)
    }

    pub fn is_container(&self) -> bool {
        matches!(
            self,
            Self::List(_) | Self::Hashtable(_) | Self::StructInstance(_)
        )
    }

    fn may_hold_container(&self) -> bool {
        self.is_container() || matches!(self, Self::CmdArg { .. } | Self::Forward(_))
    }

    /// Numeric value. Booleans are not numbers, as in KickAssembler; otherwise
    /// `6 & 3 == 2` (which parses as `6 & (3 == 2)`) would silently evaluate to 0.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Character { code, .. } => Some(f64::from(*code)),
            Self::Number(n) => Some(*n),
            Self::Forward(v) => v.as_f64(),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        self.as_f64().map(|n| n as i64)
    }

    pub fn is_truthy(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            Self::Character { code, .. } => Some(*code != 0),
            Self::Number(n) => Some(*n != 0.0),
            Self::String(s) => Some(!s.is_empty()),
            Self::Null => Some(false),
            Self::Unresolved => None,
            Self::Forward(v) => v.is_truthy(),
            _ => Some(true),
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Character { .. } => "character",
            Self::Matrix(_) => "matrix",
            Self::Vector(_) => "vector",
            Self::Number(_) => "number",
            Self::Bool(_) => "boolean",
            Self::String(_) => "string",
            Self::List(_) => "list",
            Self::Hashtable(_) => "hashtable",
            Self::CmdArg { .. } => "command argument",
            Self::Sid(_) => "SID file",
            Self::OutputFile(_) => "output file",
            Self::Binary(_) => "binary file",
            Self::Picture(_) => "picture",
            Self::ScopeRef(..) => "scope",
            Self::StructInstance(_) => "struct",
            Self::Forward(v) => v.type_name(),
            Self::Null => "null",
            Self::Unresolved => "unresolved",
        }
    }
}
