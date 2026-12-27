// Reproducible across separate checkouts, archives and cross builds.
use sha2::{Digest, Sha256};
use std::path::Path;
fn fingerprint(path: &Path, hash: &mut Sha256) {
    if path.is_dir() {
        let mut files: Vec<_> = std::fs::read_dir(path)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        files.sort();
        for p in files {
            fingerprint(&p, hash);
        }
    } else if matches!(
        path.extension().and_then(|s| s.to_str()),
        Some("rs" | "toml" | "lock")
    ) {
        let name = path.to_string_lossy().replace('\\', "/");
        let data = std::fs::read(path).unwrap();
        hash.update(name.as_bytes());
        hash.update([0]);
        hash.update((data.len() as u64).to_le_bytes());
        hash.update(data);
    }
}
fn main() {
    let mut h = Sha256::new();
    for dir in [
        "core",
        "execution",
        "analysis",
        "plugins",
        "wasm",
        "cli",
        "lsp",
    ] {
        for item in ["src", "Cargo.toml"] {
            let path = format!("../dropkick-{dir}/{item}");
            println!("cargo:rerun-if-changed={path}");
            fingerprint(Path::new(&path), &mut h);
        }
    }
    for f in ["../../Cargo.lock", "../../Cargo.toml", "build.rs"] {
        println!("cargo:rerun-if-changed={f}");
        fingerprint(Path::new(f), &mut h);
    }
    println!("cargo:rustc-env=DROPKICK_SOURCE={:x}", h.finalize());
}
