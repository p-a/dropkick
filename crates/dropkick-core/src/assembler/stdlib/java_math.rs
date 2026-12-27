//! Preserve fdlibm's operation order where a final rounding step changes
//! emitted text. Adapted from Sun fdlibm e_log.c and s_cbrt.c.
//!
//! Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved.
//! Developed at SunSoft, a Sun Microsystems, Inc. business.
//! Permission to use, copy, modify, and distribute this
//! software is freely granted, provided that this notice
//! is preserved.

pub(super) fn cbrt(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    let magnitude = x.abs();
    // Dividing the exponent and leading fraction by three yields a five-bit
    // estimate. Normalize subnormals first, compensating for 2^54 in the bias.
    let (scaled, bias) = if magnitude.is_subnormal() {
        (magnitude * 18_014_398_509_481_984.0, 696_219_795)
    } else {
        (magnitude, 715_094_163)
    };
    let estimate = f64::from_bits(((scaled.to_bits() >> 32) / 3 + bias) << 32);
    let r = estimate * estimate / magnitude * estimate;
    let s = 19.0 / 35.0 + r;
    let refined =
        estimate * (5.0 / 14.0 + (45.0 / 28.0) / (s + 99.0 / 70.0 + (-864.0 / 1225.0) / s));
    // Round upward to 21 significant bits so t*t is exact. One symmetric
    // correction gives the final double, with no intermediate fused operations.
    let t = f64::from_bits(((refined.to_bits() >> 32) + 1) << 32);
    let quotient = magnitude / (t * t);
    let correction = (quotient - t) / (2.0 * t + quotient);
    (t + t * correction).copysign(x)
}

pub(super) fn log(x: f64) -> f64 {
    if !(x > 0.0 && x.is_finite()) {
        return libm::log(x);
    }
    // Normalize to the interval around 1 bounded by sqrt(1/2) and sqrt(2).
    let (scaled, bias) = if x.is_subnormal() {
        (x * 18_014_398_509_481_984.0, 54)
    } else {
        (x, 0)
    };
    let bits = scaled.to_bits();
    let fraction = bits & ((1u64 << 52) - 1);
    let high = (fraction >> 32) as u32;
    let shift = u64::from(high >= 0x6a09c);
    let k = (bits >> 52) as i32 - 1023 - bias + shift as i32;
    let f = f64::from_bits(fraction | ((1023 - shift) << 52)) - 1.0;
    let hi = f64::from(k) * f64::from_bits(0x3fe62e42fee00000);
    let lo = f64::from(k) * f64::from_bits(0x3dea39ef35793c76);
    if high == 0 || high >= 0xffffe {
        let residual = f * f * (0.5 - (1.0 / 3.0) * f);
        return hi - ((residual - lo) - f);
    }
    let s = f / (2.0 + f);
    let z = s * s;
    let w = z * z;
    let even = w * (0.3999999999940942 + w * (0.22222198432149784 + w * 0.15313837699209373));
    let odd = z
        * (0.6666666666666735
            + w * (0.2857142874366239 + w * (0.1818357216161805 + w * 0.14798198605116586)));
    let remainder = even + odd;
    if (0x6147a..=0x6b851).contains(&high) {
        let half = 0.5 * f * f;
        hi - ((half - (s * (half + remainder) + lo)) - f)
    } else {
        hi - ((s * (f - remainder) - lo) - f)
    }
}
