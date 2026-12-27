use super::*;

impl ExecCtx<'_> {
    pub(super) fn call_string_method(
        &mut self,
        s: &crate::value::Text,
        method: StringMethod,
        args: &[Value],
        span: &SourceSpan,
    ) -> Value {
        let text = |i: usize| text_arg(&args[i]);
        match method {
            StringMethod::AsBoolean => Value::Bool(s.eq_ignore_ascii_case("true")),
            StringMethod::Size => Value::int(s.units().count() as i64),
            StringMethod::Substring => {
                let len = s.units().count();
                let start = self.index_arg(&args[0], len + 1, span);
                let end = match args.get(1) {
                    Some(end) => self.index_arg(end, len + 1, span),
                    None => Some(len),
                };
                let (Some(start), Some(end)) = (start, end) else {
                    return Value::Unresolved;
                };
                if end < start {
                    return self.fail_code(
                        DiagnosticCode::IndexOutOfBounds,
                        format!("substring ends ({end}) before it starts ({start})"),
                        span,
                    );
                }
                self.text_units(s.units().skip(start).take(end - start).collect(), span)
            }
            StringMethod::CharAt => {
                let len = s.units().count();
                match self.index_arg(&args[0], len, span) {
                    Some(i) => {
                        Value::character(s.units().nth(i).unwrap_or_default(), self.memory.encoding)
                    }
                    None => Value::Unresolved,
                }
            }
            StringMethod::ToUpperCase => self.new_string(s.to_uppercase(), span),
            StringMethod::ToLowerCase => self.new_string(s.to_lowercase(), span),
            StringMethod::Trim => self.text(s.trim().to_string()),
            StringMethod::IndexOf => Value::int(
                s.find(text(0))
                    .map_or(-1, |byte_idx| s[..byte_idx].encode_utf16().count() as i64),
            ),
            StringMethod::Contains => Value::Bool(s.contains(text(0))),
            StringMethod::StartsWith => Value::Bool(s.starts_with(text(0))),
            StringMethod::EndsWith => Value::Bool(s.ends_with(text(0))),
            StringMethod::Replace => {
                let (from, to) = (text(0), text(1));
                let count = s.matches(from).count();
                let new_len =
                    (s.len() - count * from.len()).saturating_add(count.saturating_mul(to.len()));
                if new_len > MAX_STRING_LEN {
                    return self.string_too_long(span);
                }
                self.text(s.replace(from, to))
            }
            StringMethod::Split => {
                let delim = text(0);
                if s.matches(delim).count() >= MAX_LIST_SIZE {
                    return self.fail_code(
                        DiagnosticCode::ResourceLimit,
                        format!("List size exceeded limit ({MAX_LIST_SIZE})"),
                        span,
                    );
                }
                let parts = s.split(delim).map(Value::text).collect();
                self.new_list(parts)
            }
            StringMethod::AsNumber => {
                let base = args.first().map_or(Some(10), Value::as_i64).unwrap_or(0);
                if !(2..=36).contains(&base) {
                    return self.fail_code(
                        DiagnosticCode::InvalidNumber,
                        format!("Invalid radix {base} in asNumber (expected 2..=36)"),
                        span,
                    );
                }
                let trimmed = s.trim();
                let number = if base == 10 {
                    trimmed.parse::<f64>().ok()
                } else {
                    i64::from_str_radix(trimmed, base as u32)
                        .ok()
                        .map(|n| n as f64)
                };
                match number {
                    Some(n) => Value::Number(n),
                    None => self.fail_code(
                        DiagnosticCode::InvalidNumber,
                        format!("Not a valid number: '{trimmed}'"),
                        span,
                    ),
                }
            }
        }
    }
}
