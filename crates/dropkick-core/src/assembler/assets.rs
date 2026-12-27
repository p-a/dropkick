use super::*;

impl<'a> ExecCtx<'a> {
    /// PRG and SID inputs use the same load addresses in disks, files and segments.
    pub(super) fn imported_blocks(
        &mut self,
        files: &str,
        sid: bool,
        span: &SourceSpan,
    ) -> Vec<MemoryBlock> {
        let mut imports = Vec::new();
        for file in files.split(',') {
            let path = self.resolve_asset_path(file.trim());
            let Ok(mut data) = self.vfs.read_bytes(&path) else {
                self.error_code(
                    DiagnosticCode::FileRead,
                    format!("Cannot read '{path}'"),
                    span,
                );
                return imports;
            };
            let start = if sid {
                let Ok(sid) = crate::sid::SidData::parse(&data) else {
                    self.error_code(DiagnosticCode::FileRead, "Invalid SID", span);
                    return imports;
                };
                data = sid.data;
                sid.location
            } else if data.len() >= 2 {
                let pc = u16::from_le_bytes([data[0], data[1]]);
                data.drain(..2);
                pc
            } else {
                self.error_code(DiagnosticCode::FileRead, "Missing PRG address", span);
                return imports;
            };
            self.charge(data.len());
            if self.budget.fatal {
                return imports;
            }
            imports.push(MemoryBlock {
                name: path,
                start: start.into(),
                bytes: data,
                is_virtual: false,
                lines: Vec::new(),
                span: span.clone(),
            });
        }

        imports
    }

    pub(super) fn load_asset<T>(
        &self,
        path: &str,
        invalid: DiagnosticCode,
        decode: impl FnOnce(Vec<u8>) -> Result<T, String>,
    ) -> Result<T, (DiagnosticCode, String)> {
        let bytes = self
            .vfs
            .read_bytes(path)
            .map_err(|e| (DiagnosticCode::FileRead, e))?;
        decode(bytes).map_err(|e| (invalid, e))
    }

    pub(super) fn resolve_asset_path(&mut self, rel: &str) -> String {
        let key = (
            self.file_stack.last().cloned().unwrap_or_default(),
            rel.to_string(),
        );
        if let Some(known) = self.assets.paths.get(&key) {
            return known.clone();
        }
        let path = crate::vfs::resolve_input(
            self.vfs,
            self.file_stack.last().map(String::as_str),
            self.file_stack.first().map(String::as_str),
            &self.lib_dirs,
            rel,
        );
        self.charge_cache(rel.len() + key.0.len() + path.len());
        self.assets.paths.insert(key, path.clone());
        path
    }
}
