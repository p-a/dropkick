use super::*;

impl ExecCtx<'_> {
    pub(super) fn eval_math(
        &mut self,
        name: MathFunction,
        args: &[Value],
        span: &SourceSpan,
    ) -> Value {
        let num = |i: usize| args.get(i).and_then(|v| v.as_f64()).unwrap_or(0.0);
        match name {
            // Math library (matching Java java.lang.Math semantics)
            MathFunction::Random => Value::Number(self.pass.random.fraction()),
            // Keep the same portable transcendental functions on native and
            // WASM. A one-ulp difference can change a whole emitted byte.
            MathFunction::Hypot => Value::Number(libm::hypot(num(0), num(1))),
            MathFunction::IeeeRemainder => Value::Number(libm::remainder(num(0), num(1))),
            MathFunction::Log1p => Value::Number(libm::log1p(num(0))),
            MathFunction::Expm1 => Value::Number(libm::expm1(num(0))),
            MathFunction::Cosh => Value::Number(libm::cosh(num(0))),
            MathFunction::Sinh => Value::Number(libm::sinh(num(0))),
            MathFunction::Tanh => Value::Number(libm::tanh(num(0))),
            MathFunction::Sin => Value::Number(libm::sin(num(0))),
            MathFunction::Cos => Value::Number(libm::cos(num(0))),
            MathFunction::Tan => Value::Number(libm::tan(num(0))),
            MathFunction::Asin => Value::Number(libm::asin(num(0))),
            MathFunction::Acos => Value::Number(libm::acos(num(0))),
            MathFunction::Atan => Value::Number(libm::atan(num(0))),
            MathFunction::Atan2 => Value::Number(libm::atan2(num(0), num(1))),
            MathFunction::Sqrt => Value::Number(num(0).sqrt()),
            MathFunction::AsmCommandSize => {
                Value::Number(crate::cpu::command_size(num(0) as i32) as f64)
            }
            MathFunction::Cbrt => Value::Number(super::java_math::cbrt(num(0))),
            MathFunction::Pow => {
                let (base, exponent) = (num(0), num(1));
                // Java specifies NaN for these cases even when the base is 1.
                Value::Number(
                    if exponent.is_nan() || (base.abs() == 1.0 && exponent.is_infinite()) {
                        f64::NAN
                    } else {
                        libm::pow(base, exponent)
                    },
                )
            }
            MathFunction::Exp => Value::Number(libm::exp(num(0))),
            MathFunction::Log => Value::Number(super::java_math::log(num(0))),
            MathFunction::Log10 => Value::Number(libm::log10(num(0))),
            MathFunction::Abs => Value::Number(num(0).abs()),
            MathFunction::Floor => Value::Number(num(0).floor()),
            MathFunction::Ceil => Value::Number(num(0).ceil()),
            // Java Math.round(x) == floor(x + 0.5)
            MathFunction::Round => Value::int(if num(0).fract() == -0.5 {
                num(0).ceil()
            } else {
                num(0).round()
            } as i64),
            MathFunction::Min | MathFunction::Max if num(0).is_nan() || num(1).is_nan() => {
                Value::Number(f64::NAN)
            }
            MathFunction::Min | MathFunction::Max if num(0) == 0.0 && num(1) == 0.0 => {
                let (a, b) = (num(0).is_sign_negative(), num(1).is_sign_negative());
                let negative = if matches!(name, MathFunction::Min) {
                    a || b
                } else {
                    a && b
                };
                Value::Number(if negative { -0.0 } else { 0.0 })
            }
            MathFunction::Min => Value::Number(num(0).min(num(1))),
            MathFunction::Max => Value::Number(num(0).max(num(1))),
            MathFunction::ToRadians => Value::Number(num(0).to_radians()),
            MathFunction::ToDegrees => Value::Number(num(0).to_degrees()),
            MathFunction::Mod if num(1) as i64 == 0 => {
                self.fail_code(DiagnosticCode::Arithmetic, "Modulo by zero", span)
            }
            MathFunction::Mod => Value::int((num(0) as i64).wrapping_rem(num(1) as i64)),
            MathFunction::Signum if num(0) == 0.0 => Value::Number(num(0)),
            MathFunction::Signum => Value::Number(num(0).signum()),
        }
    }
}
