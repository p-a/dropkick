//! The last checking pass doubles as the final pass when nothing changed. A build with a listing
//! always runs a separate final pass, so it must give the same result.

use dropkick_core::assembler::{assemble_with_listing, Listing};
use dropkick_core::{
    assemble, assemble_with_plugins, AssembleOptions, AssembleResult, FileProvider,
    MemoryFileProvider, ModifierInput, NoopPluginHost, PluginHost, PluginSpec,
};

/// Assemble in both ways, compare everything and return the result.
fn same(source: &str) -> AssembleResult {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text("main.asm", source);
    vfs.add_bytes("bin.dat", vec![1, 2, 3, 4, 5, 6]);
    let options = Default::default();
    let result = assemble("main.asm", &vfs, &options);
    let separate = assemble_with_listing(
        "main.asm",
        &vfs,
        &mut NoopPluginHost,
        &options,
        Some(&mut Listing::new()),
    );
    assert_eq!(format!("{result:#?}"), format!("{separate:#?}"), "{source}");
    result
}

fn messages(source: &str) -> Vec<String> {
    same(source)
        .diagnostics
        .iter()
        .map(|d| d.message.clone())
        .collect()
}

#[test]
fn recorded_programs_give_the_same_result() {
    let corpus = include_str!("compat_cases.txt").split("\n=== ").skip(2);
    let generated = include_str!("generated_cases.txt").split("\n=== ").skip(1);
    let count = corpus
        .chain(generated)
        .map(|case| {
            let source: Vec<&str> = case
                .lines()
                .skip(1)
                .filter(|line| !line.starts_with("--> "))
                .collect();
            same(&source.join("\n"));
        })
        .count();
    assert!(count > 900);
}

#[test]
fn output_that_only_a_final_pass_records() {
    let result = same(
        r#"
        *=$1000 "Main"
        .macro put(v) { lda #v
            sta later }
        .for (var i=0; i<3; i++) { put(i) }
        .print "later " + later
        .assert "size", later - $1000, 17
        .asserterror "stops", { .error "expected" }
        ldy zero
        .zp { .label zero = $180 }
        later: rts"#,
    );
    assert_eq!(result.logs, ["later 4113"], "{:?}", result.diagnostics);
    assert_eq!(result.line_calls.len(), 3);
    assert!(!result.lines.is_empty());
}

#[test]
fn a_failed_trial_leaves_nothing_behind() {
    // Printed in a trial, a changed pass and the final pass, but reported once
    let source = ".print \"a \" + a\n.label a = b\n.label b = c\n.label c = 7";
    assert_eq!(same(source).logs, ["a 7"]);
    assert_eq!(
        messages("end: .print 1\n.error \"stop\"\n.byte missing"),
        ["stop"]
    );
    assert_eq!(same("end: .print 1\n.error \"stop\"").logs, ["1"]);
    assert_eq!(
        messages("end: .assert \"x\", 1, 2\n.byte missing"),
        [
            "Assert failed (x): got 1, expected 2",
            "Unknown symbol 'missing'"
        ]
    );
    // A trial must not stop where the final pass would: later labels would be missing
    assert_eq!(
        messages(".errorif later > 0, \"late\"\nlater: nop\n.byte 1"),
        ["late"]
    );
}

#[test]
fn names_left_from_the_previous_pass_are_not_used() {
    // The macro is unknown in the first pass. Blocks are numbered, so in the second pass the
    // loop reuses the scope that belonged to the block with the label.
    let found = messages(
        r#"
        M()
        .fill 3, i + (e == 1 ? 1 : 0)
        .asserterror "x", { e: nop
            .error "y" }
        .macro M() { nop }"#,
    );
    assert_eq!(found, ["Unknown symbol 'e'"]);
    // Only the first pass sees the outer x and defines c
    let found = messages(
        r#"
        .const x = 1
        {
            .if (x == 1) { .label @c = 5 }
            .const x = 2
            .print c
        }"#,
    );
    assert_eq!(found, ["Unknown symbol 'c'"]);
    // One more iteration of an optimized loop also moves the numbers of the blocks after it
    let result = same(
        r#"
        .const foo = false
        .var n = 16
        here:
        .if (later) .eval n = 17
        .for (var i=0; i<n; i++) .eval i += 0
        { .print foo ? 1 : 0 }
        { .namespace foo {} }
        later: nop"#,
    );
    assert_eq!(result.logs, ["0"]);
}

