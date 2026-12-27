use std::fmt;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct SourceSpan {
    pub file: Arc<str>,
    pub line: usize,
    pub col: usize,
}

impl SourceSpan {
    pub fn new(file: impl Into<Arc<str>>, line: usize, col: usize) -> Self {
        Self {
            file: file.into(),
            line,
            col,
        }
    }
}

impl fmt::Display for SourceSpan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.file.is_empty() {
            write!(f, "<input>:{}:{}", self.line, self.col)
        } else {
            write!(f, "{}:{}:{}", self.file, self.line, self.col)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticSeverity {
    Error,
    Warning,
}

/// Machine-readable categories. The display text can change independently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DiagnosticCode {
    BranchOutOfRange,
    DuplicateSymbol,
    ExpiredScope,
    FileRead,
    Arithmetic,
    AssertionFailed,
    CircularImport,
    CircularSegment,
    InvalidBinaryTemplate,
    InvalidPicture,
    InvalidSid,
    MissingParameter,
    PluginExecution,
    PluginLoad,
    UnknownEncoding,
    UnknownInstruction,
    UserError,
    General,
    ImportRange,
    IndexOutOfBounds,
    InvalidAddress,
    InvalidAddressingMode,
    InvalidAlignment,
    InvalidDisk,
    InvalidArgumentCount,
    InvalidAssignment,
    InvalidFillCount,
    InvalidNumber,
    InvalidPseudoPc,
    LockedCollection,
    MissingBounds,
    NonConvergent,
    PointerTruncated,
    ResourceLimit,
    SegmentBounds,
    SegmentLocked,
    SegmentOverlap,
    Syntax,
    TypeMismatch,
    UnknownFileType,
    UnknownFunction,
    UnknownMacro,
    UnknownMember,
    UnknownMethod,
    UnknownParameter,
    UnknownSegment,
    UnknownSymbol,
}

impl DiagnosticCode {
    /// Stable names shared with the WASM host and compatibility fixtures.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BranchOutOfRange => "BranchOutOfRange",
            Self::DuplicateSymbol => "DuplicateSymbol",
            Self::ExpiredScope => "ExpiredScope",
            Self::FileRead => "FileRead",
            Self::Arithmetic => "Arithmetic",
            Self::AssertionFailed => "AssertionFailed",
            Self::CircularImport => "CircularImport",
            Self::CircularSegment => "CircularSegment",
            Self::InvalidBinaryTemplate => "InvalidBinaryTemplate",
            Self::InvalidPicture => "InvalidPicture",
            Self::InvalidSid => "InvalidSid",
            Self::MissingParameter => "MissingParameter",
            Self::PluginExecution => "PluginExecution",
            Self::PluginLoad => "PluginLoad",
            Self::UnknownEncoding => "UnknownEncoding",
            Self::UnknownInstruction => "UnknownInstruction",
            Self::UserError => "UserError",
            Self::General => "General",
            Self::ImportRange => "ImportRange",
            Self::IndexOutOfBounds => "IndexOutOfBounds",
            Self::InvalidAddress => "InvalidAddress",
            Self::InvalidAddressingMode => "InvalidAddressingMode",
            Self::InvalidAlignment => "InvalidAlignment",
            Self::InvalidDisk => "InvalidDisk",
            Self::InvalidArgumentCount => "InvalidArgumentCount",
            Self::InvalidAssignment => "InvalidAssignment",
            Self::InvalidFillCount => "InvalidFillCount",
            Self::InvalidNumber => "InvalidNumber",
            Self::InvalidPseudoPc => "InvalidPseudoPc",
            Self::LockedCollection => "LockedCollection",
            Self::MissingBounds => "MissingBounds",
            Self::NonConvergent => "NonConvergent",
            Self::PointerTruncated => "PointerTruncated",
            Self::ResourceLimit => "ResourceLimit",
            Self::SegmentBounds => "SegmentBounds",
            Self::SegmentLocked => "SegmentLocked",
            Self::SegmentOverlap => "SegmentOverlap",
            Self::Syntax => "Syntax",
            Self::TypeMismatch => "TypeMismatch",
            Self::UnknownFileType => "UnknownFileType",
            Self::UnknownFunction => "UnknownFunction",
            Self::UnknownMacro => "UnknownMacro",
            Self::UnknownMember => "UnknownMember",
            Self::UnknownMethod => "UnknownMethod",
            Self::UnknownParameter => "UnknownParameter",
            Self::UnknownSegment => "UnknownSegment",
            Self::UnknownSymbol => "UnknownSymbol",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: DiagnosticCode,
    pub severity: DiagnosticSeverity,
    pub message: String,
    pub span: SourceSpan,
}

impl Diagnostic {
    pub fn with_code(mut self, code: DiagnosticCode) -> Self {
        self.code = code;
        self
    }

    pub(crate) fn syntax_error(message: impl Into<String>, span: SourceSpan) -> Self {
        Self::error(message, span).with_code(DiagnosticCode::Syntax)
    }

    pub fn error(message: impl Into<String>, span: SourceSpan) -> Self {
        Self {
            code: DiagnosticCode::General,
            severity: DiagnosticSeverity::Error,
            message: message.into(),
            span,
        }
    }

    pub fn warning(message: impl Into<String>, span: SourceSpan) -> Self {
        Self {
            code: DiagnosticCode::General,
            severity: DiagnosticSeverity::Warning,
            message: message.into(),
            span,
        }
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prefix = match self.severity {
            DiagnosticSeverity::Error => "Error",
            DiagnosticSeverity::Warning => "Warning",
        };
        write!(f, "{} ({}): {}", prefix, self.span, self.message)
    }
}
