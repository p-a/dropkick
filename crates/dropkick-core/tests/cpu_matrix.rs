//! Independent byte and rejection expectations recorded by scripts/check_cpus.py.
use dropkick_core::{assemble, AssembleOptions, MemoryFileProvider};

#[test]
fn matches_cpu_matrix() {
    let mut lines = include_str!("cpu_cases.txt").lines();
    let header = lines.next().unwrap();
    let cpus = header
        .strip_prefix("# ")
        .unwrap()
        .strip_suffix(" source")
        .unwrap();
    let prelude = lines.next().unwrap();
    let options = AssembleOptions {
        strict_kickass: true,
        ..Default::default()
    };
    let mut failures = Vec::new();
    let mut count = 0;
    for line in lines {
        let mut fields = line.splitn(5, ' ');
        let row: Vec<_> = cpus
            .split_whitespace()
            .map(|cpu| (cpu, fields.next().unwrap()))
            .collect();
        let body = fields.next().unwrap().replace("\\n", "\n");
        for (cpu, expected) in row {
            let mut files = MemoryFileProvider::new();
            files.add_text(
                "main.asm",
                format!(".cpu {cpu}\n*=$2000\n{prelude}\n{body}"),
            );
            let result = assemble("main.asm", &files, &options);
            let actual: String = if result.has_errors() {
                "-".into()
            } else {
                result
                    .prg_bytes()
                    .iter()
                    .skip(2)
                    .map(|b| format!("{b:02x}"))
                    .collect()
            };
            if actual != expected {
                failures.push(format!("{cpu} {body}: expected {expected}, got {actual}"));
            }
            count += 1;
        }
    }
    assert_eq!(count, 6520);
    assert!(
        failures.is_empty(),
        "{} differences\n{}",
        failures.len(),
        failures.join("\n")
    );
}
