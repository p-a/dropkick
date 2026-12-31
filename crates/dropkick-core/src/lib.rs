pub mod assembler;
pub mod ast;
pub mod autoinclude;
pub mod binary;
pub mod cpu;
pub mod encoding;
pub mod lexer;
pub mod limits;
pub mod name;
pub mod output;
pub mod parser;
pub mod picture;
pub mod plugin;
pub mod preproc;
pub mod sid;
pub mod span;
pub mod value;
pub mod vfs;

pub use assembler::{
    assemble, assemble_with_plugins, AssembleOptions, AssembleResult, SegmentOutput,
};
pub use output::{LineCall, LineEntry};
pub use plugin::{
    encode_args_payload, CallbackPluginHost, ModifierArg, ModifierInput, NoopPluginHost,
    PluginHost, PluginSpec,
};
pub use span::{Diagnostic, DiagnosticCode, DiagnosticSeverity, SourceSpan};
pub use vfs::{FileProvider, MemoryFileProvider};
