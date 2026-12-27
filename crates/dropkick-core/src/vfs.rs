use std::collections::HashMap;

/// Platform-agnostic file provider so `dropkick-core` works identically on
/// native filesystems and inside WebAssembly (in-memory VFS).
pub trait FileProvider {
    fn debug_path(&self, path: &str) -> String {
        path.to_owned()
    }
    /// Resolve a `path` referenced from `from_file` (e.g. `#import`, `LoadSid`, `LoadBinary`)
    /// into a canonical key string.
    fn resolve(&self, from_file: Option<&str>, path: &str) -> String {
        resolve_relative_path(from_file, path)
    }

    /// Stable identity for cycle detection and `#importonce` deduplication.
    /// Native hosts override this with OS file identity (e.g. `(dev, ino)` or canonical path)
    /// so symlinks, hard links, and case aliases resolve to the same ID.
    fn canonical_id(&self, path: &str) -> String {
        resolve_relative_path(None, path)
    }

    /// Probe a candidate while preserving the same dependency tracking as a read.
    /// Hosts can override this to avoid allocating the entire file during search.
    fn can_read(&self, path: &str) -> bool {
        self.read_bytes(path).is_ok()
    }

    /// Read raw bytes of a file by canonical or relative path.
    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, String>;

    /// Read UTF-8 text of a file.
    fn read_text(&self, path: &str) -> Result<String, String> {
        let bytes = self.read_bytes(path)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

/// Search relative to the referring file, entry point, working directory and
/// library directories. Keep the primary path for a useful error if all fail.
pub(crate) fn resolve_input(
    files: &dyn FileProvider,
    from: Option<&str>,
    entry: Option<&str>,
    libraries: &[String],
    path: &str,
) -> String {
    let primary = files.resolve(from, path);
    if files.can_read(&primary) {
        return primary;
    }
    let mut fallback = entry
        .into_iter()
        .map(|file| files.resolve(Some(file), path))
        .chain(std::iter::once_with(|| files.resolve(None, path)))
        .chain(
            libraries
                .iter()
                .map(|dir| files.resolve(Some(&format!("{dir}/_")), path)),
        );
    fallback
        .find(|candidate| candidate != &primary && files.can_read(candidate))
        .unwrap_or(primary)
}

/// Normalize a path relative to `from_file`'s directory using forward slashes.
pub fn resolve_relative_path(from_file: Option<&str>, path: &str) -> String {
    let norm_path = path.replace('\\', "/");
    if norm_path.starts_with('/') {
        return collapse_dots(&norm_path);
    }
    if let Some(base) = from_file {
        let norm_base = base.replace('\\', "/");
        if let Some(idx) = norm_base.rfind('/') {
            let dir = &norm_base[..=idx];
            return collapse_dots(&format!("{dir}{norm_path}"));
        }
    }
    collapse_dots(&norm_path)
}

fn collapse_dots(path: &str) -> String {
    let leading_slash = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if let Some(last) = parts.last() {
                    if *last != ".." {
                        parts.pop();
                    } else if !leading_slash {
                        parts.push("..");
                    }
                } else if !leading_slash {
                    parts.push("..");
                }
            }
            s => parts.push(s),
        }
    }
    if leading_slash {
        format!("/{}", parts.join("/"))
    } else {
        parts.join("/")
    }
}

/// In-memory `FileProvider` for tests and WASM callers.
#[derive(Debug, Default, Clone)]
pub struct MemoryFileProvider {
    files: HashMap<String, Vec<u8>>,
}

impl MemoryFileProvider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_text(&mut self, path: impl Into<String>, contents: impl Into<String>) {
        let key = collapse_dots(&path.into().replace('\\', "/"));
        self.files.insert(key, contents.into().into_bytes());
    }

    pub fn add_bytes(&mut self, path: impl Into<String>, bytes: Vec<u8>) {
        let key = collapse_dots(&path.into().replace('\\', "/"));
        self.files.insert(key, bytes);
    }
}

impl FileProvider for MemoryFileProvider {
    fn can_read(&self, path: &str) -> bool {
        self.files
            .contains_key(&collapse_dots(&path.replace('\\', "/")))
    }

    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, String> {
        let key = collapse_dots(&path.replace('\\', "/"));
        self.files
            .get(&key)
            .cloned()
            .ok_or_else(|| format!("File not found: {path}"))
    }
}
