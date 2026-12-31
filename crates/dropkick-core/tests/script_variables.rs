//! How scripts look up names, copy text and use struct fields.

use dropkick_core::{assemble, AssembleOptions, AssembleResult, MemoryFileProvider};
use std::time::{Duration, Instant};

fn run(source: &str) -> AssembleResult {
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text("main.asm", source);
    assemble("main.asm", &vfs, &AssembleOptions::default())
}

/// The assembled bytes without the load address.
fn code(source: &str) -> Vec<u8> {
    let result = run(source);
    assert!(!result.has_errors(), "{source}\n{:?}", result.diagnostics);
    result.bin_bytes()
}

fn errors(source: &str) -> Vec<String> {
    run(source)
        .diagnostics
        .iter()
        .map(|d| d.message.clone())
        .collect()
}

#[test]
fn appending_text_leaves_other_copies_alone() {
    assert_eq!(
        code(
            r#"
            .encoding "ascii"
            .var s = "a"
            .var t = s
            .var l = List().add(s)
            .eval s = s + "b"
            .eval s += "c"
            .text s + t + l.get(0)
            .eval s = s + s
            .eval s += s
            .byte s.size(), t.size()
            .eval t = t + (t = "xy")
            .text t"#
        ),
        *b"abcaa\x0c\x01axy"
    );
}

#[test]
fn appended_text_is_visible_while_the_right_side_runs() {
    assert_eq!(
        code(
            r#"
            .encoding "ascii"
            .var s = "ab"
            .function peek() { .return s }
            .function grow() {
                .eval s = s + "!"
                .return s
            }
            .eval s = s + peek()
            .text s
            .eval s = s + grow()
            .text s
            .function local(s) {
                .eval s = s + "z"
                .return s
            }
            .text local(s) + s.size()"#
        ),
        *b"abababababab!abababab!z9"
    );
}

#[test]
fn a_failed_append_reports_the_same_error_once() {
    assert_eq!(
        errors(".const s = \"a\"\n.eval s = s + \"b\""),
        ["Cannot assign to constant or label 's'"]
    );
    assert_eq!(
        errors(".var s = \"a\"\n.eval s = s + missing"),
        ["Unknown symbol 'missing'"]
    );
}

#[test]
fn appending_reports_errors_in_the_order_they_happen() {
    let found = errors(
        ".var t = \"a\"\n.for (var i=0; i<24; i++) .eval t += t\n.const s = \"b\"\n.eval s = s + t",
    );
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].contains("String"), "{found:?}");
    assert_eq!(found[1], "Cannot assign to constant or label 's'");
}

#[test]
fn appending_counts_the_old_and_the_new_text() {
    let source = |copies: usize, append: &str| {
        format!(
            ".var t = \"a\"\n.for (var i=0; i<23; i++) .eval t += t\n.var l = List()\n\
             .for (var i=0; i<{copies}; i++) .eval l.add(t + i)\n.var s = t + \"b\"\n{append}"
        )
    };
    // 504 MiB are in use, and 8 MiB more do not fit
    assert!(errors(&source(61, "")).is_empty());
    [".eval s = s + \"c\"", ".eval s += \"c\""]
        .iter()
        .for_each(|append| {
            let found = errors(&source(61, append));
            assert!(found[0].contains("MiB of memory"), "{append}: {found:?}");
        });
    // Half a surrogate pair takes 24 MiB more. The old text must not count twice.
    let half = ".eval s += \"\u{1f600}\".charAt(0)";
    assert!(errors(&source(58, half)).is_empty());
    assert!(errors(&source(59, half))[0].contains("MiB of memory"));
}

#[test]
fn building_long_text_takes_linear_time() {
    let start = Instant::now();
    let source = |append: &str| {
        format!(
            ".var s = \"\"\n.for (var i=0; i<200000; i++) .eval {append} \"01234567\"\n.byte s.size() / 10000"
        )
    };
    assert_eq!(code(&source("s = s +")), [160]);
    assert_eq!(code(&source("s +=")), [160]);
    // Copying the text every time moves hundreds of gigabytes
    assert!(start.elapsed() < Duration::from_secs(8));
}

#[test]
fn struct_fields_are_found_by_name_and_index() {
    assert_eq!(
        code(
            r#"
            .struct P { x, y, z }
            .var p = P(1, 2, 3)
            .var same = p
            .eval p.x = 10
            .eval p.y += 5
            .eval p.set("z", 7)
            .eval p.set(0, p.get(0) + 1)
            .byte same.x, p.get("y"), p.get(2), P(4, 5, 6).x
            .byte P().x == null ? 1 : 0"#
        ),
        [11, 7, 7, 4, 1]
    );
    assert_eq!(
        errors(".struct P { x }\n.var p = P(1)\n.var a = p.get(\"never_seen\")"),
        ["Unknown field name: never_seen"]
    );
    assert_eq!(
        errors(".struct P { x }\n.var p = P(1)\n.var y = 1\n.eval p.y = 2"),
        ["Struct 'P' has no field 'y'"]
    );
}

#[test]
fn structs_compare_fields_by_name() {
    assert_eq!(
        code(
            "
            .function first() {
                .struct P { x, y }
                .return P(1, 2)
            }
            .function second(x) {
                .struct P { y, x }
                .return P(2, x)
            }
            .function third() {
                .struct P { x, y, z }
                .return P(1, 2, 3)
            }
            .function same(a, b) { .return a == b ? 1 : 0 }
            .byte same(first(), second(1)), same(first(), second(3)), same(first(), third())"
        ),
        [1, 0, 0]
    );
}

#[test]
fn the_last_of_two_fields_with_one_name_counts() {
    assert_eq!(
        code(
            "
            .struct P { x, x }
            .var p = P(1, 5)
            .byte p.x, p.get(0), p == P(2, 5) ? 1 : 0, p == P(1, 6) ? 1 : 0
            .eval p.x = 9
            .byte p.get(0), p.get(1)
            // The value that is not used is not locked either
            .var l = List()
            .eval P(l, 0).lock()
            .eval l.add(1)
            .byte l.size()"
        ),
        [5, 5, 1, 0, 9, 9, 1]
    );
}

#[test]
fn the_nearest_name_wins() {
    assert_eq!(
        code(
            "
            .const n = 1
            .var v = 2
            .namespace outer {
                .const n = 3
                .namespace inner {
                    .var v = 4
                    .byte n, v, @n, @v
                }
                .byte v
            }
            .for (var i=0; i<2; i++) {
                .var v = i + 5
                .eval v = v + n
                .byte v
            }
            .byte v
            .function n(a) { .return a + n }
            .byte n(6), later
            .label later = 8"
        ),
        [3, 4, 1, 2, 2, 6, 7, 2, 7, 8]
    );
}

#[test]
fn programs_with_many_names_stay_separate() {
    // Each program drops thousands of names that the next one can replace
    for round in 0..4 {
        let source: String = (0..3000)
            .map(|i| format!(".var r{round}_{i} = {i}\n.eval r{round}_{i} = r{round}_{i} + 1\n"))
            .chain([format!(".word r{round}_0, r{round}_2999\n.byte BLACK, RED")])
            .collect();
        assert_eq!(code(&source), [1, 0, 0xb8, 0x0b, 0, 2]);
        assert_eq!(
            errors(&format!(".byte r{round}_7")),
            [format!("Unknown symbol 'r{round}_7'")]
        );
    }
}
