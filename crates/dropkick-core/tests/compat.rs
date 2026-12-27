//! Compares dropkick with recorded KickAssembler results, see `compat_cases.txt`.

use dropkick_core::{assemble, AssembleOptions, AssembleResult, MemoryFileProvider};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn describe(result: &AssembleResult) -> Vec<String> {
    if let Some(error) = result.first_error() {
        return vec![format!("error {}", error.code.as_str())];
    }
    let mut files: Vec<String> = result
        .extra_files
        .iter()
        .map(|(name, bytes)| format!("{name}: {}", hex(bytes)))
        .collect();
    // KickAssembler writes no default file when the program only uses named segments
    if result.blocks.iter().any(|b| b.has_data()) || files.is_empty() {
        files.push(format!("prg: {}", hex(&result.prg_bytes())));
    }
    files.sort();
    files
}

#[test]
fn matches_recorded_kickassembler_results() {
    check_cases(
        include_str!("compat_cases.txt").split("\n=== ").skip(2),
        481,
    );
}

#[test]
fn generated_programs_match_reference() {
    check_cases(
        include_str!("generated_cases.txt").split("\n=== ").skip(1),
        459,
    );
}

fn check_cases<'a>(cases: impl Iterator<Item = &'a str>, minimum: usize) {
    let mut count = 0;
    let differences: Vec<String> = cases
        .filter_map(|case| {
            count += 1;
            let (name, rest) = case.split_once('\n').unwrap();
            let (expected, source): (Vec<&str>, Vec<&str>) =
                rest.lines().partition(|line| line.starts_with("--> "));
            let source = source.join("\n");
            let mut expected: Vec<&str> = expected
                .iter()
                .map(|line| {
                    line[4..]
                        .split_once(" | ")
                        .map_or(&line[4..], |(code, _)| code)
                })
                .collect();
            expected.sort_unstable();

            let mut vfs = MemoryFileProvider::new();
            vfs.add_text("main.asm", source.clone());
            vfs.add_bytes("bin.dat", vec![1, 2, 3, 4, 5, 6]);
            let result = assemble("main.asm", &vfs, &AssembleOptions::default());
            let strict = assemble(
                "main.asm",
                &vfs,
                &AssembleOptions {
                    strict_kickass: true,
                    ..Default::default()
                },
            );
            let extension = rest.contains(" | rejected:");
            if extension || result.has_errors() {
                if !strict.has_errors() {
                    return Some(format!("strict accepted {name}\n"));
                }
            } else if describe(&strict) != expected {
                return Some(format!(
                    "strict mismatch {name} {:?}\n",
                    strict.first_error()
                ));
            }
            let found = describe(&result);
            (found != expected).then(|| {
                format!(
                    "{name}\n{source}\nexpected: {expected:?}\nfound:    {found:?} {:?}\n",
                    result.diagnostics
                )
            })
        })
        .collect();
    assert!(count >= minimum, "only {count} cases were found");
    assert!(differences.is_empty(), "\n{}", differences.join("\n"));
}

#[test]
fn mixed_sort_preserves_nonnumeric_order_in_strict_mode() {
    let mut files = MemoryFileProvider::new();
    files.add_text("main.asm", include_str!("projects/sorting/main.asm"));
    for (strict_kickass, expected) in [
        (
            true,
            "[z,b,a][1,2,b,a][0,1,true,false][-Infinity,3,z,a,Infinity,NaN][1,a,98,z]",
        ),
        (
            false,
            "[a,b,z][1,2,a,b][0,1,false,true][-Infinity,3,Infinity,NaN,a,z][1,a,98,z]",
        ),
    ] {
        let result = assemble(
            "main.asm",
            &files,
            &AssembleOptions {
                strict_kickass,
                ..Default::default()
            },
        );
        assert_eq!(&result.prg_bytes()[2..], expected.as_bytes());
    }
}

#[test]
fn file_without_segments_only_includes_all_in_default_mode() {
    let mut files = MemoryFileProvider::new();
    files.add_text("main.asm", include_str!("projects/emptyfiles/main.asm"));
    for strict_kickass in [false, true] {
        let options = AssembleOptions {
            strict_kickass,
            ..Default::default()
        };
        let result = assemble("main.asm", &files, &options);
        assert!(!result.has_errors(), "{:?}", result.diagnostics);
        let all = vec![42, 0, 0, 0, 7];
        let implicit = if strict_kickass { vec![] } else { all.clone() };
        let header = if strict_kickass { [0, 0] } else { [0, 16] };
        assert_eq!(result.prg_bytes(), [0, 16, 42]);
        assert_eq!(
            result.extra_files,
            vec![
                ("omitted.bin".into(), implicit.clone()),
                ("empty.prg".into(), [header.as_slice(), &implicit].concat()),
                ("selected.bin".into(), all),
            ]
        );
    }
}
