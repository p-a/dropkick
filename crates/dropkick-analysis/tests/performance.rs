//! Generous ceilings catch accidental quadratic scans on shared CI runners.
use dropkick_analysis::Project;
use std::time::{Duration, Instant};

#[test]
fn edit_and_query_large_import_graph() {
    let mut project = Project::default();
    let files: Vec<_> = (0..60).map(|i| format!("lib{i}.asm")).collect();
    let start = Instant::now();
    for (i, file) in files.iter().enumerate() {
        let mut src = format!("#import \"lib{}.asm\"\n", i + 1);
        for n in 0..50 {
            src.push_str(&format!(
                ".macro Draw{i}_{n}(color) {{\nlda #color\n}}\nDraw{i}_{n}(1)\n"
            ));
        }
        project.update(file, &src);
    }
    let indexed = start.elapsed();
    let now = Instant::now();
    for n in 0..100 {
        let text = format!("Draw59_49({n})");
        assert!(project.update(&files[0], &text));
        assert!(!project.update(&files[0], &text));
        let target = project.at(&files, &files[0], 0, 4).unwrap();
        assert_eq!(project.references(&files, &target, false).len(), 2);
    }
    let edited = now.elapsed();
    let queries = Instant::now();
    for _ in 0..10 {
        for method in ["textDocument/completion", "textDocument/hover"] {
            let result = dropkick_analysis::editor::query(
                &project,
                &files,
                &files[0],
                method,
                &serde_json::json!({"position":{"line":0,"character":4},"instruction":null}),
            )
            .unwrap();
            assert!(!result.is_null());
        }
    }
    eprintln!("10 completion and hover pairs: {:?}", queries.elapsed());
    assert!(queries.elapsed() < Duration::from_secs(8));
    eprintln!(
        "Index 60 buffers: {indexed:?}, 100 edits and lookups: {:?}",
        edited
    );
    assert!(indexed < Duration::from_secs(12));
    assert!(edited < Duration::from_secs(5));
}
