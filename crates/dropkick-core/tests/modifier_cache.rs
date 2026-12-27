use dropkick_core::{assemble_with_plugins, CallbackPluginHost, MemoryFileProvider, ModifierArg};
use std::{cell::RefCell, rc::Rc};

#[test]
fn modifier_cache_preserves_argument_types_and_reuses_identical_inputs() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let count = calls.clone();
    let mut host = CallbackPluginHost::new();
    host.register("Kind", move |input| {
        count.borrow_mut().push(match input.args[0] {
            ModifierArg::Number(_) => 1,
            ModifierArg::String(_) => 2,
            ModifierArg::Bool(_) => 3,
        });
        // Leave the outer PC fixed so only argument types distinguish the keys.
        Ok(Vec::new())
    });
    let mut files = MemoryFileProvider::new();
    files.add_text(
        "main.asm",
        r#"*=$1000
.for (var i=0; i<2; i++) {
    .var items=List().add(1,"1",true,"true")
    .for (var j=0; j<4; j++) {
        .modify Kind(items.get(j)) {
            *=$2000
            .byte 42
        }
    }
}"#,
    );
    let result = assemble_with_plugins("main.asm", &files, &mut host, &Default::default());
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_eq!(*calls.borrow(), [1, 2, 3, 2]);
}

#[test]
fn identical_flattened_bytes_can_have_different_block_boundaries() {
    let mut host = CallbackPluginHost::new();
    host.register("Count", |input| {
        Ok(vec![
            input.blocks.iter().filter(|b| b.has_data()).count() as u8
        ])
    });
    let mut files = MemoryFileProvider::new();
    files.add_text(
        "main.asm",
        r#"*=$1000
.for (var i=0; i<2; i++) {
    .modify Count() {
        *=$2000
        .byte 1
        .if (i==1) { *=$2001 }
        .byte 2
    }
}"#,
    );
    let result = assemble_with_plugins("main.asm", &files, &mut host, &Default::default());
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_eq!(result.bin_bytes(), [1, 2]);
}

#[test]
fn segment_and_file_modifiers_compose_in_output_order() {
    let mut host = CallbackPluginHost::new();
    host.register("Append", |input| {
        let mut data = input.bytes.to_vec();
        data.extend(
            input
                .args
                .iter()
                .map(|arg| arg.to_arg_string().parse::<u8>().unwrap()),
        );
        Ok(data)
    });
    let mut files = MemoryFileProvider::new();
    files.add_text(
        "main.asm",
        r#".segment Code [start=$1000,modify="Append",marg2=3,marg1=2]
.byte 1
.file [name="x.bin",type="bin",segments="Code",modify="Append",_end=4]"#,
    );
    let result = assemble_with_plugins("main.asm", &files, &mut host, &Default::default());
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_eq!(result.extra_files[0].1, [1, 2, 3, 4]);
}

#[test]
fn file_modifier_matches_525_and_stops_at_import_boundary() {
    // Verified with a Java IModifier that returns a block and argument count.
    for strict_kickass in [true, false] {
        let mut host = CallbackPluginHost::new();
        host.register("Stamp", |input| {
            assert_eq!(input.bytes, &[5, 0, 0, 0, 6]);
            Ok(vec![
                1,
                2,
                input.blocks.iter().filter(|b| b.has_data()).count() as u8,
                input
                    .args
                    .first()
                    .map_or(0, |v| v.to_arg_string().parse().unwrap()),
            ])
        });
        let mut files = MemoryFileProvider::new();
        files.add_text("main.asm", "*=$1000\n#import \"part.asm\"\n.byte 9");
        files.add_text(
            "part.asm",
            ".filemodify Stamp(7)\n*=$1000\n.byte 5\n*=$1004\n.byte 6",
        );
        let result = assemble_with_plugins(
            "main.asm",
            &files,
            &mut host,
            &dropkick_core::AssembleOptions {
                strict_kickass,
                ..Default::default()
            },
        );
        assert!(!result.has_errors(), "{:?}", result.diagnostics);
        assert_eq!(
            result.prg_bytes(),
            [0, 16, 1, 2, 2, if strict_kickass { 0 } else { 7 }, 9]
        );
    }
}
