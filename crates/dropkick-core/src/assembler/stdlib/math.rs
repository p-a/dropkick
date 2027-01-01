use super::*;

impl ExecCtx<'_> {
    pub(super) fn eval_math(
        &mut self,
        function: MathFunction,
        args: &[Value],
        span: &SourceSpan,
    ) -> Value {
        let num = |i: usize| args.get(i).and_then(|v| v.as_f64()).unwrap_or(0.0);
        match pure_math(function, num(0), num(1)) {
            Some(result) => Value::Number(result),
            None if matches!(function, MathFunction::Random) => {
                Value::Number(self.pass.random.fraction())
            }
            None => self.fail_code(DiagnosticCode::Arithmetic, "Modulo by zero", span),
        }
    }
}

/// The result of a function that depends on its arguments only. `None` for `random()` and
/// for modulo by zero.
pub(in crate::assembler) fn pure_math(function: MathFunction, a: f64, b: f64) -> Option<f64> {
    Some(match function {
        // Math library (matching Java java.lang.Math semantics)
        MathFunction::Random => return None,
        // Keep the same portable transcendental functions on native and
        // WASM. A one-ulp difference can change a whole emitted byte.
        MathFunction::Hypot => libm::hypot(a, b),
        MathFunction::IeeeRemainder => libm::remainder(a, b),
        MathFunction::Log1p => libm::log1p(a),
        MathFunction::Expm1 => libm::expm1(a),
        MathFunction::Cosh => libm::cosh(a),
        MathFunction::Sinh => libm::sinh(a),
        MathFunction::Tanh => libm::tanh(a),
        MathFunction::Sin => libm::sin(a),
        MathFunction::Cos => libm::cos(a),
        MathFunction::Tan => libm::tan(a),
        MathFunction::Asin => libm::asin(a),
        MathFunction::Acos => libm::acos(a),
        MathFunction::Atan => libm::atan(a),
        MathFunction::Atan2 => libm::atan2(a, b),
        MathFunction::Sqrt => a.sqrt(),
        MathFunction::AsmCommandSize => f64::from(crate::cpu::command_size(a as i32)),
        MathFunction::Cbrt => super::java_math::cbrt(a),
        MathFunction::Pow => {
            // Java specifies NaN for these cases even when the base is 1.
            if b.is_nan() || (a.abs() == 1.0 && b.is_infinite()) {
                f64::NAN
            } else {
                libm::pow(a, b)
            }
        }
        MathFunction::Exp => libm::exp(a),
        MathFunction::Log => super::java_math::log(a),
        MathFunction::Log10 => libm::log10(a),
        MathFunction::Abs => a.abs(),
        MathFunction::Floor => a.floor(),
        MathFunction::Ceil => a.ceil(),
        // Java Math.round(x) == floor(x + 0.5)
        MathFunction::Round => {
            (if a.fract() == -0.5 {
                a.ceil()
            } else {
                a.round()
            }) as i64 as f64
        }
        MathFunction::Min | MathFunction::Max if a.is_nan() || b.is_nan() => f64::NAN,
        MathFunction::Min | MathFunction::Max if a == 0.0 && b == 0.0 => {
            let (a, b) = (a.is_sign_negative(), b.is_sign_negative());
            let negative = if matches!(function, MathFunction::Min) {
                a || b
            } else {
                a && b
            };
            if negative {
                -0.0
            } else {
                0.0
            }
        }
        MathFunction::Min => a.min(b),
        MathFunction::Max => a.max(b),
        MathFunction::ToRadians => a.to_radians(),
        MathFunction::ToDegrees => a.to_degrees(),
        MathFunction::Mod if b as i64 == 0 => return None,
        MathFunction::Mod => (a as i64).wrapping_rem(b as i64) as f64,
        MathFunction::Signum if a == 0.0 => a,
        MathFunction::Signum => a.signum(),
    })
}