#[test]
fn a_duplicate_struct_is_seen_by_the_next_pass() {
    // The second definition is an error, but it replaces the first
    let result = same(
        r#"
        .var stop = true
        here:
        .if (later) .eval stop = false
        .asserterror "duplicate", {
            .print S().getFieldNames()
            .struct S {x}
            .errorif stop, "early"
            .struct S {y}
        }
        later: nop"#,
    );
    assert_eq!(result.logs, ["[y]"]);
}

#[test]
fn an_expected_error_can_change_the_next_pass() {
    // The duplicate macro keeps its scope, which moves the numbers of the scopes after it
    let result = same(
        r#"
        .function f() {
            .namespace foo {}
            .return ""+foo
        }
        .print f()
        .text f()
        .macro M() {}
        .asserterror "x", {
            .errorif PI>2, "early"
            .macro @M() {}
        }
        .const PI=1"#,
    );
    assert_eq!(result.logs, ["<scope:3>"]);
    // Only a trial compares two lists that are both too deep
    let found = messages(
        r#"
        .asserterror "test", {
            .var t=List()
            .for (var i=0; i<70; i++) .eval t=List().add(t)
            .label a=CmdArgument(1,t)
            .eval t.set(0,later)
        }
        later: nop"#,
    );
    assert!(
        found[0].starts_with("AssertError failed (test)"),
        "{found:?}"
    );
}

#[test]
fn a_plugin_registered_in_a_trial_is_used_by_the_next_pass() {
    #[derive(Default)]
    struct Host(bool);
    impl PluginHost for Host {
        fn register_plugin(&mut self, _: &PluginSpec, _: &dyn FileProvider) -> Result<(), String> {
            self.0 = true;
            Ok(())
        }
        fn run_modifier(&self, input: &ModifierInput<'_>) -> Result<Vec<u8>, String> {
            self.0
                .then(|| input.bytes.to_vec())
                .ok_or("not registered".into())
        }
    }
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text(
        "main.asm",
        ".asserterror \"missing\", { .modify P() { .byte 1 } }\n.plugin exec P command\n.const command = \"cat\"",
    );
    let result = assemble_with_plugins("main.asm", &vfs, &mut Host::default(), &Default::default());
    let error = result
        .first_error()
        .expect("the final pass runs the plugin");
    assert!(error.message.starts_with("AssertError failed (missing)"));
}

#[test]
fn equal_values_of_the_previous_pass_can_still_differ() {
    // Read before its definition, the list is still the one of the previous pass
    let changed = r#"
        .var t = List()
        .eval t.addAll(l.add(1))
        .const l = t
        .print l.size()"#;
    assert_eq!(same(changed).logs, ["2"]);
    let order = r#"
        .print h.keys()
        .var t = Hashtable()
        here:
        .if (later) .eval t.put("q",2)
        .eval t.put("a",1,"q",2)
        .const h = t
        later:"#;
    assert_eq!(same(order).logs, ["[q,a]"]);
    let sign = r#"
        .var n = 0
        here:
        .if (later) .eval n = -0
        .print 1/x
        .const x = n
        later: nop"#;
    assert_eq!(same(sign).logs, ["-Infinity"]);
}

#[test]
fn values_changed_after_they_are_compared_get_a_final_pass() {
    [
        ".const m = Matrix()\n.eval m.set(0,0,later-here)",
        ".const a = CmdArgument(1,List())\n.eval a.getValue().add(later)",
    ]
    .iter()
    .for_each(|source| {
        same(&format!("here:\n{source}\nlater: nop"));
    });
}

