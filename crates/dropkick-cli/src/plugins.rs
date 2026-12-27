use std::collections::HashMap;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use dropkick_core::{FileProvider, ModifierInput, PluginHost, PluginSpec};
use dropkick_plugins::{Module, Sandbox, WASM_MAX_OUTPUT_BYTES};
static TEMP_SEQ: AtomicUsize = AtomicUsize::new(0);

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn create_private_temp_dir() -> Result<TempDirGuard, String> {
    let base = std::env::temp_dir();
    let pid = std::process::id();
    for _ in 0..16 {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let candidate = base.join(format!("dropkick_mod_{pid}_{nanos:x}_{seq}"));
        match fs::create_dir(&candidate) {
            Ok(()) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = fs::set_permissions(&candidate, fs::Permissions::from_mode(0o700));
                }
                return Ok(TempDirGuard(candidate));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Failed to create temp directory: {e}")),
        }
    }
    Err("Failed to create unique temp directory after multiple attempts".into())
}

enum RegisteredPlugin {
    Exec(String),
    Wasm(Module),
}

pub struct NativePluginHost {
    sandbox: Sandbox,
    plugins: HashMap<String, RegisteredPlugin>,
    allow_exec_in_source: bool,
}

impl Default for NativePluginHost {
    fn default() -> Self {
        Self::new(false)
    }
}

impl NativePluginHost {
    pub fn new(allow_exec_in_source: bool) -> Self {
        Self {
            sandbox: Sandbox::default(),
            plugins: HashMap::new(),
            allow_exec_in_source,
        }
    }

    /// Parse a CLI `-plugin` flag value (explicitly trusted by the user):
    /// - `path/to/plugin.wasm` (uses exported `dk_plugin_name` or file stem)
    /// - `Name=path/to/plugin.wasm` (WASM plugin registered as `Name`)
    /// - `Name=command ...` (external CLI plugin registered as `Name`)
    pub fn register_cli_spec(&mut self, raw: &str, vfs: &dyn FileProvider) -> Result<(), String> {
        if let Some((name, target)) = raw.split_once('=') {
            let name = name.trim();
            let target = target.trim();
            if name.is_empty() || target.is_empty() {
                return Err(format!("Invalid -plugin specification: '{raw}'"));
            }
            if target.ends_with(".wasm") && !target.contains(' ') {
                self.register_wasm_file(Some(name.to_string()), target, vfs)
            } else {
                self.plugins
                    .insert(name.to_string(), RegisteredPlugin::Exec(target.to_string()));
                Ok(())
            }
        } else {
            let target = raw.trim();
            if target.ends_with(".wasm") {
                self.register_wasm_file(None, target, vfs)
            } else {
                Err(format!(
                    "CLI -plugin '{raw}' must be either '<file>.wasm' or '<Name>=<command or file.wasm>'"
                ))
            }
        }
    }

    fn register_wasm_file(
        &mut self,
        explicit_name: Option<String>,
        path: &str,
        vfs: &dyn FileProvider,
    ) -> Result<(), String> {
        let bytes = vfs.read_bytes(path)?;
        let module = self
            .sandbox
            .compile(&bytes)
            .map_err(|e| format!("Failed to compile WASM plugin '{path}': {e}"))?;

        let name = match explicit_name {
            Some(n) if !n.is_empty() => n,
            _ => self
                .sandbox
                .probe_wasm_name(&module)
                .or_else(|| {
                    Path::new(path)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .map(|s| s.to_string())
                })
                .ok_or_else(|| format!("Could not determine plugin name for '{path}'"))?,
        };

        self.plugins.insert(name, RegisteredPlugin::Wasm(module));
        Ok(())
    }

