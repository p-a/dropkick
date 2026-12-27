//! KickAss.cfg contains build defaults. Keep execution and deployment CLI-only.
use std::fs;
use std::path::{Path, PathBuf};

fn tokens(line: &str) -> Result<Vec<String>, String> {
    let mut fields = Vec::new();
    let mut token = String::new();
    let mut quoted = false;
    for c in line.chars() {
        if c == '"' {
            quoted = !quoted;
        } else if c.is_whitespace() && !quoted {
            if !token.is_empty() {
                fields.push(std::mem::take(&mut token));
            }
        } else {
            token.push(c);
        }
    }
    if quoted {
        return Err("unterminated quoted value".into());
    }
    if !token.is_empty() {
        fields.push(token);
    }
    Ok(fields)
}

fn read(path: &Path) -> Result<Vec<String>, String> {
    let source = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut args = Vec::new();
    for (index, line) in source.lines().enumerate() {
        let error = |msg: String| format!("{}:{} {msg}", path.display(), index + 1);
        let mut fields = tokens(line).map_err(error)?.into_iter();
        while let Some(key) = fields.next() {
            if key.starts_with('#') || key.starts_with("//") {
                break;
            }
            let count = match key.as_str() {
                "-replacefile" => 2,
                "--seed" | "-log" | "-fillbyte" | "-maxaddr" | "-define" | "-libdir" | "-odir"
                | "-o" | "-symbolfiledir" => 1,
                "-nooutput" | "-noeval" | "-warningsoff" | "-mbfiles" | "-pseudoc3x"
                | "-symbolfile" | "-vicesymbols" | "-debugdump" | "-showmem" | "-binfile"
                | "-dtv" | "-excludeillegal" | "--strict-kickass" => 0,
                s if s.starts_with(':') && s.contains('=') => 0,
                _ => return Err(error(format!("unsupported configuration option '{key}'"))),
            };
            args.push(key.clone());
            for _ in 0..count {
                args.push(
                    fields
                        .next()
                        .ok_or_else(|| error(format!("missing value for '{key}'")))?,
                );
            }
        }
    }
    Ok(args)
}

use dropkick_analysis::profile::Selection;
pub struct Expanded {
    pub args: Vec<String>,
    pub files: Vec<PathBuf>,
    pub selection: Selection,
}
pub fn expand(args: Vec<String>) -> Result<Expanded, String> {
    let mut selection = Selection::default();
    let (args, project) = project_args(args, &mut selection)?;
    let mut paths = Vec::new();
    let default = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name("KickAss.cfg");
    if default.try_exists().map_err(|e| e.to_string())? {
        paths.push(default);
    }
    let defaults = paths.len();
    let mut cli = Vec::new();
    let mut extra = Vec::new();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        if arg == "-cfgfile" {
            extra.push(iter.next().ok_or("Missing -cfgfile path")?);
        } else {
            cli.push(arg);
        }
    }
    if !extra.is_empty() {
        let input = super::parse_args(&cli)?
            .input_file
            .ok_or("Configuration requires an input file")?;
        let base = Path::new(&input).parent().unwrap_or(Path::new("."));
        paths.extend(extra.iter().map(|name| base.join(name)));
    }
    let mut all = Vec::new();
    for path in &paths[..defaults] {
        all.extend(read(path)?);
    }
    let mut explicit = Vec::new();
    for path in &paths[defaults..] {
        explicit.extend(read(path)?);
    }
    // The jar applies explicit cfg files after the command line.
    if all
        .iter()
        .chain(&cli)
        .chain(&explicit)
        .any(|s| s == "--strict-kickass")
    {
        all.extend(cli);
        all.extend(explicit);
    } else {
        all.extend(explicit);
        all.extend(cli);
    }
    paths.extend(project);
    Ok(Expanded {
        args: all,
        files: paths,
        selection,
    })
}

fn project_args(
    args: Vec<String>,
    selection: &mut Selection,
) -> Result<(Vec<String>, Option<PathBuf>), String> {
    if args
        .first()
        .is_some_and(|s| !matches!(s.as_str(), "--project" | "--profile" | "--target"))
    {
        return Ok((args, None));
    }
    let mut args = args.into_iter().peekable();
    let mut path = PathBuf::from("dropkick.json");
    let mut target = String::new();
    let mut name = String::new();
    while let Some(flag) =
        args.next_if(|s| matches!(s.as_str(), "--project" | "--profile" | "--target"))
    {
        let value = args
            .next()
            .ok_or_else(|| format!("Missing value for {flag}"))?;
        if flag == "--project" {
            path = value.into()
        } else if flag == "--target" {
            target = value
        } else {
            name = value
        }
    }
    let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let p = dropkick_analysis::profile::parse_target(&text, &name, &target)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    *selection = Selection {
        profile: p.selected,
        target: p.target,
    };
    let mut p = p.settings;
    let base = path.parent().unwrap_or(Path::new("."));
    let resolve = |value: &str| base.join(value).to_string_lossy().into_owned();
    let mut expanded = vec![resolve(&p.entry.take().ok_or("Project requires an entry")?)];
    if let Some(dir) = p.output.take() {
        let out = std::path::absolute(base.join(dir)).map_err(|e| e.to_string())?;
        expanded.extend(["-odir".into(), out.to_string_lossy().into_owned()])
    }
    p.resolve_libraries(base);
    expanded.extend(p.compiler_args());
    expanded.extend(args);
    Ok((expanded, Some(path)))
}
