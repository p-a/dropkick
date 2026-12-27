use super::*;

impl ExecCtx<'_> {
    pub(super) fn format_integer(&mut self, name: IntegerFormat, v: i64, width: i64) -> Value {
        let w = width.clamp(0, MAX_FORMAT_WIDTH as i64) as usize;
        self.text(match name {
            IntegerFormat::Decimal => format!("{v:w$}"),
            IntegerFormat::Octal => format!("{:0w$o}", v as u64),
            IntegerFormat::Hex => format!("{:0w$x}", v as u64),
            IntegerFormat::Binary => format!("{:0w$b}", v as u64),
        })
    }
}
