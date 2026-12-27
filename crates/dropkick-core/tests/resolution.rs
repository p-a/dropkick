use dropkick_core::{assemble, AssembleOptions, FileProvider, MemoryFileProvider};
use std::cell::RefCell;

#[derive(Default)]
struct CountingFiles {
    files: MemoryFileProvider,
    reads: RefCell<Vec<String>>,
}

impl FileProvider for CountingFiles {
    fn can_read(&self, path: &str) -> bool {
        self.files.can_read(path)
    }

    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, String> {
        self.reads.borrow_mut().push(path.to_owned());
        self.files.read_bytes(path)
    }
}

#[test]
fn source_and_assets_share_search_order_without_reading_candidates_twice() {
    let paths = ["project/sub/", "project/", "", "lib1/", "lib2/"];
    for first in 0..paths.len() {
        let mut provider = CountingFiles::default();
        provider
            .files
            .add_text("project/main.asm", "*=$1000\n#import \"sub/a.asm\"");
        provider.files.add_text(
            "project/sub/a.asm",
            "#import \"b.asm\"\n.byte LoadBinary(\"b.bin\").uget(0)",
        );
        for (i, prefix) in paths.iter().enumerate().skip(first) {
            provider
                .files
                .add_text(format!("{prefix}b.asm"), format!(".byte {i}"));
            provider
                .files
                .add_bytes(format!("{prefix}b.bin"), vec![i as u8]);
        }
        let options = AssembleOptions {
            lib_dirs: vec!["lib1".into(), "lib2".into()],
            ..Default::default()
        };
        let result = assemble("project/main.asm", &provider, &options);
        assert!(!result.has_errors(), "{:?}", result.diagnostics);
        assert_eq!(result.bin_bytes(), [first as u8; 2]);
        let reads = provider.reads.into_inner();
        assert_eq!(reads.len(), 4, "{reads:?}");
    }
}

#[test]
fn random_stream_is_repeatable_across_builds() {
    let mut files = dropkick_core::MemoryFileProvider::new();
    files.add_text("random.asm", "*=$1000\n.fill 64,floor(random()*256)");
    let build = || dropkick_core::assemble("random.asm", &files, &Default::default()).bin_bytes();
    let bytes = build();
    assert_eq!(bytes.len(), 64);
    assert!(bytes.iter().any(|b| *b != bytes[0]));
    assert_eq!(bytes, build());
}

#[test]
fn strict_strings_keep_backslashes_and_maps_follow_kickassembler_lock_semantics() {
    let mut files = dropkick_core::MemoryFileProvider::new();
    let opts = dropkick_core::AssembleOptions {
        strict_kickass: true,
        ..Default::default()
    };
    files.add_text(
        "a.asm",
        r#"*=$1000
.encoding "ascii"
.text "\n\r\t"
.define p { .var p=Hashtable().put("a",2) }
.eval p.put("b",3)
.byte p.get("b")"#,
    );
    let result = dropkick_core::assemble("a.asm", &files, &opts);
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
    assert_eq!(result.bin_bytes(), b"\\n\\r\\t\x03");
}
