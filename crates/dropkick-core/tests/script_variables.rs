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

#[test]
fn number_loops_stop_at_the_iteration_limits() {
    let count =
        |n: usize| format!(".var s=0\n.for (var i=0;i<{n};i++) {{ .eval s=s+1 }}\n.byte s/10000\n");
    assert_eq!(code(&count(1_000_000)), [100]);
    let found = errors(&count(1_000_001));
    assert!(
        found[0].contains("runs more than 1000000 iterations"),
        "{found:?}"
    );
    // The limit of a whole pass counts the iterations of all loops
    let found = errors(&format!(
        ".function f() {{\n{}\n.return s }}\n.for (var i=0;i<51;i++) .eval f()",
        count(1_000_000).replace(".byte s/10000", "")
    ));
    assert!(found[0].contains("loop iterations and calls"), "{found:?}");
}

/// An error in the middle of an iteration leaves the loop as if nothing had been calculated ahead.
#[test]
fn number_loops_report_errors_where_they_happen() {
    let source = r#"
        .var n=0
        .asserterror "zero", {
            .for (var i=9;i>=0;i--) {
                .eval n++
                .var rest=mod(7,i)
                .eval n=n+10
            }
        }
        .byte n"#;
    assert_eq!(code(source), [110]);
    // One iteration depends on a later label, and gets its value from the previous pass
    let source =
        ".var a=0\nnop\n.for (var i=0;i<9;i++) .eval a=a+(i==7 ? later : 1)\nlater: .byte a";
    assert_eq!(code(source), [0xea, 9]);
    let source = source.replace("later : 1", "later*3 : 1");
    assert_eq!(code(&source), [0xea, 11]);
}

/// The picture is 9 pixels wide and 1 high.
#[test]
fn number_loops_read_pictures() {
    let code = |source: &str| {
        let mut vfs = MemoryFileProvider::new();
        vfs.add_text(
            "main.asm",
            format!(".var pic=LoadPicture(\"9.png\")\n.var n=0\n{source}"),
        );
        vfs.add_bytes("9.png", include_bytes!("projects/graphics/9.png").to_vec());
        let result = assemble("main.asm", &vfs, &AssembleOptions::default());
        assert!(!result.has_errors(), "{source}\n{:?}", result.diagnostics);
        result.bin_bytes()
    };
    let colors = r#"
        .function part(p,x,shift) {
            .var color
            .eval color=p.getPixel(x,p.height-1)
            .return (color>>shift)&255
        }
        .var l=List()
        .for (var x=0;x<pic.width;x++) .eval l.add(part(pic,x,16), part(pic,x,8), part(pic,x,0))
        .fill l.size(), l.get(i)"#;
    let read_one_by_one = ".for (var x=0;x<9;x++) {
        .byte pic.getPixel(x,0)>>16, pic.getPixel(x,0)>>8, pic.getPixel(x,0)
    }";
    assert_eq!(code(colors), code(read_one_by_one));
    // The tenth pixel does not exist. What that iteration did before the error counts once
    let outside = r#"
        .asserterror "Pixel coordinates (9, 0) out of bounds (9x1)", {
            .for (var x=0;x<20;x++) {
                .eval n++
                .var color=pic.getPixel(x,0)
                .eval n=n+10
            }
        }
        .byte n"#;
    assert_eq!(code(outside), [220]);
}

/// The list changes what it holds after the loop has got a plan.
#[test]
fn number_loops_read_any_struct() {
    let source = |elements: &str| {
        format!(
            ".struct A {{x,y}}
            .struct B {{y,x}}
            .struct C {{y}}
            .var l=List().add(A(1,0),A(1,0),A(1,0),A(1,0),A(1,0),{elements})
            .var s=0
            .for (var i=0;i<l.size();i++) {{
                .eval s=s+10
                .var e=l.get(i)
                .eval s=s+e.x
            }}
            .byte s"
        )
    };
    assert_eq!(code(&source("A(2,0),B(0,3),A(4,0)")), [94]);
    assert_eq!(code(&source("B(0,3),A(4,0)")), [82]);
    // A field of the next struct comes from a later label
    let forward = source("A(later,0),A(1,0)") + "\nlater:";
    assert_eq!(code(&("*=5\n".to_owned() + &forward)), [76 + 6]);
    assert_eq!(errors(&source("C(1)")), ["Struct 'C' has no field 'x'"]);
    assert_eq!(
        errors(&source("A(true,0)")),
        ["Cannot apply '+' to number and boolean"]
    );
    // A namespace goes before a variable of that name
    assert_eq!(
        code(
            ".struct A {x}
            .namespace n { .label x=7 }
            .function f(n) { .return n.x }
            .var a=A(1)
            .var s=0
            .for (var i=0;i<8;i++) .eval s=s+f(a)
            .byte s"
        ),
        [56]
    );
}

