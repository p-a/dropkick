//! Resource limits, convergence, and rules that differ from KickAssembler on purpose.

use dropkick_core::{assemble, AssembleOptions, AssembleResult, MemoryFileProvider};

fn run(source: &str) -> AssembleResult {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text("main.asm", source);
    if source.contains("large.bin") {
        vfs.add_bytes("large.bin", vec![0; 4 * 1024 * 1024]);
    }
    assemble("main.asm", &vfs, &AssembleOptions::default())
}

/// The assembled bytes without the load address.
fn code(source: &str) -> Vec<u8> {
    let result = run(source);
    assert!(!result.has_errors(), "{source}\n{:?}", result.diagnostics);
    result.bin_bytes()
}

fn fails(source: &str, message: &str) {
    let result = run(source);
    let shown: String = source.chars().take(200).collect();
    let error = result
        .first_error()
        .unwrap_or_else(|| panic!("no error in\n{shown}"));
    assert!(error.to_string().contains(message), "{shown}\n{error}");
}

#[test]
fn deep_sources_are_rejected_without_a_stack_overflow() {
    let n = 200_000;
    fails(&format!(".byte {}1", "~".repeat(n)), "nested too deeply");
    fails(&format!(".byte {}1", "- ".repeat(n)), "nested too deeply");
    fails(&format!(".byte {}1", "< ".repeat(n)), "nested too deeply");
    fails(
        &format!(".byte {}1{}", "(".repeat(n), ")".repeat(n)),
        "nested too deeply",
    );
    fails(&format!(".byte {}1", "1+".repeat(n)), "too many operators");
    fails(&format!(".byte a{}", ".b".repeat(n)), "too many operators");
    fails(&format!(".byte {}1", "1?1:".repeat(n)), "nested too deeply");
    fails(&format!(".eval {}1", "a=".repeat(n)), "nested too deeply");
    fails(
        &format!("{}{}", "{".repeat(n), "}".repeat(n)),
        "nested too deeply",
    );
    fails(
        &format!(".if (false) {{}}{}", " else .if (false) {}".repeat(n / 10)),
        "nested too deeply",
    );
    fails(
        &format!("#if {}A\n#endif", "(".repeat(n)),
        "nested too deeply",
    );
    assert!(!run(&format!("#if {}A\n#endif", "!".repeat(n))).has_errors());
}

#[test]
fn reasonable_nesting_works() {
    let n = 200;
    assert_eq!(
        code(&format!(".byte {}1{}", "(".repeat(n), ")".repeat(n))),
        [1]
    );
    assert_eq!(
        code(&format!("{}nop{}", "{".repeat(n), "}".repeat(n))),
        [0xea]
    );
    assert_eq!(
        code(&format!(".byte {}1", "1+".repeat(900))),
        [(901 % 256) as u8]
    );
    let chain = " else .if (false) {}".repeat(n);
    assert_eq!(
        code(&format!(".if (false) {{}}{chain} else {{ rts }}")),
        [0x60]
    );
}

#[test]
fn runaway_recursion_stops() {
    fails(".macro m() { m() }\nm()", "recursion depth");
    fails(".pseudocommand p { p }\n p", "recursion depth");
    fails(
        ".function f(x) { .return 1+(2*(3+f(x+1))) }\n.byte f(1)",
        "recursion depth",
    );
    // Two calls each time: must not take 2^256 steps
    fails(
        ".function f(x) { .return f(x+1)+f(x+2) }\n.byte f(1)",
        "recursion depth",
    );
}

#[test]
fn memory_and_time_are_limited() {
    fails(
        ".var s=\"x\"\n.for (var i=0;i<60;i++) .eval s=s+s",
        "String is longer",
    );
    fails(
        ".var l=List().add(1)\n.for (var i=0;i<60;i++) .eval l.addAll(l)",
        "List size exceeded",
    );
    fails(
        ".var l=List()\n.var s=\"0123456789abcdef\"\n.for (var i=0;i<14;i++) .eval s=s+s\n\
         .for (var i=0;i<1000000;i++) .eval l.add(s+i)",
        "MiB of memory",
    );
    fails(".while (true) {}", "iterations");
    fails(
        ".for (var i=0;i<100;i++) .import binary \"large.bin\"",
        "emits more than 64 MiB",
    );
    fails("*=$1000000\nnop", "PC address");
}

