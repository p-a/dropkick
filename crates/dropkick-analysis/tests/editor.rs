use dropkick_analysis::{analyze, Project};

#[test]
fn parameter_shadowing_is_local_to_each_macro() {
    let mut p = Project::default();
    let files = ["main".into()];
    p.update("main",".const color=2\n.macro paint(color)\n{\nlda #color\n}\n.macro flash(color) { lda #color }\npaint(color)");
    let global = p.at(&files, "main", 0, 8).unwrap();
    let paint = p.at(&files, "main", 1, 14).unwrap();
    let flash = p.at(&files, "main", 5, 15).unwrap();
    assert_eq!(p.at(&files, "main", 3, 6), Some(paint));
    assert_eq!(p.at(&files, "main", 5, 28), Some(flash));
    let refs = p.references(&files, &global, false);
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].line, 6);
}

#[test]
fn relative_labels_root_exports_and_comments() {
    let mut p = Project::default();
    let files = ["a".to_owned()];
    p.update("a","!loop: nop\n!loop: nop\nbne !loop--\n.namespace N {\n@screen: nop\n}\nlda @screen\n// lda screen\n.text \"screen\"");
    assert_eq!(p.at(&files, "a", 2, 6), p.at(&files, "a", 0, 2));
    let root = p.resolve(&files, "a", 6, "screen").unwrap();
    assert_eq!(p.references(&files, &root, false).len(), 1);
}

#[test]
fn unfinished_headers_and_missing_braces_are_safe() {
    for src in [
        ".macro draw(x, y) {\nlda #",
        ".const speed = (",
        ".function f(n) { .return n +",
        ".if (true) {",
        "/* unterminated",
        ".byte \"",
    ] {
        let text = format!("start: nop\n{src}");
        for n in 10..=text.len() {
            let d = analyze("partial", &text[..n]);
            assert_eq!(d.symbols[0].name, "start");
        }
    }
}

#[test]
fn project_isolation_and_unsaved_imports() {
    let mut p = Project::default();
    p.update("main", "#import \"a\"\njsr Game.init");
    p.update("a", ".namespace Game { init: rts }");
    p.update("b", ".namespace Game { init: rts }");
    let files = ["main".to_owned(), "a".to_owned()];
    let target = p.at(&files, "main", 1, 10).unwrap();
    assert_eq!(target.file, "a");
    assert_eq!(p.references(&files, &target, true).len(), 2);
    p.remove("a");
    assert!(p.at(&files, "main", 1, 10).is_none());
}