#[test]
fn copies_of_line_tables_count_only_if_the_trial_is_kept() {
    // The second pass embeds the segment many times, the third not at all
    let result = same(
        r#"
        .var n = 1
        .if (later) .eval n = 0
        .if (flag) {
            .segment A [start=$1000]
            .for (var i=0; i<10000; i++) .byte 1
            .segment Default
            .for (var j=0; j<1600; j++) .segmentout [segments="A"]
        }
        .label flag = n
        later: nop"#,
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
}

#[test]
fn an_expected_error_that_still_changes_gets_a_final_pass() {
    // In the first pass the block starts at the wrong address, and nothing else shows that
    let found = messages(
        r#"
        *=$1000
        .fill later - later + 5, 0
        .asserterror "x", {
            .if (e == $1000) { .error "only with the address of the first pass" }
            e: nop
        }
        .label later = 5"#,
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("AssertError failed (x)"), "{found:?}");
}

#[test]
fn programs_that_do_not_settle_report_the_same() {
    let found = messages("*=$1000\n.if (end < $1010) { .fill 32, 1 }\nend: rts");
    assert!(found[0].contains("did not settle"), "{found:?}");
}

#[test]
fn a_resource_limit_reports_only_itself() {
    // The label is unknown in the first pass, so only a trial can reach the limit
    let found = messages(
        r#"
        .print "before"
        ldy zero
        .zp { .label zero = $180 }
        .asserterror "x", {
            .if (end > 0) {
                .var t = "a"
                .for (var i=0; i<20; i++) .eval t += t
                .for (var i=0; i<65; i++) { *=$1000
                    .text t }
            }
        }
        end:"#,
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("emits more than"), "{found:?}");
}

#[test]
fn printed_lines_count_towards_the_memory_limit() {
    // 8 MiB per line. The program itself always fits.
    let source = |lines: usize| {
        format!(
            "end:\n.var t = \"a\"\n.for (var i=0; i<23; i++) .eval t += t\n.for (var i=0; i<{lines}; i++) .print t"
        )
    };
    let short = assemble_lines(&source(3));
    assert_eq!(short.logs.len(), 3);
    let long = assemble_lines(&source(64));
    assert!(long.diagnostics[0].message.contains("MiB of memory"));
}

/// Like `same`, without writing out hundreds of megabytes for the comparison.
fn assemble_lines(source: &str) -> AssembleResult {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text("main.asm", source);
    let options = Default::default();
    let result = assemble("main.asm", &vfs, &options);
    let mut listing = Listing::new();
    let separate = assemble_with_listing(
        "main.asm",
        &vfs,
        &mut NoopPluginHost,
        &options,
        Some(&mut listing),
    );
    assert_eq!(result.logs.len(), separate.logs.len());
    assert_eq!(result.diagnostics, separate.diagnostics);
    result
}

/// The struct definition that is reported as a duplicate replaces the layout all the same.
#[test]
fn a_struct_defined_twice_settles() {
    let result = same(
        r#"
        *=$1000
        .var n=1
        .asserterror "duplicate", {
         .if (S().getFieldNames().size()>1) .eval n=S().getFieldNames().size()
         .struct S {x}
         .errorif PI>2, "early"
         .struct S {x,y}
         .errorif n<2, "again"
         .struct S {x,y,z}
        }
        .const PI=1
        .const m=Matrix().set(0,0,min(2,n))
        .eval m.set(0,0,2)
        .byte n
        "#,
    );
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_eq!(result.bin_bytes(), [3]);
}

/// The matrix is the same at its definition, but is then filled with another number.
#[test]
fn a_matrix_that_agrees_at_its_definition_needs_no_extra_pass() {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text(
        "main.asm",
        ".var values=List()\n.break values.add(7)\n\
         .const m=Matrix().set(0,0,values.size())\n.eval m.set(0,0,k)\n.label k=1\n\
         .printnow \"pass\"\n.assert \"ok\", 1, 1\n.byte values.get(0)",
    );
    let options = AssembleOptions {
        strict_kickass: true,
        ..Default::default()
    };
    let result = assemble("main.asm", &vfs, &options);
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    let count = |text| result.logs.iter().filter(|log| log.contains(text)).count();
    assert_eq!(count("pass"), 2);
    assert_eq!(count("Made 1 asserts"), 1, "{:?}", result.logs);
}