#[test]
fn containers_may_contain_themselves() {
    let before = dropkick_core::value::live_value_bytes();
    let source = "
        .var s = \"0123456789abcdef\"
        .for (var i=0; i<12; i++) .eval s = s + s
        .var l = List()
        .eval l.add(l, s)
        .var h = Hashtable()
        .eval h.put(\"self\", h, \"list\", l, \"text\", s)
        .print l
        .print h
        .eval l.sort()
        .byte l.size(), h.size()
        .for (var i=0; i<100000; i++) .eval l = List().add(l)";
    assert_eq!(code(source), [2, 3]);
    // Cyclic containers must be reclaimed once assembly finishes (no WASM / watch leak)
    assert_eq!(dropkick_core::value::live_value_bytes(), before);
}

/// A struct is only watched for cycles once one of its fields holds another container.
#[test]
fn structs_may_contain_themselves() {
    let before = dropkick_core::value::live_value_bytes();
    let source = "
        .struct P {a,b}
        .var p = P(1,2)
        .eval p.a = p
        .var q = P()
        .eval q.set(\"b\", List().add(q, later))
        .var r = P(List(), 3)
        .eval r.a.add(r)
        .var n = P(4, P(5,6))
        .eval n.b.a = CmdArgument(1, n)
        .byte p.a.a.b, q.b.size(), r.a.size(), n.a
        later: nop";
    assert_eq!(code(source), [2, 2, 1, 4, 0xea]);
    assert_eq!(dropkick_core::value::live_value_bytes(), before);
}

#[test]
fn sorting_accepts_any_mix_of_values() {
    let source = "
        .var l = List()
        .eval l.add(-sqrt(-1), sqrt(-1))
        .for (var i=0; i<100; i++) .eval l.add(mod(i,3)==0 ? sqrt(-1) : (mod(i,3)==1 ? \"s\"+i : 100-i))
        .eval l.sort()
        .byte l.size(), l.get(0)";
    assert_eq!(code(source), [102, 2]);
}

#[test]
fn a_program_that_never_settles_is_an_error() {
    fails(
        "*=$1000\n.if (a==$1000) { nop }\na: rts",
        "'a' keeps changing",
    );
    // Conditions on later labels are fine when they settle
    assert_eq!(
        code("*=$1000\n.if (a>$1000) { nop }\nnop\na: rts"),
        [0xea, 0xea, 0x60]
    );
}

#[test]
fn hashtable_keys_have_a_fixed_order() {
    let source = "
        .var h = Hashtable()
        .for (var i=0; i<40; i++) .eval h.put(\"key\"+i, i)
        .for (var i=0; i<h.keys().size(); i++) .byte h.get(h.keys().get(i))";
    let first = code(source);
    assert_eq!(first.len(), 40);
    assert!((0..5).all(|_| code(source) == first));
}

#[test]
fn space_before_a_parenthesis_selects_a_pseudocommand() {
    let both = "
        .macro m(a) { .byte 1, a }
        .pseudocommand m a { .byte 2, a.getValue() }
        *=$1000\n";
    assert_eq!(code(&format!("{both} m(5)")), [1, 5]);
    assert_eq!(code(&format!("{both} m (5)")), [2, 5]);
    // Without such a pseudocommand it is still accepted as a macro call
    assert_eq!(code(".macro n(a,b) { .byte a, b }\n n (5,6)"), [5, 6]);
    assert_eq!(code(".macro n(a) { .byte a }\n n (5)"), [5]);
}

#[test]
fn malformed_preprocessor_conditions_are_errors() {
    [
        "#if A & B",
        "#if A B",
        "#if (A",
        "#if",
        "#importif \"x.asm\"",
    ]
    .iter()
    .for_each(|line| fails(&format!("{line}\n#endif"), ""));
}

#[test]
fn messages_name_the_problem() {
    fails("a: nop\na: nop", "'a' is already defined");
    fails(".eval x = 1", "x");
    fails(".segment Missing\nnop", "Missing");
    fails(".segmentdef A [begin=$1000]", "begin");
    fails(
        "*=$1000 \"One\"\nnop\nnop\n*=$1001 \"Two\"\nnop",
        "'Two' ($1001-$1001) overlaps",
    );
    fails(".byte sin()", "expects 1 argument(s), found 0");
    fails(".byte \"a\"*2", "");
}

#[test]
fn strings_count_towards_the_memory_limit() {
    // 16 MiB strings that differ, so they cannot share memory
    let text = ".var s=\"xxxxxxxxxxxxxxxx\"\n.for (var i=0; i<19; i++) .eval s=s+s\n";
    let too_much = "uses more than 512 MiB";
    fails(
        &format!(
            "{text}.var l=List()\n.for (var i=0; i<200; i++) .eval l.add(CmdArgument(1, s+i))"
        ),
        too_much,
    );
    fails(
        &format!("{text}.function f(n) {{ .var t=s+n\n .return n==0 ? 0 : f(n-1) }}\n.byte f(150)"),
        too_much,
    );
    // Copies share the text, and strings that are no longer used give their memory back
    assert_eq!(
        code(&format!(
            "{text}.var l=List()\n.for (var i=0; i<200; i++) .eval l.add(s)\n.byte l.size()"
        )),
        [200]
    );
    assert_eq!(
        code(&format!(
            "{text}.var t=\"\"\n.for (var i=0; i<100; i++) .eval t=s+i\n.byte 1"
        )),
        [1]
    );
}

/// The map has a copy of a key. The one it was called with is not needed any more.
#[test]
fn a_temporary_hashtable_key_counts_only_once() {
    // 62 texts of 8 MiB are in use, and there is room for one more
    let source = "
        .var s=\"xxxxxxxxxxxxxxxx\"
        .for (var i=0; i<19; i++) .eval s=s+s
        .var l=List()
        .for (var i=0; i<61; i++) .eval l.add(s+i)
        .var h=Hashtable()
        .eval h.put(s+1, 7)
        .byte h.size()";
    assert_eq!(code(source), [1]);
}

#[test]
fn nested_command_arguments_are_limited() {
    fails(
        ".var x=1\n.for (var i=0; i<1000; i++) .eval x=CmdArgument(1,x)",
        "nested too deeply",
    );
}

#[test]
fn imports_that_multiply_are_an_error() {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text("i40.asm", "nop");
    (0..40).for_each(|i| {
        let next = format!("#import \"i{}.asm\"\n", i + 1);
        vfs.add_text(format!("i{i}.asm"), next.repeat(2));
    });
    let res = assemble("i0.asm", &vfs, &AssembleOptions::default());
    let message = res
        .first_error()
        .map(|d| d.message.clone())
        .unwrap_or_default();
    assert!(message.contains("Imports exceed"), "{message}");
}

#[test]
fn a_macro_that_keeps_changing_is_an_error() {
    let source = "M()\n.if (* == $2000) { .macro @M() { nop } }\nelse { .macro @M() {} }\n.byte 7";
    fails(source, "'M' keeps changing");
}

#[test]
fn exported_routines_see_all_variables_around_them() {
    let function =
        ".var v=1\n{ .var v=2\n .namespace N { .function @get() { .return v } }\n}\n.byte get()";
    assert_eq!(code(function), [2]);
    let macros = ".var v=1\n{ .var v=2\n .macro @get() { .byte v }\n}\nget()";
    assert_eq!(code(macros), [2]);
}

#[test]
fn a_dependency_on_a_later_label_survives_lists() {
    let list = ".var l=List().add(7,3)\n";
    assert_eq!(
        code(&format!(
            "{list}.eval l.remove(i)\n lda l.get(0)\n.label i=0"
        )),
        [0xad, 3, 0]
    );
    assert_eq!(
        code(&format!(
            "{list}.eval l.set(i,5)\n lda l.get(1)\n.label i=0"
        )),
        [0xad, 3, 0]
    );
    assert_eq!(code(&format!("{list} lda l.get(0)")), [0xa5, 7]);
}

#[test]
fn an_included_segment_is_written_once() {
    let source = ".segmentdef A [start=$1000]\n.segmentdef B [segments=\"A\"]\n.segment A\n.byte 1";
    assert_eq!(code(source), [1]);
}

#[test]
fn a_built_in_returns_when_its_replacement_is_gone() {
    let source = "M()\n.if (* == $2000) { .const @RED=9 }\n.byte RED\n.macro M() { nop }";
    assert_eq!(code(source), [0xea, 2]);
}

#[test]
fn aliased_import_cycles_and_importonce_use_canonical_ids() {
    // Entry path `./main.asm` self-importing `main.asm` must be caught on the first hop.
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text("main.asm", "#import \"main.asm\"\n.byte 1\n");
    let res = assemble("./main.asm", &vfs, &AssembleOptions::default());
    let msg = res
        .first_error()
        .map(|d| d.message.clone())
        .unwrap_or_default();
    assert!(msg.contains("Circular #import"), "{msg}");

    // Same for `.import source` via normalized relative paths.
    let mut vfs2 = MemoryFileProvider::new();
    vfs2.add_text("a.asm", ".import source \"sub/../b.asm\"\n");
    vfs2.add_text("b.asm", ".import source \"./a.asm\"\n");
    let res2 = assemble("a.asm", &vfs2, &AssembleOptions::default());
    let msg2 = res2
        .first_error()
        .map(|d| d.message.clone())
        .unwrap_or_default();
    assert!(msg2.contains("Circular #import"), "{msg2}");

    // `#importonce` must deduplicate `./lib.asm`, `lib.asm`, and `sub/../lib.asm`.
    let mut vfs3 = MemoryFileProvider::new();
    vfs3.add_text("lib.asm", "#importonce\n.byte $42\n");
    vfs3.add_text(
        "main.asm",
        "#import \"./lib.asm\"\n#import \"lib.asm\"\n#import \"sub/../lib.asm\"\n",
    );
    let res3 = assemble("./main.asm", &vfs3, &AssembleOptions::default());
    assert!(!res3.has_errors(), "{:?}", res3.diagnostics);
    assert_eq!(res3.bin_bytes(), [0x42]);
}

#[test]
fn comparison_budget_exhaustion_cannot_silently_settle() {
    let result =
        run(".var v=1\n.for (var i=0; i<100; i++) .eval v=List().add(v)\n.const deep=v\n.byte 1");
    let error = result
        .first_error()
        .expect("expected an explicit comparison limit");
    assert_eq!(error.code, dropkick_core::DiagnosticCode::ResourceLimit);
    assert!(error.message.contains("deep"), "{error}");
}

#[test]
fn loop_locals_do_not_exhaust_the_label_scope_limit() {
    // Together the two loops exceed MAX_SCOPES, with only a few scopes live at once.
    let result = code(
        r#"
        * = $1000
        .var total = 0
        .for (var i = 0; i < 250000; i++) {
            .var temp = i
            .const local = temp + 1
            .if (true) { .eval total = total + local }
        }
        .var j = 0
        .while (j < 250000) {
            .const local = j + 1
            .if (true) { .eval total = total - local }
            .eval j++
        }
        .byte <total, >total, <j
    "#,
    );
    assert_eq!(result, [0, 0, 0x90]);
}

#[test]
fn numeric_loop_slots_are_reset_and_shadow_outer_bindings() {
    assert_eq!(
        code(
            r#"
        *=$1000
        .var total = 0
        .var temp = 99
        .for (var i=0; i<100; i++) {
            .var temp = i+1
            .const local = temp*2
            .eval temp++
            .eval total += local + temp
        }
        .var j=0
        .while (j<100) {
            .const local = (j+1)*6/2
            .eval total -= local
            .eval j++
        }
        .byte total, temp, j
    "#
        ),
        [100, 99, 100]
    );
}

#[test]
fn loop_locals_preserve_forward_references_and_captures() {
    assert_eq!(
        code(
            r#"
        *=$1000
        .for (var i=0; i<3; i++) {
            .if (true) { .byte later }
            .const later = i + 7
        }
    "#
        ),
        [7, 8, 9]
    );
    assert_eq!(
        code(
            r#"
            * = $1000
            .for (var i=0; i<3; i++) {
                .if (true) { .byte later }
                .const later = i + 7
                .word target
                target:
            }
        "#
        ),
        [7, 3, 0x10, 8, 6, 0x10, 9, 9, 0x10]
    );
    assert_eq!(
        code(
            r#"
            .for (var i=0; i<2; i++) {
                .var local = i+1
                .const saved = local+10
                .if (i==1) { .function @captured() { .return saved+local } }
            }
            .byte captured()
        "#
        ),
        [14]
    );
    fails(
        ".for(var i=0;i<2;i++){ .const local=i\n.eval local++ }",
        "Cannot assign",
    );
}

#[test]
fn kick525_hashtable_collision_order_survives_replacement_removal_and_growth() {
    // "Aa" and "BB" have identical Java hashes. Expected bytes from KickAssembler 5.25.
    let bytes = code(
        r#"
        *=$1000
        .var h = Hashtable()
        .eval h.put("Aa", 1, "BB", 2, "k", 3)
        .eval h.put("Aa", 4)
        .for (var i=0; i<3; i++) .byte h.get(h.keys().get(i))
        .eval h.remove("Aa")
        .eval h.put("Aa", 5)
        .for (var i=0; i<20; i++) .eval h.put("k"+i, i+10)
        .var keys=h.keys()
        .for (var i=0; i<keys.size(); i++) .byte h.get(keys.get(i))
    "#,
    );
    assert_eq!(
        bytes,
        [
            4, 2, 3, 2, 5, 10, 11, 12, 13, 14, 15, 21, 3, 16, 20, 17, 23, 18, 22, 19, 25, 24, 27,
            26, 29, 28
        ]
    );
}

#[test]
fn hosts_can_build_texts_and_hashtables() {
    use dropkick_core::value::{HashData, Text, Value};
    let text = Text::from(String::from("a"));
    let shared = text.clone();
    assert_eq!(text.into_string(), "a");
    let map = HashData::new();
    map.put(shared.into_string(), Value::Null);
    map.put("b".into(), Value::Null);
    assert_eq!(map.borrow().len(), 2);
}
