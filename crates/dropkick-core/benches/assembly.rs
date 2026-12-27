//! Time the shared engine without filesystem or process startup costs.
use dropkick_core::{assemble, AssembleOptions, MemoryFileProvider};
use std::hint::black_box;
use std::time::Instant;

fn main() {
    for (name, source) in [
        (
            "segments",
            include_str!("../../../examples/05_segments_and_files.asm"),
        ),
        (
            "starfield",
            include_str!("../../../examples/06_starfield_scripting.asm"),
        ),
    ] {
        let mut files = MemoryFileProvider::new();
        files.add_text("main.asm", source);
        let options = AssembleOptions::default();
        let run = || {
            let result = assemble("main.asm", &files, &options);
            assert!(!result.has_errors(), "{:?}", result.diagnostics);
            black_box(result);
        };
        run();
        let start = Instant::now();
        for _ in 0..100 {
            run();
        }
        println!("{name}: {:?} per assembly", start.elapsed() / 100);
    }
}
