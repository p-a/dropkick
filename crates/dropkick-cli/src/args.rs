use std::path::Path;

use dropkick_core::AssembleOptions;

#[derive(Debug, Default)]
pub struct CliConfig {
    pub selection: dropkick_analysis::profile::Selection,
    pub config_files: Vec<std::path::PathBuf>,
    pub input_file: Option<String>,
    pub out_file: Option<String>,
    pub out_dir: Option<String>,
    pub bin_file: bool,
    pub mb_files: bool,
    pub no_output: bool,
    pub warnings_off: bool,
    pub report: Option<String>,
    pub log: Option<String>,
    pub replacements: Vec<(String, String)>,
    pub write_sym: bool,
    pub sym_dir: Option<String>,
    pub write_vs: bool,
    pub show_mem: bool,
    pub allow_exec_in_source: bool,
    pub watch: bool,
    pub plugin_specs: Vec<String>,
    pub options: AssembleOptions,
    pub u64_enabled: bool,
    pub u64_host: Option<String>,
    pub u64_password: Option<String>,
    pub u64_load_only: bool,
    pub u64_dma: bool,
    pub u64_reset: bool,
    pub u64_sid: Option<String>,
    pub show_help: bool,
}

pub fn print_usage() {
    eprintln!("dropkick - Native/WASM 6502/6510 cross-assembler (KickAssembler-compatible syntax)");
    eprintln!("Usage: dropkick <input.asm> [options]");
    eprintln!(
        "       dropkick [--project dropkick.json] [--profile name] [--target name] [options]"
    );
    eprintln!("       dropkick --u64 <host> --u64-reset | --u64-sid <file.sid>");
    eprintln!("       dropkick --version | --analyze");
    eprintln!("Options:");
    eprintln!("  --target <name>        Select a named project target before build options");
    eprintln!("  --analyze              Read a JSON analysis request on stdin");
    eprintln!("  --capabilities         Show protocol versions and engine source ID as JSON");
    eprintln!("  --build-report <file>  Write a versioned JSON build report");
    eprintln!("  --version              Show product and analysis protocol versions");
    eprintln!("  -o <file>              Output PRG/BIN file path");
    eprintln!("  -odir <dir>            Output directory");
    eprintln!("  -binfile               Emit raw binary (no 2-byte PRG load address)");
    eprintln!("  -mbfiles / -nooutput   Split by memory block name or suppress assembly files");
    eprintln!("  -noeval / -pseudoc3x   Parse only or allow legacy pseudocommand separators");
    eprintln!("  -warningsoff / -log <file>   Hide warnings or record build messages");
    eprintln!("  -replacefile <from> <to>     Substitute an input file");
    eprintln!("  -symbolfile            Write .sym symbol file");
    eprintln!("  -symbolfiledir <dir>   Write .sym symbol file into <dir>");
    eprintln!("  -vicesymbols           Write .vs VICE monitor labels");
    eprintln!("  -showmem               Print memory map");
    eprintln!("  --seed <integer>       Reproducible Java random() and shuffle() sequence");
    eprintln!("  --strict-kickass       Reject known extensions to KickAssembler 5.25");
    eprintln!("  :key=value             Set a cmdLineVars string");
    eprintln!("  -cfgfile <path>        Load build defaults relative to the source file");
    eprintln!("  -debugdump             Write C64 Debugger XML");
    eprintln!("  -dtv / -excludeillegal Select DTV or legal 6502 instructions");
    eprintln!("  -define <NAME>         Define preprocessor symbol");
    eprintln!("  -libdir <DIR>          Add library search directory");
    eprintln!("  -plugin <SPEC>         Register modifier plugin:");
    eprintln!("                           <file.wasm>");
    eprintln!("                           <Name>=<file.wasm>");
    eprintln!(
        "                           <Name>=<command>  (uses {{in}}/{{out}} or stdin->stdout)"
    );
    eprintln!("  --allow-exec-plugins   Allow '.plugin exec' declarations inside .asm files");
    eprintln!("  --watch                Rebuild (and redeploy if --u64 is set) on file changes");
    eprintln!("Ultimate 64 / 1541U-II+ options:");
    eprintln!("  --u64 [host[:port]]    Deploy PRG to Ultimate 64 via REST run_prg (or $U64_HOST)");
    eprintln!("  --u64-load             Use REST load_prg (DMA load without auto-run)");
    eprintln!(
        "  --u64-dma              Use legacy TCP port 64 DMA protocol (DMAJUMP/DMA, no password)"
    );
    eprintln!("  --u64-password <pw>    Send X-Password header (or set $U64_PASSWORD)");
    eprintln!(
        "  --u64-reset            Reset Ultimate 64 (PUT /v1/machine:reset), without a source file"
    );
    eprintln!("  --u64-sid <file.sid>   Play a .sid file (POST /v1/runners:sidplay), without a source file");
}

