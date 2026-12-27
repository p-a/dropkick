use super::*;

impl ExecCtx<'_> {
    pub(super) fn load_sid(&mut self, file: &str, span: &SourceSpan) -> Value {
        let path = self.resolve_asset_path(file);
        if let Some(cached) = self.assets.sids.get(&path) {
            return Value::Sid(cached.clone());
        }
        match self.load_asset(&path, DiagnosticCode::InvalidSid, |b| SidData::parse(&b)) {
            Ok(sid) => {
                self.charge_cache(sid.data.len());
                let rc = Rc::new(sid);
                self.assets.sids.insert(path, rc.clone());
                Value::Sid(rc)
            }
            Err((code, e)) => self.fail_code(code, e, span),
        }
    }
}
