use dropkick_analysis::Project;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};
use url::Url;

#[derive(Default)]
pub struct Workspace {
    pub project: Project,
    pub roots: Vec<PathBuf>,
    managed_roots: bool,
    open: BTreeMap<String, i64>,
    known: BTreeSet<String>,
    edges: BTreeMap<String, Vec<String>>,
}

impl Workspace {
    pub fn folders(&mut self, event: &serde_json::Value) {
        let paths = |key: &str| {
            event[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| local_path(f["uri"].as_str()?))
                .collect::<Vec<_>>()
        };
        let removed = paths("removed");
        self.roots.retain(|p| !removed.contains(p));
        for root in paths("added") {
            if !self.roots.contains(&root) {
                self.roots.push(root);
            }
        }
        self.managed_roots |= !removed.is_empty() || !self.roots.is_empty();
        self.refresh();
    }

    pub fn edit(&mut self, uri: &str, version: i64, text: &str) -> bool {
        if self.open.get(uri).is_some_and(|old| *old >= version) {
            return false;
        }
        self.open.insert(uri.into(), version);
        self.project.update(uri, text);
        self.refresh();
        true
    }

    pub fn close(&mut self, uri: &str) {
        self.open.remove(uri);
        self.project.remove(uri);
        self.refresh();
    }

    fn config_path(&self, file: &std::path::Path) -> Option<PathBuf> {
        let root = self
            .roots
            .iter()
            .filter(|r| file.starts_with(r))
            .max_by_key(|r| r.components().count())?;
        file.ancestors()
            .skip(1)
            .take_while(|dir| dir.starts_with(root))
            .map(|dir| dir.join("dropkick.json"))
            .find(|cfg| {
                cfg.symlink_metadata()
                    .is_ok_and(|m| m.is_file() && m.len() < 1024 * 1024)
            })
    }

    pub fn settings(&self, uri: &str) -> dropkick_analysis::profile::Settings {
        let Some(cfg) = local_path(uri).and_then(|p| self.config_path(&p)) else {
            return Default::default();
        };
        let root = cfg.parent().unwrap();
        let mut settings = fs::read_to_string(&cfg)
            .ok()
            .and_then(|s| dropkick_analysis::profile::parse(&s, "").ok())
            .map(|p| p.settings)
            .unwrap_or_default();
        settings.resolve_libraries(root);
        settings
    }
    fn import(
        &self,
        uri: &str,
        name: &str,
        settings: &dropkick_analysis::profile::Settings,
    ) -> Option<String> {
        let file = Url::parse(uri).ok()?.to_file_path().ok()?;
        let config = self.config_path(&file);
        let root = config.as_deref().and_then(std::path::Path::parent);
        let entry = settings
            .entry
            .as_ref()
            .map(|name| root.unwrap_or_else(|| std::path::Path::new("")).join(name));
        // Match resolve_input: importer, project entry, working directory, libraries.
        std::iter::once(file.parent()?)
            .chain(entry.as_deref().and_then(std::path::Path::parent))
            .chain(root)
            .chain(
                self.roots
                    .iter()
                    .filter(|r| file.starts_with(r))
                    .max_by_key(|r| r.components().count())
                    .map(|r| r.as_path()),
            )
            .chain(settings.lib_dirs.iter().flatten().map(std::path::Path::new))
            .find_map(|dir| {
                let path = dir.join(name);
                let uri = Url::from_file_path(&path).ok()?.to_string();
                if self.open.contains_key(&uri) {
                    return Some(uri);
                }
                let real = path.canonicalize().ok()?;
                if (self.managed_roots || !self.roots.is_empty())
                    && !self
                        .roots
                        .iter()
                        .any(|root| root.canonicalize().is_ok_and(|r| real.starts_with(r)))
                {
                    return None;
                }
                self.open
                    .keys()
                    .find(|f| {
                        local_path(f).and_then(|p| p.canonicalize().ok()).as_ref() == Some(&real)
                    })
                    .cloned()
                    .or(Some(uri))
            })
    }