/// The variable becomes a text in the final pass, so that only that one runs the loop without a
/// plan. The matrix, which the script fills after its definition, has settled all the same.
#[test]
fn a_loop_can_lose_its_plan_in_the_final_pass() {
    let source = |change: &str| {
        format!(
            ".var v=1
            {change}
            .for (var i=0;i<8;i++) {{
                .var x
                .eval x=v
                .const c=x
            }}
            .const m=Matrix().set(0,0,0)
            .eval m.set(0,0,1)
            .byte 7"
        )
    };
    let counts_passes = "
        .var n=1
        .if (k>0) .eval n=min(20,k+1)
        .label k=n";
    let program = source(".eval k==20 ? (v=\"x\") : 0") + counts_passes;
    assert_eq!(code(&program), [7]);
    // The last passes keep the scopes of this loop, because `v` is read before its definition
    let kept_scopes = ".if (k>=19) {
        .for (var i=0;i<5;i++) {
            .var y=v
            .const v=1
        }
    }";
    assert_eq!(code(&(source(kept_scopes) + counts_passes)), [7]);
    // Strict mode evaluates the condition of a breakpoint in the final pass
    let mut vfs = MemoryFileProvider::new();
    vfs.add_text("main.asm", source(".break v=\"x\""));
    let options = AssembleOptions {
        strict_kickass: true,
        ..Default::default()
    };
    let result = assemble("main.asm", &vfs, &options);
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_eq!(result.bin_bytes(), [7]);
}

/// A variable that may not have a value yet is null, in a loop as everywhere else.
#[test]
fn number_loops_know_which_variables_have_a_value() {
    let source = |branches: &str| {
        format!(
            ".var nulls=0
            .for (var i=0;i<9;i++) {{
                .var v
                {branches}
                .if (v==null) .eval nulls++
            }}
            .byte nulls"
        )
    };
    assert_eq!(code(&source("")), [9]);
    assert_eq!(code(&source(".if (i<7) .eval v=1")), [2]);
    assert_eq!(code(&source(".if (i<7) .eval v=1\nelse .eval v=i")), [0]);
    assert_eq!(
        code(&source(".if (i<7) .eval v=1\nelse { .if (i<8) .eval v=2 }")),
        [1]
    );
    // The register of `v` still holds what an earlier iteration stored in it
    assert_eq!(
        code(
            ".var n=0
            .for (var i=0;i<9;i++) {
                .var v
                .if (i<7) .eval v=i
                .if (v==6) .eval n++
            }
            .byte n"
        ),
        [1]
    );
    let found = errors(".for (var i=0;i<9;i++) {\n.var v\n.if (i<7) .eval v=1\n.eval v++\n}");
    assert_eq!(found, ["Variable 'v' is not numeric for ++/--"]);
}

#[test]
fn number_loops_use_what_the_program_defines() {
    assert_eq!(
        code(
            r#"
            .function floor(x) { .return 7 }
            .const N=6
            .var s=0
            .for (var i=0;i<N;i++) .eval s=s+floor(0.5)
            .namespace n {
                .const N=8
                .var s=1
                .for (var i=0;i<N;i++) .eval s=s*2-(s>100 ? s : 0)
                .byte s
            }
            .byte s"#
        ),
        [128, 42]
    );
}

/// The scope of a constant is kept if its name was looked up before, also in a branch that only
/// runs after the loop has got a plan, and for another variable of that name.
#[test]
fn number_loops_keep_the_same_scopes() {
    let source = r#"
        .encoding "ascii"
        {
            .for (var i=0;i<8;i++) {
                .if (i==6) { .var x=1
                    .eval x++ }
            }
            .const x=42
        }
        .namespace after {}
        .text ""+after"#;
    let unplanned = source.replace(".eval x++", ".eval x++\n.eval \"\"");
    assert_eq!(code(source), b"<scope:2>");
    assert_eq!(code(&unplanned), b"<scope:2>");
}

