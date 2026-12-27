use super::*;

impl ExecCtx<'_> {
    pub(super) fn call_binary_method(
        &mut self,
        bin: &BinaryData,
        method: BinaryMethod,
        args: &[Value],
        span: &SourceSpan,
    ) -> Value {
        match method {
            BinaryMethod::Size => Value::int(bin.get_size() as i64),
            BinaryMethod::Signed | BinaryMethod::Unsigned => {
                let Some(i) = self.index_arg(&args[0], bin.get_size(), span) else {
                    return Value::Unresolved;
                };
                let b = bin.get_u8(i).unwrap_or(0);
                Value::int(if matches!(method, BinaryMethod::Signed) {
                    (b as i8) as i64
                } else {
                    b as i64
                })
            }
        }
    }
    // Template-generated accessors: `get<Name>()`, `get<Name>(i)`, `get<Name>Size()`
    pub(super) fn call_section(
        &mut self,
        bin: &BinaryData,
        method: &str,
        args: &[Value],
        span: &SourceSpan,
    ) -> Value {
        let section = method.strip_prefix("get").unwrap_or(method);
        if let Some((_, size)) = section.strip_suffix("Size").and_then(|n| bin.section(n)) {
            return Value::int(size as i64);
        }
        let (offset, size) = match bin.section(section) {
            Some((offset, size)) => (offset, size),
            None => {
                return self.fail_code(
                    DiagnosticCode::UnknownMethod,
                    format!("Unknown method '{method}' on binary file"),
                    span,
                )
            }
        };
        let first = Value::int(0);
        let Some(i) = self.index_arg(args.first().unwrap_or(&first), size, span) else {
            return Value::Unresolved;
        };
        match bin.bytes.get(offset + i) {
            Some(&b) => Value::int(b as i64),
            None => self.fail_code(
                DiagnosticCode::IndexOutOfBounds,
                format!("'{method}' reads past the end of the file"),
                span,
            ),
        }
    }

    pub(super) fn load_binary(&mut self, file: &str, tmpl: String, span: &SourceSpan) -> Value {
        let key = (self.resolve_asset_path(file), tmpl);
        if let Some(cached) = self.assets.binaries.get(&key) {
            return Value::Binary(cached.clone());
        }
        let loaded = self.load_asset(&key.0, DiagnosticCode::InvalidBinaryTemplate, |bytes| {
            if key.1.is_empty() {
                Ok(BinaryData::raw(bytes))
            } else {
                BinaryData::with_template(bytes, &key.1)
            }
        });
        match loaded {
            Ok(bin) => {
                self.charge_cache(bin.bytes.len() + key.1.len());
                let rc = Rc::new(bin);
                self.assets.binaries.insert(key, rc.clone());
                Value::Binary(rc)
            }
            Err((code, e)) => self.fail_code(code, e, span),
        }
    }
}
