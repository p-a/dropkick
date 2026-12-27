use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use dropkick_core::FileProvider;

/// Modification time and size, or `None` for a file that does not exist.
type FileState = Option<(SystemTime, u64)>;

fn file_state(path: &str) -> FileState {
    let meta = fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Reads files from disk and remembers which files a build used.
#[derive(Default)]
pub struct HostFileProvider {
    /// Each path the build tried to read, with its state just before the first read.
    replacements: BTreeMap<PathBuf, String>,
    pub hashes: RefCell<Option<BTreeMap<String, String>>>,
    seen: RefCell<BTreeMap<String, FileState>>,
}

impl HostFileProvider {
    pub fn new(replacements: &[(String, String)]) -> Self {
        let replacements = replacements
            .iter()
            .map(|(from, to)| (Self::key(from), to.clone()))
            .collect();
        Self {
            replacements,
            ..Default::default()
        }
    }

    fn key(path: &str) -> PathBuf {
        fs::canonicalize(path)
            .or_else(|_| std::path::absolute(path))
            .unwrap_or_else(|_| path.into())
    }

    fn resolve<'a>(&'a self, path: &'a str) -> &'a str {
        if self.replacements.is_empty() {
            return path;
        }
        self.track(path);
        self.replacements
            .get(&Self::key(path))
            .map_or(path, String::as_str)
    }

    pub fn track(&self, path: &str) {
        self.seen
            .borrow_mut()
            .entry(path.to_string())
            .or_insert_with(|| file_state(path));
    }

    /// Whether a file has been changed, added or removed since the build looked at it.
    pub fn has_changes(&self) -> bool {
        self.seen
            .borrow()
            .iter()
            .any(|(path, state)| file_state(path) != *state)
    }

    fn input_ids(&self) -> HashSet<FileId> {
        self.seen
            .borrow()
            .keys()
            .filter_map(|path| file_id(Path::new(path)))
            .collect()
    }
}

impl FileProvider for HostFileProvider {
    fn debug_path(&self, path: &str) -> String {
        std::path::absolute(path)
            .map_or_else(|_| path.to_owned(), |p| p.to_string_lossy().into_owned())
    }
    fn can_read(&self, path: &str) -> bool {
        let path = self.resolve(path);
        self.track(path);
        fs::File::open(path)
            .and_then(|file| file.metadata())
            .is_ok_and(|meta| !meta.is_dir())
    }

    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, String> {
        let path = self.resolve(path);
        self.track(path);
        let data = fs::read(path).map_err(|e| format!("Could not read '{path}': {e}"))?;
        if let Some(inputs) = self.hashes.borrow_mut().as_mut() {
            inputs.insert(path.replace('\\', "/"), crate::report::hash(&data));
        }
        Ok(data)
    }

    fn canonical_id(&self, path: &str) -> String {
        let path = self.resolve(path);
        #[cfg(unix)]
        if let Some((dev, ino)) = file_id(Path::new(path)) {
            return format!("unix:{dev}:{ino}");
        }
        #[cfg(not(unix))]
        if let Some(canon) = file_id(Path::new(path)) {
            return canon.to_string_lossy().into_owned();
        }
        dropkick_core::vfs::resolve_relative_path(None, path)
    }
}

#[cfg(unix)]
type FileId = (u64, u64);
#[cfg(not(unix))]
type FileId = PathBuf;

/// Identifies an existing file whatever its path looks like (links, upper/lower case, `..`).
#[cfg(unix)]
fn file_id(path: &Path) -> Option<FileId> {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

#[cfg(not(unix))]
fn file_id(path: &Path) -> Option<FileId> {
    path.canonicalize().ok()
}

/// Join an output name to `dir`. Names can come from the source, so absolute paths, `..` and
/// symbolic links must not lead out of `dir`, which has to exist.
pub fn confined_path(dir: &Path, name: &str) -> Result<PathBuf, String> {
    if name.is_empty() || name.contains('\0') {
        return Err("Security error: Invalid empty or NUL output filename".into());
    }
    let mut path = dir.to_path_buf();
    for part in Path::new(name).components() {
        match part {
            Component::Normal(segment) => path.push(segment),
            Component::CurDir => {}
            _ => {
                return Err(format!(
                    "Security error: Output name '{name}' must be a relative path without '..'"
                ));
            }
        }
    }
    if path == dir {
        return Err(format!("Security error: Invalid output filename '{name}'"));
    }
    // The part of the path that exists, including a link that points nowhere
    let existing = path
        .ancestors()
        .find(|p| fs::symlink_metadata(p).is_ok())
        .unwrap_or(dir);
    let inside = match (existing.canonicalize(), dir.canonicalize()) {
        (Ok(real), Ok(root)) => real.starts_with(root),
        _ => false,
    };
    if !inside {
        return Err(format!(
            "Security error: Output '{}' is a link that leads out of the output directory",
            path.display()
        ));
    }
    Ok(path)
}

pub struct Output {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    /// Leave this one out when another output has the same path.
    pub optional: bool,
}

/// Canonicalize a path even if the final file or intermediate directories do not exist yet.
fn normalize_output_key(path: &Path) -> PathBuf {
    let mut missing = Vec::new();
    let mut cur = path;
    loop {
        if let Ok(real) = cur.canonicalize() {
            let mut full = real;
            for part in missing.into_iter().rev() {
                full.push(part);
            }
            return full;
        }
        match (cur.file_name(), cur.parent()) {
            (Some(name), Some(parent)) if !parent.as_os_str().is_empty() => {
                missing.push(name.to_os_string());
                cur = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// Write all outputs, but never over a file that the build read or over each other.
pub fn write_outputs(outputs: &[Output], inputs: &HostFileProvider) -> Result<(), String> {
    let input_ids = inputs.input_ids();
    let clash = outputs
        .iter()
        .find(|o| file_id(&o.path).is_some_and(|id| input_ids.contains(&id)));
    if let Some(output) = clash {
        return Err(format!(
            "Refusing to overwrite '{}', which is an input of this build",
            output.path.display()
        ));
    }

    // Pre-check duplicate output paths before creating directories or writing any file.
    let mut planned_paths: HashSet<PathBuf> = HashSet::new();
    let mut planned_ids: HashSet<FileId> = HashSet::new();
    let mut to_write: Vec<&Output> = Vec::with_capacity(outputs.len());
    for output in outputs {
        let key = normalize_output_key(&output.path);
        let id = file_id(&output.path);
        let is_dup =
            planned_paths.contains(&key) || id.as_ref().is_some_and(|id| planned_ids.contains(id));
        if is_dup {
            if output.optional {
                continue;
            }
            return Err(format!(
                "Two outputs have the same name: '{}'",
                output.path.display()
            ));
        }
        planned_paths.insert(key);
        if let Some(id) = id {
            planned_ids.insert(id);
        }
        to_write.push(output);
    }

    let mut written = HashSet::new();
    for Output {
        path,
        bytes,
        optional,
    } in to_write
    {
        if file_id(path).is_some_and(|id| written.contains(&id)) {
            if *optional {
                continue;
            }
            return Err(format!(
                "Two outputs have the same name: '{}'",
                path.display()
            ));
        }
        if let Some(parent) = path.parent() {
            create_dir(parent)?;
        }
        fs::write(path, bytes).map_err(|e| format!("Error writing '{}': {e}", path.display()))?;
        written.extend(file_id(path));
    }
    Ok(())
}

pub fn create_dir(dir: &Path) -> Result<(), String> {
    if dir.as_os_str().is_empty() {
        return Ok(());
    }
    fs::create_dir_all(dir)
        .map_err(|e| format!("Error creating directory '{}': {e}", dir.display()))
}

/// KickAssembler groups noncontiguous blocks with the same name into one file.
pub fn block_outputs(
    blocks: &[dropkick_core::output::MemoryBlock],
    dir: &Path,
    filename: &str,
    binary: bool,
) -> Result<Vec<Output>, String> {
    use dropkick_core::output::{build_bin, build_prg};
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for block in blocks.iter().filter(|b| b.has_data()) {
        let name = if block.name.is_empty() {
            "Unnamed"
        } else {
            block.name.as_str()
        };
        groups.entry(name).or_default().push(block.clone());
    }
    // Only the two lowercase output suffixes move behind the block name.
    let (stem, suffix) = [".prg", ".bin"]
        .into_iter()
        .find_map(|suffix| filename.strip_suffix(suffix).map(|name| (name, suffix)))
        .unwrap_or((filename, ""));
    // Sparse groups can multiply the total size far beyond the assembled data.
    let mut remaining = 16usize * 1024 * 1024;
    groups
        .into_iter()
        .map(|(name, group)| {
            let path = confined_path(dir, &format!("{stem}_{name}{suffix}"))?;
            let bytes = if binary {
                build_bin(&group)
            } else {
                build_prg(&group)
            };
            remaining = remaining
                .checked_sub(bytes.len())
                .ok_or("Memory block outputs exceed 16 MiB")?;
            Ok(Output {
                path,
                bytes,
                optional: false,
            })
        })
        .collect()
}
