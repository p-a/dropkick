//! Project files are data only. No plugin, command, secret or deployment settings.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    pub entry: Option<String>,
    pub output: Option<String>,
    pub lib_dirs: Option<Vec<String>>,
    pub defines: Option<Vec<String>>,
    pub seed: Option<serde_json::Value>,
    pub strict_kickass: Option<bool>,
}
impl Settings {
    /// Build options common to the CLI and editor. Hosts resolve filesystem paths
    /// before conversion. Commands, plugins and deployment stay outside this type.
    pub fn compiler_args(self) -> Vec<String> {
        let mut args = Vec::new();
        if self.strict_kickass == Some(true) {
            args.push("--strict-kickass".into());
        }
        if let Some(value) = self.seed {
            args.extend([
                "--seed".into(),
                value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string()),
            ]);
        }
        for (flag, values) in [("-define", self.defines), ("-libdir", self.lib_dirs)] {
            for value in values.unwrap_or_default() {
                args.extend([flag.into(), value]);
            }
        }
        args
    }
    pub fn resolve_libraries(&mut self, root: &std::path::Path) {
        for dir in self.lib_dirs.iter_mut().flatten() {
            *dir = root.join(&*dir).to_string_lossy().replace('\\', "/");
        }
    }
}
#[derive(Debug, Default, Serialize)]
pub struct Selection {
    pub profile: String,
    pub target: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    #[serde(default)]
    profiles: BTreeMap<String, Settings>,
    #[serde(default)]
    targets: BTreeMap<String, Settings>,
    #[serde(rename = "defaultTarget")]
    default_target: Option<String>,
    #[serde(rename = "defaultProfile")]
    default_profile: Option<String>,
    #[serde(flatten)]
    base: Settings,
}
#[derive(Serialize)]
pub struct Profile {
    pub targets: Vec<String>,
    pub target: String,
    pub names: Vec<String>,
    pub selected: String,
    #[serde(flatten)]
    pub settings: Settings,
}
pub fn parse(text: &str, name: &str) -> Result<Profile, String> {
    parse_target(text, name, "")
}
pub fn parse_target(text: &str, name: &str, target: &str) -> Result<Profile, String> {
    let mut cfg: Config = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let targets = cfg.targets.keys().cloned().collect();
    let target = if target.is_empty() {
        cfg.default_target.unwrap_or_default()
    } else {
        target.to_string()
    };
    let t = if target.is_empty() {
        Settings::default()
    } else {
        cfg.targets
            .remove(&target)
            .ok_or_else(|| format!("Unknown target '{target}'"))?
    };
    let names = cfg.profiles.keys().cloned().collect();
    let selected = if name.is_empty() {
        cfg.default_profile.unwrap_or_default()
    } else {
        name.into()
    };
    let p = if selected.is_empty() {
        Settings::default()
    } else {
        cfg.profiles
            .remove(&selected)
            .ok_or_else(|| format!("Unknown profile '{selected}'"))?
    };
    let mut settings = Settings {
        entry: t.entry.or(p.entry).or(cfg.base.entry),
        output: t.output.or(p.output).or(cfg.base.output),
        defines: t.defines.or(p.defines).or(cfg.base.defines),
        lib_dirs: t.lib_dirs.or(p.lib_dirs).or(cfg.base.lib_dirs),
        strict_kickass: t
            .strict_kickass
            .or(p.strict_kickass)
            .or(cfg.base.strict_kickass),
        seed: t.seed.or(p.seed).or(cfg.base.seed),
    };
    if let Some(value) = settings.seed.as_mut() {
        let seed = value
            .as_i64()
            .or_else(|| value.as_str()?.parse::<i64>().ok())
            .ok_or("seed requires a signed 64-bit integer")?;
        *value = serde_json::Value::String(seed.to_string());
    }
    for value in settings
        .entry
        .iter()
        .chain(&settings.output)
        .chain(settings.lib_dirs.iter().flatten())
        .chain(settings.defines.iter().flatten())
    {
        if value.trim().is_empty() || value.contains('\0') || value.starts_with(['-', ':']) {
            return Err(format!("Invalid project value '{value}'"));
        }
    }
    Ok(Profile {
        targets,
        target,
        names,
        selected,
        settings,
    })
}

#[test]
fn profiles_inherit_and_validate() {
    let text = r#"{"entry":"main.asm","defaultProfile":"dev","profiles":{"dev":{"seed":9223372036854775807},"release":{"strictKickass":true}}}"#;
    let dev = parse(text, "").unwrap();
    assert_eq!(dev.settings.entry.as_deref(), Some("main.asm"));
    assert_eq!(dev.settings.seed.unwrap(), "9223372036854775807");
    assert_eq!(
        parse(text, "release").unwrap().settings.strict_kickass,
        Some(true)
    );
    assert!(parse(text, "oops").is_err());
    assert!(parse(r#"{"allowExecPlugins":true}"#, "").is_err());
}

#[test]
fn target_overrides_profile() {
    let text = r#"{"profiles":{"release":{"seed":42}},"defaultTarget":"demo","targets":{"demo":{"entry":"demo.asm"}}}"#;
    let p = parse_target(text, "release", "").unwrap();
    assert_eq!(p.settings.entry.unwrap(), "demo.asm");
    assert_eq!(p.settings.seed.unwrap(), "42");
    assert!(parse_target(text, "", "unknown").is_err());
}