    // Only read literal source imports. Never execute directives or run external plugins.
    pub fn refresh(&mut self) {
        let mut seen = BTreeSet::new();
        let mut todo: Vec<_> = self
            .open
            .keys()
            .map(|file| (file.clone(), None::<String>))
            .collect();
        let mut visited_imports = BTreeSet::new();
        self.edges.clear();
        while let Some((file, origin)) = todo.pop() {
            // An open dependency may be visited first as a standalone buffer.
            // Revisit it once with its importer's entry, keeping cycles bounded.
            if origin.is_some() {
                if !visited_imports.insert(file.clone()) {
                    continue;
                }
            } else if seen.contains(&file) {
                continue;
            }
            seen.insert(file.clone());
            if self.project.document(&file).is_none() {
                let Some(path) = Url::parse(&file).ok().and_then(|u| u.to_file_path().ok()) else {
                    continue;
                };
                if !path
                    .metadata()
                    .is_ok_and(|m| m.is_file() && m.len() <= 4 * 1024 * 1024)
                {
                    continue;
                }
                let Ok(text) = fs::read_to_string(path) else {
                    continue;
                };
                self.project.update(&file, &text);
            }
            let mut settings = self.settings(&file);
            let entry = origin.unwrap_or_else(|| local_name(&file));
            settings.entry.get_or_insert_with(|| entry.clone());
            let paths: Vec<_> = self
                .project
                .document(&file)
                .unwrap()
                .imports
                .iter()
                .filter(|i| i.source)
                .filter_map(|i| self.import(&file, &i.path, &settings))
                .collect();
            todo.extend(paths.iter().map(|path| (path.clone(), Some(entry.clone()))));
            self.edges.insert(file, paths);
        }
        for file in self.known.difference(&seen) {
            self.project.remove(file);
        }
        self.known = seen;
    }

    pub fn invalidate(&mut self, uri: &str) {
        if !self.open.contains_key(uri) {
            self.project.remove(uri);
        }
    }

    pub fn files(&self, uri: &str) -> Vec<String> {
        let mut files = vec![uri.to_owned()];
        let mut seen = BTreeSet::from([uri.to_owned()]);
        // Find importers of the selected buffer first. Never walk backwards
        // through a dependency into a different project that also imports it.
        let mut i = 0;
        while i < files.len() {
            let file = files[i].clone();
            for (caller, imports) in &self.edges {
                if imports.contains(&file) && seen.insert(caller.clone()) {
                    files.push(caller.clone());
                }
            }
            i += 1;
        }
        let mut i = 0;
        while i < files.len() {
            if let Some(imports) = self.edges.get(&files[i]) {
                files.extend(
                    imports
                        .iter()
                        .filter(|f| seen.insert((*f).clone()))
                        .cloned(),
                );
            }
            i += 1;
        }
        files
    }
}

#[test]
fn shared_imports_do_not_mix_programs() {
    let mut ws = Workspace::default();
    let dir = std::env::temp_dir();
    let uri = |name: &str| Url::from_file_path(dir.join(name)).unwrap().to_string();
    let (a, b, lib) = (uri("a.asm"), uri("b.asm"), uri("shared.asm"));
    ws.edit(&lib, 1, "common: rts");
    ws.edit(&a, 1, "#import \"shared.asm\"\njsr private");
    ws.edit(&b, 1, "#import \"shared.asm\"\nprivate: rts");
    assert_eq!(ws.files(&a), [a.clone(), lib.clone()]);
    assert_eq!(ws.files(&lib).len(), 3);
    assert!(ws.project.at(&ws.files(&a), &a, 1, 6).is_none());
}

pub fn local_path(uri: &str) -> Option<PathBuf> {
    Url::parse(uri).ok()?.to_file_path().ok()
}
pub fn local_name(uri: &str) -> String {
    local_path(uri)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|| uri.to_owned())
}