pub fn parse_args(args: &[String]) -> Result<CliConfig, String> {
    let mut cfg = CliConfig::default();
    let mut args = args.iter().peekable();
    while let Some(arg) = args.next() {
        let mut value = |allow_dash: bool| {
            args.next_if(|v| !v.is_empty() && (allow_dash || !v.starts_with('-')))
                .cloned()
                .ok_or_else(|| format!("Option '{arg}' needs a value"))
        };
        match arg.as_str() {
            "-h" | "--help" => {
                cfg.show_help = true;
                return Ok(cfg);
            }
            "-o" => cfg.out_file = Some(value(false)?),
            "-odir" => cfg.out_dir = Some(value(false)?),
            "-noeval" => cfg.options.parse_only = true,
            "-pseudoc3x" => cfg.options.pseudo_c3x = true,
            "-mbfiles" => cfg.mb_files = true,
            "-warningsoff" => cfg.warnings_off = true,
            "-nooutput" => cfg.no_output = true,
            "-log" => cfg.log = Some(value(false)?),
            "-replacefile" => cfg.replacements.push((value(false)?, value(false)?)),
            // 5.25 accepts these legacy switches but still zero-fills gaps and
            // allows blocks above the supplied address.
            "-fillbyte" | "-maxaddr" => {
                value(false)?;
            }
            "-binfile" => cfg.bin_file = true,
            "-debugdump" => cfg.options.debug_dump = true,
            "-dtv" => cfg.options.dtv = true,
            "-excludeillegal" => cfg.options.exclude_illegal = true,
            "-symbolfile" => cfg.write_sym = true,
            "-symbolfiledir" => {
                cfg.sym_dir = Some(value(false)?);
                cfg.write_sym = true;
            }
            "-vicesymbols" => cfg.write_vs = true,
            "-showmem" => cfg.show_mem = true,
            "--allow-exec-plugins" | "-allow-exec-plugins" => cfg.allow_exec_in_source = true,
            "--watch" | "-watch" => cfg.watch = true,
            "--u64" | "-u64" => {
                cfg.u64_enabled = true;
                cfg.u64_host = args.next_if(|v| is_host(v)).cloned().or(cfg.u64_host);
            }
            "--u64-load" | "-u64-load" => {
                cfg.u64_enabled = true;
                cfg.u64_load_only = true;
            }
            "--u64-dma" | "-u64-dma" => {
                cfg.u64_enabled = true;
                cfg.u64_dma = true;
            }
            "--u64-password" | "-u64-password" => cfg.u64_password = Some(value(true)?),
            "--u64-reset" | "-u64-reset" => cfg.u64_reset = true,
            "--u64-sid" | "-u64-sid" => cfg.u64_sid = Some(value(false)?),
            "--build-report" => cfg.report = Some(value(false)?),
            "--seed" => {
                cfg.options.seed = Some(
                    value(true)?
                        .parse()
                        .map_err(|_| "--seed requires a signed 64-bit integer")?,
                )
            }
            "--strict-kickass" => cfg.options.strict_kickass = true,
            arg if arg.starts_with(':') => {
                let (name, v) = arg[1..]
                    .split_once('=')
                    .filter(|(k, _)| !k.is_empty())
                    .ok_or("Expected :key=value")?;
                cfg.options.cmd_line_vars.push((name.into(), v.into()));
            }
            "-define" => cfg.options.defines.push(value(false)?),
            "-libdir" => cfg.options.lib_dirs.push(value(false)?),
            "-plugin" => cfg.plugin_specs.push(value(false)?),
            unknown if unknown.starts_with('-') => {
                return Err(format!("Unknown option '{unknown}'"));
            }
            file => {
                if let Some(first) = cfg.input_file.replace(file.to_string()) {
                    return Err(format!("More than one input file: '{first}' and '{file}'"));
                }
            }
        }
    }
    check_combinations(&cfg)?;
    Ok(cfg)
}

/// The host after `--u64` is optional, so `--u64 main.asm` must not swallow the source file.
fn is_host(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && !value.to_ascii_lowercase().ends_with(".asm")
        && !Path::new(value).is_file()
}