/// Only the seventh iteration needs more scopes than there is room for.
#[test]
fn number_loops_stop_at_the_scope_limit() {
    let source = |scopes: usize| {
        format!(
            ".for (var k=0;k<{scopes};k++) {{\n.namespace n {{}}\n}}
            .var s=0
            .for (var i=0;i<8;i++) {{
                .if (i==6) {{ .if (true) {{ .if (true) {{ .eval s++ }} }} }}
            }}
            .byte s"
        )
    };
    assert_eq!(code(&source(249_000)), [1]);
    let found = errors(&source(249_997));
    assert!(found[0].contains("label scopes"), "{found:?}");
}

/// A function can look up a name for the first time after the loop has got a plan. A constant of
/// that name must be kept all the same.
#[test]
fn function_loops_keep_the_same_scopes() {
    let source = r#"
        .encoding "ascii"
        .var s=0
        .function f(i) {
            .if (i!=6) .return 0
            .var x=i
            .return x+1
        }
        {
            .for (var i=0;i<8;i++) .eval s=s+f(i)
            .const x=42
        }
        .namespace after {}
        .text ""+after+s"#;
    assert_eq!(code(source), b"<scope:2>7");
    // The function has read the outer `x` already when the branch looks it up
    let source = r#"
        .encoding "ascii"
        .var x=4
        .function f() { .return x }
        .var s=0
        .for (var i=0;i<8;i++) {
            .var k=f()
            .if (i>=5) {
                .eval s=x
                .const x=42
            }
        }
        .namespace after {}
        .text ""+after+" "+s"#;
    assert_eq!(code(source), b"<scope:8> 42");
    assert_eq!(code(&source.replace("s=x", "s=f()")), b"<scope:8> 4");
    // Nothing after the first `.return` runs
    let source = "
        .var x=4
        .function f() {
            .return 1
            .return x
        }
        .var s=0
        {
            .for (var i=0;i<8;i++) {
                .var k=f()
                .if (i==6) .eval s=x
            }
            .const x=42
        }
        .byte s";
    assert_eq!(code(source), [42]);
    // The first calls end with an error
    let source = r#"
        .encoding "ascii"
        .var x=4
        .function f(i) {
            .if (mod(1, i<4 ? 0 : 1)==0) {}
            .return x
        }
        {
            .asserterror "zero", {
                .for (var i=0;i<8;i++) .var k=f(i)
            }
            .const x=42
        }
        .namespace after {}
        .text ""+after"#;
    assert_eq!(code(source), b"<scope:2>");
}

/// Calls count as iterations of the pass, also those in a plan.
/// Lists need no register of their own, so a function can have any number of them.
#[test]
fn function_loops_with_very_many_parameters() {
    let source = |count: usize| {
        let parameters: Vec<_> = (0..count).map(|i| format!("p{i}")).collect();
        format!(
            ".function f({}) {{ .return x }}
            .var l=List()
            .var x=4
            .var s=0
            .for (var i=0;i<8;i++) {{
                .var k=f({})
                .if (i==6) {{
                    .eval s=x
                    .const x=42
                }}
            }}
            .byte s",
            parameters.join(","),
            vec!["l"; count].join(","),
        )
    };
    for count in [1, 250, 260, 65_536] {
        assert_eq!(code(&source(count)), [42], "{count} parameters");
    }
}

#[test]
fn function_loops_stop_at_the_iteration_limit() {
    let source = |last: usize| {
        format!(
            ".function f(x) {{ .return x }}
            .function g(x) {{ .return f(x)+f(x) }}
            .var s=0
            .for (var k=0;k<12;k++) {{
                .for (var i=0;i<1000000;i++) .eval s=g(i)
            }}
            .for (var i=0;i<{last};i++) .eval s=g(i)
            .byte s/10000"
        )
    };
    // 12, and 4 for every iteration with its three calls
    assert_eq!(code(&source(499_997)), [99]);
    let found = errors(&source(499_998));
    assert!(found[0].contains("loop iterations and calls"), "{found:?}");
}

