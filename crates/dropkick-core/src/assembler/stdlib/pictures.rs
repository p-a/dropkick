use super::*;

impl ExecCtx<'_> {
    pub(super) fn load_picture(
        &mut self,
        file: &str,
        palette: Option<&ListData>,
        span: &SourceSpan,
    ) -> Value {
        let palette = match palette {
            Some(list) => {
                let colors = list
                    .borrow()
                    .iter()
                    .map(|v| v.as_i64().map(|n| (n & 0xffffff) as u32))
                    .collect::<Option<Vec<_>>>();
                if colors.is_none() {
                    return self.fail_code(
                        DiagnosticCode::TypeMismatch,
                        "Picture colors must be numeric",
                        span,
                    );
                }
                colors
            }
            None => None,
        };
        let key = (self.resolve_asset_path(file), palette);
        if let Some(cached) = self.assets.pictures.get(&key) {
            return Value::Picture(cached.clone());
        }
        let loaded = self.load_asset(&key.0, DiagnosticCode::InvalidPicture, |b| {
            let palette = key.1.clone();
            PictureData::decode(&b, palette)
        });
        match loaded {
            Ok(pic) => {
                self.charge_cache(4 * (pic.pixels.len() + key.1.as_ref().map_or(0, Vec::len)));
                let rc = Rc::new(pic);
                self.assets.pictures.insert(key, rc.clone());
                Value::Picture(rc)
            }
            Err((code, e)) => self.fail_code(code, e, span),
        }
    }
}