fn check_combinations(cfg: &CliConfig) -> Result<(), String> {
    let machine_command = cfg.u64_reset || cfg.u64_sid.is_some();
    let has_build_opts = cfg.out_file.is_some()
        || cfg.out_dir.is_some()
        || cfg.bin_file
        || cfg.mb_files
        || cfg.no_output
        || cfg.warnings_off
        || cfg.log.is_some()
        || !cfg.replacements.is_empty()
        || cfg.options.parse_only
        || cfg.options.pseudo_c3x
        || cfg.write_sym
        || cfg.write_vs
        || cfg.show_mem
        || cfg.allow_exec_in_source
        || cfg.watch
        || cfg.u64_load_only
        || cfg.u64_dma
        || !cfg.plugin_specs.is_empty()
        || cfg.options.dtv
        || cfg.options.exclude_illegal
        || cfg.options.debug_dump
        || cfg.options.seed.is_some()
        || cfg.options.strict_kickass
        || !cfg.options.cmd_line_vars.is_empty()
        || !cfg.options.defines.is_empty()
        || !cfg.options.lib_dirs.is_empty();
    let problem = if cfg.input_file.is_some() && machine_command {
        "--u64-reset and --u64-sid cannot be combined with a source file"
    } else if machine_command && has_build_opts {
        "--u64-reset and --u64-sid cannot be combined with assembly, --watch, --u64-load, or --u64-dma options"
    } else if cfg.input_file.is_none() && !machine_command {
        "No input file specified"
    } else if cfg.u64_dma && cfg.u64_password.is_some() {
        "--u64-dma cannot send a password; leave it out to use the REST API"
    } else if cfg.u64_password.is_some() && !cfg.u64_enabled && !machine_command {
        "--u64-password has no effect without --u64"
    } else if cfg.u64_enabled && (cfg.no_output || cfg.options.parse_only || cfg.mb_files) {
        "--u64 requires a single assembled output"
    } else if cfg.u64_enabled && cfg.bin_file && !machine_command {
        "-binfile cannot be combined with --u64, which needs a PRG with a load address"
    } else {
        return Ok(());
    };
    Err(problem.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Result<CliConfig, String> {
        let args: Vec<String> = line.split_whitespace().map(String::from).collect();
        parse_args(&args)
    }

    #[test]
    fn accepts_documented_options() {
        assert_eq!(
            parse("main.asm :x=a=b").unwrap().options.cmd_line_vars,
            [("x".into(), "a=b".into())]
        );
        let cfg = parse(
            "main.asm -o a.prg -odir out -symbolfiledir syms -vicesymbols -showmem \
             -define A -define B -libdir lib -plugin X=cat --allow-exec-plugins --watch",
        )
        .unwrap();
        assert_eq!(cfg.input_file.as_deref(), Some("main.asm"));
        assert_eq!(cfg.out_file.as_deref(), Some("a.prg"));
        assert!(cfg.write_sym && cfg.write_vs && cfg.show_mem && cfg.watch);
        assert_eq!(cfg.options.defines, ["A", "B"]);
        assert_eq!(cfg.plugin_specs, ["X=cat"]);
    }

    #[test]
    fn rejects_unknown_options_and_missing_values() {
        for line in [
            "main.asm -vicesymbol",
            "main.asm --wach",
            "main.asm -o",
            "main.asm -o -odir out",
            "main.asm -define",
            "main.asm other.asm",
            "",
            "-showmem",
        ] {
            assert!(parse(line).is_err(), "{line}");
        }
    }

    #[test]
    fn u64_host_is_optional() {
        let cfg = parse("--u64 main.asm").unwrap();
        assert_eq!(
            (cfg.u64_host, cfg.input_file.as_deref()),
            (None, Some("main.asm"))
        );
        let cfg = parse("main.asm --u64 192.168.1.64 --u64-password -h").unwrap();
        assert_eq!(cfg.u64_host.as_deref(), Some("192.168.1.64"));
        assert_eq!(cfg.u64_password.as_deref(), Some("-h"));
        assert!(!cfg.show_help);
        assert!(parse("--help").unwrap().show_help);
    }

    #[test]
    fn rejects_u64_options_that_would_be_ignored() {
        for line in [
            "main.asm --u64 host --u64-reset",
            "main.asm --u64 host --u64-sid a.sid",
            "main.asm --u64 host --u64-dma --u64-password pw",
            "main.asm --u64-password pw",
            "main.asm --u64 host -binfile",
            "--u64 host --u64-reset --u64-dma",
            "--u64 host --u64-reset --watch",
            "--u64 host --u64-sid a.sid -o out.prg",
        ] {
            assert!(parse(line).is_err(), "{line}");
        }
        assert!(parse("--u64 host --u64-reset").is_ok());
        assert!(parse("--u64-sid a.sid --u64-password pw").is_ok());
    }
}