/// Calls and names are looked up in a short way until the program gives them another meaning.
#[test]
fn a_name_can_get_another_meaning_half_way() {
    let source = "
        .struct P {a,b}
        .var s=List()
        .var p=P(1,2)
        .for (var i=0;i<3;i++) {
            .eval s.add(mod(i+7,5), p.a+p.b)
            .if (i==1) {
                .function mod(a,b) { .return a+b }
                .eval s.add(mod(i,5))
                p: {
                    .label a=50
                    .label b=i
                }
                .eval s.add(p.a+p.b)
            }
            .if (i==2) {
                .struct mod {x,y}
                .eval s.add(mod(i,5).y)
            }
        }
        .for (var i=0;i<s.size();i++) .byte s.get(i)";
    assert_eq!(code(source), [2, 3, 3, 3, 6, 51, 4, 3, 5]);
}

/// The same loop runs again and again, while the names in it get other meanings.
#[test]
fn a_loop_that_runs_again_sees_new_definitions() {
    let source = |before: &str, body: &str, change: &str| {
        format!(
            ".struct P {{a,b}}
            .struct Q {{b,a}}
            .var k=2
            .var s=P(1,2)
            .var l=List().add(1,2,3)
            .function f(q) {{ .return q+1 }}
            {before}
            .namespace inner {{
                .function sum(n) {{
                    .var t=0
                    .for (var i=0;i<n;i++) {{ {body} }}
                    .return t
                }}
                .byte sum(6), sum(3)
                {change}
                .byte sum(6), sum(3)
            }}"
        )
    };
    for (body, change, result) in [
        // The second pass knows constants, labels, scopes and functions before their definition
        (".eval t+=k", ".var k=3", [12, 6, 18, 9]),
        (".eval t+=k", ".const k=3", [18, 9, 18, 9]),
        (".eval t+=k", ".label k=3", [18, 9, 18, 9]),
        (".eval t+=k", ".eval k=0.5", [12, 6, 3, 1]),
        (".eval t+=k==2 ? 1 : 0", ".eval k=true", [6, 3, 0, 0]),
        (
            ".eval t+=l.get(1)",
            ".eval l=List().add(4,5)",
            [12, 6, 30, 15],
        ),
        (
            ".eval t+=l.get(1)",
            ".eval l.set(1,true)\n.eval l=List().add(4,5)",
            [12, 6, 30, 15],
        ),
        // Fields in another order, and a scope of that name
        (".eval t+=s.a", ".eval s=P(5,6)", [6, 3, 30, 15]),
        (".eval t+=s.a", ".eval s=Q(5,6)", [6, 3, 36, 18]),
        (
            ".eval t+=s.a",
            ".namespace s { .label a=7 }",
            [42, 21, 42, 21],
        ),
        // Functions
        (
            ".eval t+=f(i)",
            ".function f(q) { .return q+2 }",
            [27, 9, 27, 9],
        ),
        (
            ".eval t+=f(i)",
            ".function f(a,b) { .return 0 }",
            [21, 6, 21, 6],
        ),
        (
            ".eval t+=abs(1)",
            ".function abs(q) { .return 4 }",
            [24, 12, 24, 12],
        ),
        (
            ".eval t+=mod(i,2)",
            ".function mod(a,b) { .return b }",
            [12, 6, 12, 6],
        ),
        // The same name in the loop and in a function that it calls
        (".eval t+=g(1)+k", ".var k=3", [30, 15, 36, 18]),
    ] {
        let before = ".function g(q) { .return q+k }";
        assert_eq!(
            code(&source(before, body, change)),
            result,
            "{body} {change}"
        );
    }
    // Everything is new in each iteration of the outer loop
    let renewed = "
        .for (var j=0;j<4;j++) {
            .const k=j
            .var t=j>2 ? 0.5 : 0
            .function f(q) { .return q+k }
            s: { .label a=j*2 }
            .for (var i=0;i<6;i++) .eval t+=f(i)+s.a
            .byte t*2
        }";
    assert_eq!(code(renewed), [30, 66, 102, 139]);
    // A struct with the name of a math function
    let replaced = source("", ".eval t+=mod(i,2)", ".struct mod {a,b}");
    assert!(run(&replaced).has_errors());
}