#[test]
fn workspace_changes_isolate_imports_and_use_nearest_config() {
    let root = std::env::temp_dir().join(format!("dropkick-folders-{}", std::process::id()));
    let a = root.join("one");
    let b = root.join("two");
    fs::create_dir_all(a.join("nested")).unwrap();
    fs::create_dir_all(&b).unwrap();
    fs::write(a.join("dropkick.json"), r#"{"defines":["ONE"]}"#).unwrap();
    fs::write(
        a.join("nested/dropkick.json"),
        r#"{"defines":["NESTED"],"libDirs":["lib"]}"#,
    )
    .unwrap();
    fs::write(b.join("shared.asm"), "x:rts").unwrap();
    let uri = |p: &std::path::Path| Url::from_file_path(p).unwrap().to_string();
    let mut ws = Workspace::default();
    ws.folders(&serde_json::json!({"added":[{"uri":uri(&a)},{"uri":uri(&b)}]}));
    let file = uri(&a.join("nested/main.asm"));
    assert_eq!(ws.settings(&file).defines.unwrap(), ["NESTED"]);
    assert_eq!(
        ws.settings(&file).lib_dirs.unwrap()[0],
        local_name(&uri(&a.join("nested/lib")))
    );
    assert!(ws
        .import(&file, "shared.asm", &Default::default())
        .is_none());
    fs::write(a.join("nested/shared.asm"), "nested: nop").unwrap();
    let nested = uri(&a.join("nested/shared.asm"));
    assert_eq!(
        ws.import(
            &uri(&a.join("nested/src/demo.asm")),
            "shared.asm",
            &Default::default()
        ),
        Some(nested)
    );
    ws.folders(&serde_json::json!({"removed":[{"uri":uri(&a)}]}));
    assert!(ws.settings(&file).defines.is_none());
    let open = uri(&b.join("shared.asm"));
    ws.edit(&open, 1, "inMemory: rts");
    assert_eq!(
        ws.import(
            &uri(&b.join("main.asm")),
            "./shared.asm",
            &Default::default()
        ),
        Some(open.clone())
    );
    ws.close(&open);
    ws.folders(&serde_json::json!({"removed":[{"uri":uri(&b)}]}));
    assert!(ws
        .import(&uri(&b.join("main.asm")), "shared.asm", &Default::default())
        .is_none());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn nested_import_prefers_entry_then_project_then_library() {
    let root = std::env::temp_dir().join(format!("dropkick-order-{}", std::process::id()));
    for dir in ["src/sub", "lib"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    fs::write(
        root.join("dropkick.json"),
        r#"{"entry":"src/main.asm","libDirs":["lib"]}"#,
    )
    .unwrap();
    fs::write(root.join("src/sub/child.asm"), "#import \"constants.asm\"").unwrap();
    let uri = |name: &str| Url::from_file_path(root.join(name)).unwrap().to_string();
    let mut ws = Workspace::default();
    ws.roots.push(root.clone());
    let main = uri("src/main.asm");
    ws.edit(&main, 1, "#import \"sub/child.asm\"");
    for name in [
        "lib/constants.asm",
        "constants.asm",
        "src/constants.asm",
        "src/sub/constants.asm",
    ] {
        fs::write(root.join(name), ".const chosen = 42").unwrap();
        ws.refresh();
        assert_eq!(
            ws.files(&main),
            [main.clone(), uri("src/sub/child.asm"), uri(name)]
        );
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn infer_nested_entry_from_open_importer_without_config() {
    let root = std::env::temp_dir().join(format!("dropkick-no-config-{}", std::process::id()));
    let uri = |name: &str| Url::from_file_path(root.join(name)).unwrap().to_string();
    let mut ws = Workspace::default();
    ws.roots.push(root.clone());
    let main = uri("src/main.asm");
    let child = uri("src/sub/child.asm");
    let local = uri("src/constants.asm");
    ws.edit(&uri("constants.asm"), 1, ".const chosen = 77");
    ws.edit(&local, 1, ".const chosen = 42");
    ws.edit(&child, 1, "#import \"constants.asm\"");
    ws.edit(&main, 1, "#import \"sub/child.asm\"");
    assert_eq!(ws.files(&main), [main.clone(), child, local]);
}
