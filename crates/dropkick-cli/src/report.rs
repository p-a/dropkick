//! Opt-in JSON. No environment, command variable values, or plugin commands.
use super::{CliConfig, HostFileProvider, Output};
use dropkick_core::{assembler::Listing, AssembleResult, LineEntry};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
pub fn hash(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn lines(rows: &[LineEntry]) -> Vec<u32> {
    rows.iter()
        .flat_map(|r| [r.addr, r.len, r.file, r.line, r.call])
        .collect()
}
pub fn append(
    cfg: &CliConfig,
    result: &AssembleResult,
    listing: Option<&Listing>,
    vfs: &HostFileProvider,
    outputs: &mut Vec<Output>,
) -> Result<(), String> {
    let (Some(path), Some(listing)) = (&cfg.report, listing) else {
        return Ok(());
    };
    let opt = &cfg.options;
    let diagnostics:Vec<_>=result.diagnostics.iter().map(|d|json!({
 "message":d.message,"severity":if d.severity==dropkick_core::DiagnosticSeverity::Warning{"warning"}else{"error"},
 "file":d.span.file.as_ref(),"line":d.span.line,"column":d.span.col,"code":d.code.as_str()})).collect();
    let calls: Vec<_> = result
        .line_calls
        .iter()
        .flat_map(|c| [c.file, c.line, c.parent])
        .collect();
    let files: Vec<_> = result.line_files.iter().map(|f| f.as_ref()).collect();
    let tables: Vec<_> = std::iter::once(&result.lines)
        .chain(&result.file_lines)
        .map(|t| lines(t))
        .collect();
    let artifacts: Vec<Value> = outputs
        .iter()
        .filter(|o| {
            !o.optional
                || !outputs
                    .iter()
                    .any(|other| !other.optional && other.path == o.path)
        })
        .map(|o| json!({"path":o.path,"size":o.bytes.len(),"sha256":hash(&o.bytes)}))
        .collect();
    let named: Vec<_> = result
        .extra_files
        .iter()
        .map(|(name, data)| json!({"name":name,"size":data.len(),"sha256":hash(data)}))
        .collect();
    let default = result.prg_bytes();
    let report = json!({"version":1,"engine":dropkick_analysis::capabilities(),"ok":!result.has_errors(),
 "project":{"profile":cfg.selection.profile,"target":cfg.selection.target,"entry":cfg.input_file,"output":cfg.out_dir,"defines":opt.defines,"libDirs":opt.lib_dirs,"strictKickass":opt.strict_kickass,
 "seed":opt.seed.map(|i|i.to_string()),"dtv":opt.dtv,"excludeIllegal":opt.exclude_illegal},
 "log":result.logs.join("\n"),"inputs":*vfs.hashes.borrow(),"diagnostics":diagnostics,"artifacts":artifacts,"named":named,
 "default":{"size":default.len(),"sha256":hash(&default)},"symbols":result.symbols,"symText":result.symbol_file(),
 "lines":{"files":files,"calls":calls,"tables":tables},"snapshot":dropkick_analysis::listing::snapshot(listing)});
    outputs.push(Output {
        path: path.into(),
        bytes: serde_json::to_vec(&report).map_err(|e| e.to_string())?,
        optional: false,
    });
    Ok(())
}
