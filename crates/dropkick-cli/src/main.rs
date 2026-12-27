mod args;
mod config;
mod files;
mod plugins;
mod report;
mod u64;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::thread;
use std::time::Duration;

use args::{parse_args, print_usage, CliConfig};
use dropkick_core::assembler::{assemble_with_listing, Listing};
use files::{confined_path, create_dir, write_outputs, HostFileProvider, Output};
use plugins::NativePluginHost;
use u64::{U64Mode, U64Target};

/// The diagnostics have been printed already.
const ASSEMBLY_FAILED: &str = "Assembly failed";
const WATCH_INTERVAL: Duration = Duration::from_millis(250);

fn resolve_u64_target(cfg: &CliConfig) -> Result<U64Target, String> {
    let host = cfg
        .u64_host
        .clone()
        .or_else(|| env::var("U64_HOST").ok().filter(|s| !s.trim().is_empty()))
        .ok_or_else(|| {
            "Ultimate 64 host not specified; pass --u64 <host[:port]> or set U64_HOST".to_string()
        })?;
    let password = cfg
        .u64_password
        .clone()
        .or_else(|| env::var("U64_PASSWORD").ok().filter(|s| !s.is_empty()));
    let mode = if cfg.u64_dma {
        U64Mode::TcpDma {
            auto_run: !cfg.u64_load_only,
        }
    } else if cfg.u64_load_only {
        U64Mode::RestLoad
    } else {
        U64Mode::RestRun
    };
    if cfg.u64_dma && password.is_some() {
        eprintln!("Warning: --u64-dma cannot send a password; U64_PASSWORD is not used");
    }
    Ok(U64Target {
        host,
        password,
        mode,
    })
}

