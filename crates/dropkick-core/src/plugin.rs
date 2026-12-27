use std::collections::HashMap;

use crate::output::{build_bin, MemoryBlock};
use crate::value::Value;
use crate::vfs::FileProvider;

/// Arguments passed to a `.modify Name(arg1, arg2, ...)` invocation.
#[derive(Debug, Clone, PartialEq)]
pub enum ModifierArg {
    Number(f64),
    String(String),
    Bool(bool),
}

impl ModifierArg {
    pub fn from_value(v: &Value) -> Self {
        match v {
            Value::Number(n) => Self::Number(*n),
            Value::Bool(b) => Self::Bool(*b),
            Value::Forward(inner) => Self::from_value(inner),
            other => Self::String(other.to_script_string()),
        }
    }

    pub fn to_arg_string(&self) -> String {
        match self {
            Self::Number(n) => {
                if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
                    format!("{}", *n as i64)
                } else {
                    format!("{n}")
                }
            }
            Self::String(s) => s.clone(),
            Self::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        }
    }
}

/// Payload handed to a modifier plugin (e.g. a cruncher or encoder).
#[derive(Debug)]
pub struct ModifierInput<'a> {
    pub name: &'a str,
    pub start_addr: u32,
    /// Flattened contiguous bytes of the `.modify { ... }` block.
    pub bytes: &'a [u8],
    /// Individual captured memory blocks (for plugins that inspect segments/addresses).
    pub blocks: &'a [MemoryBlock],
    pub args: &'a [ModifierArg],
}

/// A `.plugin` declaration encountered in assembly source.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PluginSpec {
    /// Load a WebAssembly plugin module (`.wasm`) implementing the Dropkick WASM Plugin ABI.
    Wasm { name: Option<String>, path: String },
    /// Register an external CLI process modifier (native hosts only).
    Exec { name: String, command: String },
}

/// Host-provided plugin execution boundary.
/// Native CLI plugs in external process + `wasmi` WASM plugins;
/// `dropkick-wasm` plugs in JS / browser-WASM callbacks.
pub trait PluginHost {
    fn register_plugin(
        &mut self,
        _spec: &PluginSpec,
        _vfs: &dyn FileProvider,
    ) -> Result<(), String> {
        Err("Dynamic .plugin declarations are not supported by this host".into())
    }

    fn run_modifier(&self, input: &ModifierInput<'_>) -> Result<Vec<u8>, String>;
}

/// Default plugin host when no plugins are configured.
#[derive(Debug, Default)]
pub struct NoopPluginHost;

impl PluginHost for NoopPluginHost {
    fn run_modifier(&self, input: &ModifierInput<'_>) -> Result<Vec<u8>, String> {
        Err(format!("Unknown modifier plugin '{}'", input.name))
    }
}

/// In-memory Rust callback plugin host (useful for Rust embeddings and unit tests).
pub type ModifierFn = Box<dyn Fn(&ModifierInput<'_>) -> Result<Vec<u8>, String>>;

#[derive(Default)]
pub struct CallbackPluginHost {
    modifiers: HashMap<String, ModifierFn>,
}

impl CallbackPluginHost {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register<F>(&mut self, name: impl Into<String>, f: F)
    where
        F: Fn(&ModifierInput<'_>) -> Result<Vec<u8>, String> + 'static,
    {
        self.modifiers.insert(name.into(), Box::new(f));
    }
}

impl PluginHost for CallbackPluginHost {
    fn run_modifier(&self, input: &ModifierInput<'_>) -> Result<Vec<u8>, String> {
        if let Some(f) = self.modifiers.get(input.name) {
            f(input)
        } else {
            Err(format!("Unknown modifier plugin '{}'", input.name))
        }
    }
}

/// Helper: flatten captured memory blocks into `(start_addr, bytes)`.
pub fn flatten_captured_blocks(blocks: &[MemoryBlock], fallback_pc: u32) -> (u32, Vec<u8>) {
    let real_start = blocks
        .iter()
        .filter(|b| b.has_data())
        .map(|b| b.start)
        .min()
        .unwrap_or(fallback_pc);
    (real_start, build_bin(blocks))
}

/// Encode modifier args into a simple `\n`-delimited UTF-8 payload for the WASM/JS plugin ABI.
pub fn encode_args_payload(args: &[ModifierArg]) -> Vec<u8> {
    args.iter()
        .map(|a| a.to_arg_string())
        .collect::<Vec<_>>()
        .join("\n")
        .into_bytes()
}

/// ABI v1 cannot distinguish a single empty argument from no arguments, or
/// a newline in a value from the separator between two arguments.
pub fn checked_args_payload(args: &[ModifierArg]) -> Result<Vec<u8>, String> {
    let bytes = encode_args_payload(args);
    let count = if bytes.is_empty() {
        0
    } else {
        1 + bytes.iter().filter(|&&b| b == b'\n').count()
    };
    if count != args.len() {
        return Err(
            "WASM plugin ABI v1 cannot encode a single empty argument or embedded newline".into(),
        );
    }
    Ok(bytes)
}

#[test]
fn legacy_modifier_arguments_must_round_trip() {
    let arg = |s: &str| ModifierArg::String(s.into());
    assert_eq!(checked_args_payload(&[]).unwrap(), b"");
    assert_eq!(
        checked_args_payload(&[arg("a"), arg("b")]).unwrap(),
        b"a\nb"
    );
    assert!(checked_args_payload(&[arg("")]).is_err());
    assert!(checked_args_payload(&[arg("a\nb")]).is_err());
}