/// A condition that calls a function can define a name that the body uses.
#[test]
fn a_loop_condition_can_define_names() {
    let source = |when: &str, runs: &str| {
        format!(
            ".var k=1
            .function check(i,n) {{
                .if ({when}) {{
                    .filenamespace inner
                    .var k=9
                }}
                .return i<n
            }}
            .namespace inner {{
                .function sum(n) {{
                    .var s=0
                    .for (var i=0;check(i,n);i++) .eval s+=k
                    .return s
                }}
                .byte {runs}
            }}"
        )
    };
    // Between two runs of the loop, and during one
    assert_eq!(code(&source("n==1 && i==0", "sum(5), sum(1)")), [5, 9]);
    assert_eq!(code(&source("i==6", "sum(5), sum(9)")), [5, 33]);
}

/// What a loop has used is not kept in memory for the next time.
#[test]
fn loops_that_may_run_again_do_not_use_memory() {
    let once = "
        .eval l=List().add(s+n)
        .for (var i=0; i<5; i++) .eval n+=l.size()";
    let source = format!(
        "{}{}{}",
        ".var s=\"xxxxxxxxxxxxxxxx\"
        .for (var i=0; i<19; i++) .eval s=s+s
        .var n=0
        .var l=List()",
        once.repeat(50),
        "
        .byte n"
    );
    assert_eq!(code(&source), [250]);
}

/// A loop in a function that calls itself runs again before it is over.
#[test]
fn a_loop_can_run_again_inside_itself() {
    let source = "
        .function f(n) {
            .var s=n
            .for (var i=0;i<6;i++) {
                .eval s=s+i
                .if (i==5 && n>0) .eval s=s+f(n-1)
            }
            .for (var i=0;i<6;i++) .eval s=mod(s+(i==n ? 1 : 0),200)
            .return s
        }
        .byte f(0), f(3), f(1), f(3)";
    assert_eq!(code(source), [16, 70, 33, 70]);
}

/// A function that uses more stack for each level than the few that are left unchecked.
#[test]
fn deep_recursion_in_every_kind_of_statement() {
    let source = |body: &str| {
        format!(
            ".function f(n) {{
                .if (n==0) .return 1
                .var s=0
                {body}
                .return s
            }}
            .byte f(200)&255"
        )
    };
    let bodies = [
        ".eval s = s + f(n-1)",
        ".eval s = s + (s = s + (s = s + f(n-1)))",
        ".for (var i=0;i<1;i++) { .while (s==0) { .eval s = max(f(n-1), 1) } }",
        ".eval s = List().add(f(n-1)).get(0)",
    ];
    for body in bodies {
        assert_eq!(code(&source(body)), [1], "{body}");
    }
}

/// Which names a scope has looked up decides whether it is kept, so the number of the next one
/// tells whether `x` was looked up.
#[test]
fn the_side_that_logical_operators_skip_is_not_looked_up() {
    let source = |op: &str| {
        format!(
            ".encoding \"ascii\"
            .var x=4
            {{
                .eval {op} x
                .const x=42
            }}
            .namespace after {{}}
            .text \"\"+after"
        )
    };
    assert_eq!(code(&source("0 &&")), b"<scope:1>");
    assert_eq!(code(&source("1 ||")), b"<scope:1>");
    assert_eq!(code(&source("1 &&")), b"<scope:2>");
}

/// Struct fields count towards the nesting limit, also where they are read in a short way.
#[test]
fn struct_fields_count_as_a_level() {
    let source = |value: &str, levels: usize| {
        format!(
            ".struct S {{a}}
            .var s=S(7)
            .var x=0
            .eval abs(2)
            .function f(n) {{
                .if (n==0) .return {value}
                .return f(n-1){}
            }}
            .byte f(214){}",
            "+0".repeat(91),
            "+0".repeat(levels)
        )
    };
    for (value, levels, result) in [("s.a+1", 92, 8), ("abs(s.a)", 92, 7), ("(x=x+s.a)", 91, 7)] {
        assert_eq!(code(&source(value, levels)), [result], "{value}");
        let found = errors(&source(value, levels + 1));
        assert!(found[0].contains("nested too deeply"), "{found:?}");
    }
}