fn run_build(cfg: &CliConfig, input: &str, vfs: &HostFileProvider) -> Result<(), String> {
    let u64_target = cfg
        .u64_enabled
        .then(|| resolve_u64_target(cfg))
        .transpose()?;
    for path in &cfg.config_files {
        vfs.track(&path.to_string_lossy());
    }
    let mut listing = cfg.report.as_ref().map(|_| Listing::new());
    if listing.is_some() {
        *vfs.hashes.borrow_mut() = Some(Default::default());
    }
    let mut plugin_host = NativePluginHost::new(cfg.allow_exec_in_source);
    for spec in &cfg.plugin_specs {
        plugin_host
            .register_cli_spec(spec, vfs)
            .map_err(|e| format!("Error loading plugin: {e}"))?;
    }

    let result =
        assemble_with_listing(input, vfs, &mut plugin_host, &cfg.options, listing.as_mut());

    let mut log = String::new();
    for line in &result.logs {
        if cfg.log.is_some() {
            log.push_str(line);
            log.push('\n');
        }
        println!("{line}");
    }

    for d in &result.diagnostics {
        if cfg.warnings_off && d.severity == dropkick_core::DiagnosticSeverity::Warning {
            continue;
        }
        if cfg.log.is_some() {
            log.push_str(&format!("{d}\n"));
        }
        eprintln!("{d}");
    }
    let mut outputs = Vec::new();
    if let Some(path) = &cfg.log {
        if cfg.show_mem && !result.has_errors() && !cfg.options.parse_only {
            log.push_str(&result.memory_map());
        }
        outputs.push(Output {
            path: path.into(),
            bytes: log.into_bytes(),
            optional: false,
        });
    }
    if result.has_errors() || cfg.no_output || cfg.options.parse_only {
        report::append(cfg, &result, listing.as_ref(), vfs, &mut outputs)?;
        write_outputs(&outputs, vfs)?;
        if cfg.show_mem && !result.has_errors() && !cfg.options.parse_only {
            print!("{}", result.memory_map());
        }
        if !result.has_errors() {
            return Ok(());
        }
        return Err(ASSEMBLY_FAILED.into());
    }

    let input_path = Path::new(input);
    let stem = input_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("out");
    let input_dir = input_path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let directory = |base: &Path, arg: &Option<String>| match arg {
        Some(dir) if cfg.options.strict_kickass => base.join(dir),
        Some(dir) => PathBuf::from(dir),
        None => base.to_path_buf(),
    };
    let base_dir = directory(input_dir, &cfg.out_dir);
    create_dir(&base_dir)?;

    // `.file [...]` / `.segmentdef ... [outPrg/outBin]` outputs
    outputs.extend(
        result
            .extra_files
            .iter()
            .map(|(name, bytes)| {
                Ok(Output {
                    path: confined_path(&base_dir, name)?,
                    bytes: bytes.clone(),
                    optional: false,
                })
            })
            .collect::<Result<Vec<_>, String>>()?,
    );

    // Default PRG/BIN, when `-o` was given, the Default segment has bytes, or nothing else is written
    let has_default_data = result.blocks.iter().any(|b| b.has_data());
    let ext = if cfg.bin_file { "bin" } else { "prg" };
    let out_path = cfg.out_file.as_ref().map(PathBuf::from);
    let vs_dir = out_path
        .as_ref()
        .and_then(|path| path.parent())
        .filter(|dir| !dir.as_os_str().is_empty())
        .map_or_else(
            || {
                out_path
                    .as_ref()
                    .map_or(base_dir.clone(), |_| PathBuf::from("."))
            },
            Path::to_path_buf,
        );
    if cfg.mb_files {
        create_dir(&vs_dir)?;
        let filename = out_path
            .as_deref()
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
            .map_or_else(|| format!("{stem}.{ext}"), str::to_owned);
        outputs.extend(files::block_outputs(
            &result.blocks,
            &vs_dir,
            &filename,
            cfg.bin_file,
        )?);
    } else if out_path.is_some() || result.emits_default(cfg.options.strict_kickass) {
        outputs.push(Output {
            path: match out_path.clone() {
                Some(path) => path,
                None => confined_path(&base_dir, &format!("{stem}.{ext}"))?,
            },
            bytes: if cfg.bin_file {
                result.bin_bytes()
            } else {
                result.prg_bytes()
            },
            optional: !has_default_data,
        });
    }
    if let Some(debug) = &result.debug_xml {
        let mut targets = result
            .prg_indices
            .iter()
            .map(|&i| confined_path(&base_dir, &result.extra_files[i].0))
            .collect::<Result<Vec<_>, _>>()?;
        if !cfg.mb_files && (has_default_data || result.extra_files.is_empty()) {
            targets.push(out_path.unwrap_or_else(|| base_dir.join(format!("{stem}.{ext}"))));
        }
        for name in targets {
            let dir = name
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            create_dir(dir)?;
            let dbg = name.with_extension("dbg");
            let path = confined_path(
                dir,
                dbg.file_name()
                    .and_then(|v| v.to_str())
                    .ok_or("Invalid debug filename")?,
            )?;
            outputs.push(Output {
                path,
                bytes: debug.as_bytes().to_vec(),
                optional: false,
            });
        }
    }
    if cfg.write_sym {
        let sym_dir = directory(&base_dir, &cfg.sym_dir);
        create_dir(&sym_dir)?;
        outputs.push(Output {
            path: confined_path(&sym_dir, &format!("{stem}.sym"))?,
            bytes: result.symbol_file().into_bytes(),
            optional: false,
        });
    }
    if cfg.write_vs {
        create_dir(&vs_dir)?;
        outputs.push(Output {
            path: confined_path(&vs_dir, &format!("{stem}.vs"))?,
            bytes: result.vice_symbols().into_bytes(),
            optional: false,
        });
    }
    report::append(cfg, &result, listing.as_ref(), vfs, &mut outputs)?;
    write_outputs(&outputs, vfs)?;

    if cfg.show_mem {
        print!("{}", result.memory_map());
    }

    if let Some(target) = &u64_target {
        let default_prg;
        let prg = if has_default_data {
            default_prg = result.prg_bytes();
            &default_prg
        } else {
            result
                .prg_indices
                .iter()
                .map(|&i| &result.extra_files[i].1)
                .find(|bytes| bytes.len() > 2)
                .ok_or("Cannot deploy without a non-empty PRG output")?
        };
        let status = u64::deploy_prg(target, prg)?;
        println!("{status}");
    }

    Ok(())
}

