//! Shared by native and WebAssembly consumers. Initialized once per process or instance.
pub use dropkick_core::parser::DIRECTIVES;
use dropkick_core::{
    assembler::{script_signatures, ScriptSignature},
    cpu::Cpu,
};
use std::sync::OnceLock;

pub fn signatures() -> &'static [ScriptSignature] {
    static ALL: OnceLock<Vec<ScriptSignature>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut all = script_signatures();
        for name in ["BasicUpstart", "BasicUpstart2"] {
            all.push(ScriptSignature {
                name,
                receiver: None,
                parameters: vec!["address".into()],
            });
        }
        all
    })
}
pub fn instructions(cpu: Cpu) -> &'static [String] {
    static ALL: OnceLock<Vec<(Cpu, Vec<String>)>> = OnceLock::new();
    &ALL.get_or_init(|| {
        Cpu::NAMES
            .iter()
            .map(|&(_, c)| (c, c.mnemonics()))
            .collect()
    })
    .iter()
    .find(|(c, _)| *c == cpu)
    .unwrap()
    .1
}

#[test]
fn metadata_tracks_the_assembler() {
    assert!(DIRECTIVES.contains(&"segmentout"));
    assert!(signatures()
        .iter()
        .any(|s| s.name == "LoadFile" && s.parameters == ["Text", "[Text]"]));
    assert!(instructions(Cpu::Mega).iter().any(|m| m == "ldq"));
    assert!(!instructions(Cpu::Legal6502).iter().any(|m| m == "lax"));
    assert_eq!(Cpu::Cmos65c02.forms("bbr3")[0].1, 0x3f);
}
