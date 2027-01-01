//! Bounded script formatting, including cyclic lists.
use super::{Value, MAX_WALK_DEPTH};

const MAX_PRINT_BYTES: usize = 1024 * 1024;

fn double(n: f64) -> String {
    if n.is_infinite() {
        return if n.is_sign_negative() {
            "-Infinity"
        } else {
            "Infinity"
        }
        .into();
    }
    if n != 0.0 && n.is_finite() && !(0.001..10_000_000.0).contains(&n.abs()) {
        let scientific = format!("{n:E}");
        let (mantissa, _) = scientific.split_once('E').unwrap();
        // Java prints the closest round-tripping decimal with at least two
        // significant digits. Padding "5E-324" would lose the closer "4.9E-324".
        let digits = mantissa.split_once('.').map_or(1, |(_, tail)| tail.len());
        let rounded = format!("{n:.digits$E}");
        // At binary powers the interval can be asymmetric. Keep the shortest
        // round-trip spelling if rounding to even would cross its lower bound.
        return if rounded == scientific || rounded.parse::<f64>() == Ok(n) {
            rounded
        } else {
            scientific
        };
    }
    format!("{n:?}")
}

/// The digits of a whole number, without its sign, and where they start.
pub(super) fn digits(n: i32) -> ([u8; 10], usize) {
    let mut digits = [0; 10];
    let mut first = digits.len();
    let mut rest = n.unsigned_abs();
    while rest > 0 || first == digits.len() {
        first -= 1;
        digits[first] = b'0' + (rest % 10) as u8;
        rest /= 10;
    }
    (digits, first)
}

/// Like `write!`, but several times as fast.
pub(super) fn write_integer(out: &mut String, n: i32) {
    if n < 0 {
        out.push('-');
    }
    let (digits, first) = digits(n);
    out.extend(digits[first..].iter().map(|&digit| char::from(digit)));
}

pub(super) fn write_number(out: &mut String, n: f64) {
    let int = n as i32;
    if f64::from(int) == n {
        write_integer(out, int);
    } else {
        out.push_str(&double(n));
    }
}

impl Value {
    pub(crate) fn has_raw_units(&self) -> bool {
        match self {
            Self::Character { unit, .. } => (0xd800..=0xdfff).contains(unit),
            Self::String(s) => s.has_raw_units(),
            _ => false,
        }
    }
    pub(crate) fn script_units(&self) -> Result<Vec<u16>, String> {
        Ok(match self {
            Self::Character { unit, .. } => vec![*unit],
            Self::String(s) => s.units().collect(),
            _ => self.try_script_string()?.encode_utf16().collect(),
        })
    }

    /// The script language cannot stringify output handles, even through lists.
    /// Keep host display infallible for diagnostics and inspection.
    pub(crate) fn try_script_string(&self) -> Result<String, String> {
        let mut out = String::new();
        self.write_script_string(&mut out, 0, true)?;
        Ok(out)
    }
    pub fn to_script_string(&self) -> String {
        let mut out = String::new();
        let _ = self.write_script_string(&mut out, 0, false);
        out
    }

    fn write_script_string(
        &self,
        out: &mut String,
        depth: usize,
        checked: bool,
    ) -> Result<(), String> {
        if depth > MAX_WALK_DEPTH || (depth > 0 && out.len() > MAX_PRINT_BYTES) {
            out.push_str("...");
            return Ok(());
        }
        match self {
            Self::Vector(v) => out.push_str(&format!("({})", v.map(double).join(","))),
            Self::Matrix(m) => {
                let rows = m
                    .get()
                    .map(|row| format!("[{}]", row.map(double).join(",")));
                out.push_str(&format!("[{}]", rows.join(",")));
            }
            Self::Character { unit, .. } => {
                out.push(char::from_u32(u32::from(*unit)).unwrap_or(char::REPLACEMENT_CHARACTER))
            }
            Self::Number(n) => write_number(out, *n),
            Self::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Self::OutputFile(_) if checked => {
                return Err("Cannot convert an output file to text".into())
            }
            Self::OutputFile(s) => out.push_str(s),
            Self::String(s) => out.push_str(s),
            Self::Null => out.push_str("Null"),
            Self::Unresolved => out.push_str("<unresolved>"),
            Self::Forward(v) => v.write_script_string(out, depth, checked)?,
            Self::List(l) => match l.try_borrow() {
                Ok(items) => {
                    out.push('[');
                    for (i, item) in items.iter().enumerate() {
                        if i > 0 {
                            out.push(',');
                        }
                        if out.len() > MAX_PRINT_BYTES {
                            out.push_str("...");
                            break;
                        }
                        item.write_script_string(out, depth + 1, checked)?;
                    }
                    out.push(']');
                }
                Err(_) => out.push_str("[...]"),
            },
            Self::Hashtable(_) => out.push_str("Hashtable"),
            Self::CmdArg { arg_type, .. } => {
                let mode = crate::cpu::OperandType::from_script(*arg_type);
                out.push_str("Argument<");
                out.push_str(mode.display_name());
                out.push('>');
            }
            Self::Sid(s) => out.push_str(&format!("Sid({})", s.name)),
            Self::Binary(_) => out.push_str("Binary file"),
            Self::Picture(_) => out.push_str("Picture"),
            Self::ScopeRef(id, _) => out.push_str(&format!("<scope:{id}>")),
            Self::StructInstance(data) => out.push_str(&format!("{}-struct", data.name())),
        }
        Ok(())
    }
}

#[test]
fn whole_numbers_are_written_like_rust_does() {
    let powers = (0..10).map(|n| 10i32.pow(n));
    powers
        .flat_map(|n| [n - 1, n, n + 1, -n])
        .chain([0, i32::MIN, i32::MAX])
        .for_each(|n| {
            let mut out = String::from("x");
            write_integer(&mut out, n);
            assert_eq!(out, format!("x{n}"));
        });
}