/// Build, then rebuild whenever a file that the last build used (or looked for) changes.
fn watch(initial: &CliConfig) -> ! {
    let mut next;
    let mut cfg = initial;
    loop {
        let input = cfg.input_file.as_deref().expect("watch requires input");
        let vfs = HostFileProvider::new(&cfg.replacements);
        vfs.track(input);
        if let Err(e) = run_build(cfg, input, &vfs) {
            eprintln!("{e}");
        }
        println!("Watching '{input}' for changes (Ctrl-C to stop)...");
        while !vfs.has_changes() {
            thread::sleep(WATCH_INTERVAL);
        }
        println!("--- Change detected, rebuilding '{input}' ---");
        loop {
            match config::expand(env::args().skip(1).collect()).and_then(
                |config::Expanded {
                     args,
                     files,
                     selection,
                 }| {
                    let mut refreshed = parse_args(&args)?;
                    if refreshed.input_file.is_none() {
                        return Err("Missing input".into());
                    }
                    refreshed.config_files = files;
                    refreshed.selection = selection;
                    Ok(refreshed)
                },
            ) {
                Ok(updated) => {
                    next = updated;
                    cfg = &next;
                    break;
                }
                Err(e) => {
                    eprintln!("Cannot reload configuration: {e}");
                    thread::sleep(Duration::from_secs(1));
                }
            }
        }
    }
}

/// Ultimate 64 commands that work without a source file (--u64-reset / --u64-sid).
fn run_machine_commands(cfg: &CliConfig) -> Result<(), String> {
    let target = resolve_u64_target(cfg)?;
    if cfg.u64_reset {
        println!("{}", u64::reset_machine(&target)?);
    }
    if let Some(path) = &cfg.u64_sid {
        let sid = fs::read(path).map_err(|e| format!("Could not read SID file '{path}': {e}"))?;
        println!("{}", u64::play_sid(&target, &sid)?);
    }
    Ok(())
}

fn run(cfg: &CliConfig) -> Result<(), String> {
    let Some(input) = &cfg.input_file else {
        return run_machine_commands(cfg);
    };
    if cfg.watch {
        watch(cfg);
    }
    run_build(cfg, input, &HostFileProvider::new(&cfg.replacements))
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args == ["--capabilities"] {
        println!("{}", dropkick_analysis::capabilities());
        return;
    }
    if args == ["--analyze"] {
        use std::io::Read;
        let req = serde_json::from_reader(std::io::stdin().lock().take(32 * 1024 * 1024));
        let bytes = req
            .and_then(|request| dropkick_analysis::request::run(&mut Default::default(), request))
            .unwrap_or_else(|e| {
                eprintln!("Invalid analysis request: {e}");
                process::exit(2)
            });
        println!("{}", String::from_utf8_lossy(&bytes));
        if serde_json::from_slice::<serde_json::Value>(&bytes).is_ok_and(|r| !r["error"].is_null())
        {
            process::exit(1)
        }
        return;
    }
    if args == ["--version"] {
        println!("{}", dropkick_analysis::TOOL_VERSION);
        return;
    }
    if args.is_empty() && !std::path::Path::new("dropkick.json").is_file() {
        print_usage();
        process::exit(1);
    }
    let config::Expanded {
        args,
        files: config_files,
        selection,
    } = config::expand(args).unwrap_or_else(|e| {
        eprintln!("Error: {e}");
        process::exit(1)
    });
    let mut cfg = match parse_args(&args) {
        Ok(cfg) if cfg.show_help => {
            print_usage();
            process::exit(0);
        }
        Ok(cfg) => cfg,
        Err(e) => {
            eprintln!("Error: {e}");
            process::exit(1);
        }
    };
    cfg.config_files = config_files;
    cfg.selection = selection;
    if let Err(e) = run(&cfg) {
        if e != ASSEMBLY_FAILED {
            eprintln!("Error: {e}");
        }
        process::exit(1);
    }
}