    fn run_exec(&self, template: &str, input: &ModifierInput<'_>) -> Result<Vec<u8>, String> {
        let args: Vec<String> = input.args.iter().map(|a| a.to_arg_string()).collect();
        let tokens = parse_template(template)
            .map_err(|e| format!("Command of plugin '{}': {e}", input.name))?;
        let uses_files = tokens
            .iter()
            .any(|t| matches!(t, Token::Input | Token::Output));
        let uses_args = tokens
            .iter()
            .any(|t| matches!(t, Token::Arg(_) | Token::Args));

        let tmp_dir = uses_files.then(create_private_temp_dir).transpose()?;
        let tmp_path = |name: &str| {
            tmp_dir
                .as_ref()
                .map(|dir| dir.0.join(name))
                .unwrap_or_default()
        };
        let in_path = tmp_path("input.bin");
        let out_path = tmp_path("output.bin");

        let quoted_args = args.iter().map(|a| shell_quote(a)).collect::<Vec<_>>();
        let mut command = tokens
            .iter()
            .map(|token| {
                Ok(match token {
                    Token::Text(text) => text.to_string(),
                    Token::Address => format!("{:04x}", input.start_addr),
                    Token::AddressDecimal => input.start_addr.to_string(),
                    Token::Input => shell_quote(&in_path.to_string_lossy()),
                    Token::Output => shell_quote(&out_path.to_string_lossy()),
                    Token::Args => quoted_args.join(" "),
                    Token::Arg(index) => quoted_args.get(*index).cloned().ok_or_else(|| {
                        format!(
                            "Command of plugin '{}' uses {{arg{index}}}, but .modify has {} argument(s)",
                            input.name,
                            args.len()
                        )
                    })?,
                })
            })
            .collect::<Result<String, String>>()?;
        if !uses_files && !uses_args {
            quoted_args
                .iter()
                .for_each(|arg| command.push_str(&format!(" {arg}")));
        }

        if uses_files {
            fs::write(&in_path, input.bytes)
                .map_err(|e| format!("Failed to write temp input for '{}': {e}", input.name))?;
        }
        let mut shell = Command::new("sh");
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut shell, 0);
        let mut child = shell
            .env_remove("U64_PASSWORD")
            .arg("-c")
            .arg(&command)
            .env("DROPKICK_ADDR", format!("{:04x}", input.start_addr))
            .env("DROPKICK_MODIFIER", input.name)
            .env("DROPKICK_ARGS", args.join("\n"))
            .stdin(if uses_files {
                Stdio::null()
            } else {
                Stdio::piped()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Failed to run plugin '{}': {e}", input.name))?;

        // Write from another thread: the command may produce output before it has read everything
        let stdin = child.stdin.take();
        let data = stdin.as_ref().map(|_| input.bytes.to_vec());
        let writer = thread::spawn(move || match (stdin, data) {
            (Some(mut pipe), Some(bytes)) => pipe.write_all(&bytes),
            _ => Ok(()),
        });
        let output = wait_for_plugin(
            &mut child,
            &writer,
            uses_files.then_some(out_path.as_path()),
        );
        let output =
            output.map_err(|e| format!("Plugin '{}' failed while running: {e}", input.name))?;
        if !output.status.success() {
            return Err(format!(
                "Plugin '{}' exited with {}: {}",
                input.name,
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        match writer.join() {
            // A command is allowed to stop reading early
            Ok(Err(e)) if e.kind() != ErrorKind::BrokenPipe => {
                return Err(format!("Failed to write stdin to '{}': {e}", input.name));
            }
            Err(_) => return Err(format!("Failed to write stdin to '{}'", input.name)),
            _ => {}
        }
        if uses_files {
            use std::io::Read;
            let file = fs::File::open(&out_path)
                .map_err(|e| format!("Plugin '{}' did not produce output file: {e}", input.name))?;
            let mut bytes = Vec::new();
            file.take((WASM_MAX_OUTPUT_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            if bytes.len() > WASM_MAX_OUTPUT_BYTES {
                return Err("Plugin output limit".into());
            }
            Ok(bytes)
        } else {
            Ok(output.stdout)
        }
    }
}

/// Part of an exec plugin command.
#[derive(Debug, PartialEq)]
enum Token<'a> {
    Text(&'a str),
    Input,
    Output,
    Address,
    AddressDecimal,
    Args,
    Arg(usize),
}

/// Split a command into text and placeholders in one pass, so that a placeholder inside an
/// inserted value is never replaced. Other uses of braces are left to the shell.
fn parse_template(template: &str) -> Result<Vec<Token<'_>>, String> {
    let mut tokens = Vec::new();
    let mut text_start = 0;
    let mut quote = None;
    let mut pos = 0;
    let bytes = template.as_bytes();
    while pos < bytes.len() {
        match (bytes[pos], quote) {
            (b'\\', None | Some(b'"')) => pos += 1,
            (c @ (b'\'' | b'"'), None) => quote = Some(c),
            (c, Some(q)) if c == q => quote = None,
            (b'{', _) => {
                let end = template[pos..].find('}').map(|len| pos + len);
                let found = end.and_then(|end| Some((end, placeholder(&template[pos + 1..end])?)));
                if let Some((end, token)) = found {
                    let name = &template[pos..=end];
                    // The inserted value brings its own quotes, which would end these
                    if quote.is_some() && !matches!(token, Token::Address | Token::AddressDecimal) {
                        return Err(format!("{name} must not be inside quotes"));
                    }
                    tokens.push(Token::Text(&template[text_start..pos]));
                    tokens.push(token);
                    pos = end;
                    text_start = end + 1;
                }
            }
            _ => {}
        }
        pos += 1;
    }
    tokens.push(Token::Text(&template[text_start..]));
    Ok(tokens)
}

fn placeholder(name: &str) -> Option<Token<'static>> {
    Some(match name {
        "in" => Token::Input,
        "out" => Token::Output,
        "addr" => Token::Address,
        "addr_dec" => Token::AddressDecimal,
        "args" => Token::Args,
        _ => {
            let index = name.strip_prefix("arg")?;
            if !index.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Token::Arg(index.parse().ok()?)
        }
    })
}

impl PluginHost for NativePluginHost {
    fn register_plugin(&mut self, spec: &PluginSpec, vfs: &dyn FileProvider) -> Result<(), String> {
        match spec {
            PluginSpec::Wasm { name, path } => self.register_wasm_file(name.clone(), path, vfs),
            PluginSpec::Exec { name, command } => {
                if !self.allow_exec_in_source {
                    return Err(format!(
                        "Refusing '.plugin exec {name}' from source file for security; pass -plugin '{name}=...' on the CLI or pass --allow-exec-plugins to opt in"
                    ));
                }
                if name.is_empty() {
                    return Err("Exec plugin requires a name".into());
                }
                self.plugins
                    .insert(name.clone(), RegisteredPlugin::Exec(command.clone()));
                Ok(())
            }
        }
    }

    fn run_modifier(&self, input: &ModifierInput<'_>) -> Result<Vec<u8>, String> {
        match self.plugins.get(input.name) {
            Some(RegisteredPlugin::Wasm(module)) => self.sandbox.run_wasm(module, input),
            Some(RegisteredPlugin::Exec(cmd)) => self.run_exec(cmd, input),
            None => Err(format!("Unknown modifier plugin '{}'", input.name)),
        }
    }
}

fn shell_quote(s: &str) -> String {
    if s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-' | b':' | b'='))
        && !s.is_empty()
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use dropkick_core::ModifierArg;

    fn run(command: &str, bytes: &[u8], args: &[&str]) -> Result<Vec<u8>, String> {
        let args: Vec<ModifierArg> = args
            .iter()
            .map(|a| ModifierArg::String(a.to_string()))
            .collect();
        let input = ModifierInput {
            name: "Test",
            args: &args,
            start_addr: 0x1000,
            bytes,
            blocks: &[],
        };
        NativePluginHost::new(false).run_exec(command, &input)
    }

    #[test]
    fn placeholders_in_arguments_are_not_expanded() {
        let evil = ["{arg1}", "; echo injected; ", "{in}{out}{args}{addr}"];
        let out = run(
            "printf '%s|' {arg0} {arg1} {args} {addr} {addr_dec}",
            b"",
            &evil,
        )
        .unwrap();
        let expected = "{arg1}|; echo injected; |{arg1}|; echo injected; |\
                        {in}{out}{args}{addr}|1000|4096|";
        assert_eq!(String::from_utf8(out).unwrap(), expected);
    }

    #[test]
    fn quoted_placeholders_and_missing_arguments_are_errors() {
        assert!(run("echo '{arg0}'", b"", &["x"]).is_err());
        assert!(run("echo \"{in}\"", b"", &[]).is_err());
        assert!(run("echo {arg1}", b"", &["x"]).is_err());
        assert_eq!(
            run("echo '{addr}' {x} \\'{arg0}", b"", &["z"]).unwrap(),
            b"1000 {x} 'z\n"
        );
    }

    #[test]
    fn oversize_output_is_not_a_timeout() {
        for command in [
            "head -c 16777217 /dev/zero; sleep 2",
            "head -c 16777217 /dev/zero > {out}; sleep 2",
        ] {
            assert!(run(command, b"", &[]).unwrap_err().contains("output limit"));
        }
    }

    #[test]
    fn files_and_pipes_handle_large_data() {
        let data: Vec<u8> = (0..1_000_000u32).map(|i| i as u8).collect();
        assert_eq!(run("cat", &data, &[]).unwrap(), data);
        assert_eq!(run("cat {in} > {out}", &data, &[]).unwrap(), data);
        assert_eq!(run("head -c 3", &data, &[]).unwrap(), [0, 1, 2]);
        assert!(run("cat > /dev/null; exit 3", &data, &[]).is_err());
    }
}

fn stop_plugin(child: &mut std::process::Child) {
    #[cfg(unix)]
    // SAFETY: this live child owns a separate process group.
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        let _ = Command::new(PathBuf::from(root).join("System32/taskkill.exe"))
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .output();
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn wait_for_plugin(
    child: &mut std::process::Child,
    writer: &thread::JoinHandle<std::io::Result<()>>,
    file: Option<&Path>,
) -> std::io::Result<std::process::Output> {
    use std::io::Read;
    use std::sync::{atomic::AtomicBool, Arc};
    let timeout = std::env::var("DROPKICK_PLUGIN_TIMEOUT_MS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(30000)
        .clamp(1, 3600000);
    let start = std::time::Instant::now();
    let overflow = Arc::new(AtomicBool::new(false));
    // Owned pipes let a timeout return even if a descendant retained a handle.
    let reader = |stream: Box<dyn Read + Send>| {
        let overflow = overflow.clone();
        thread::spawn(move || {
            let mut bytes = Vec::new();
            stream
                .take((WASM_MAX_OUTPUT_BYTES + 1) as u64)
                .read_to_end(&mut bytes)?;
            if bytes.len() > WASM_MAX_OUTPUT_BYTES {
                overflow.store(true, Ordering::Release);
            }
            Ok::<_, std::io::Error>(bytes)
        })
    };
    let stdout = reader(Box::new(child.stdout.take().unwrap()));
    let stderr = reader(Box::new(child.stderr.take().unwrap()));
    loop {
        let done = stdout.is_finished() && stderr.is_finished() && writer.is_finished();
        if overflow.load(Ordering::Acquire)
            || file
                .and_then(|p| p.metadata().ok())
                .is_some_and(|m| m.len() > WASM_MAX_OUTPUT_BYTES as u64)
        {
            stop_plugin(child);
            return Err(std::io::Error::other("Plugin output limit"));
        }
        if done {
            if let Some(status) = child.try_wait()? {
                let collect = |t: thread::JoinHandle<std::io::Result<Vec<u8>>>| {
                    t.join()
                        .map_err(|_| std::io::Error::other("Plugin pipe failed"))?
                };
                return Ok(std::process::Output {
                    status,
                    stdout: collect(stdout)?,
                    stderr: collect(stderr)?,
                });
            }
        }
        if start.elapsed().as_millis() >= u128::from(timeout) {
            stop_plugin(child);
            return Err(std::io::Error::new(ErrorKind::TimedOut, "Plugin timeout"));
        }
        thread::sleep(std::time::Duration::from_millis(5));
    }
}
