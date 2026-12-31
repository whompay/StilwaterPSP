//! stilwater-psp s35 look35: f32 math for the Allegrex (PSP CPU: single precision FPU, no doubles). Stock libm computes
//! sinf / cosf / sincosf / tanf / hypotf / asinf in f64 (= software doubles, ~20 calls each) and sqrtf / floorf / .. with
//! integer bit loops; glam (every normalize, length, quaternion, rotation) and the game call them all the time.
//! Max error over +-8192 (checked against f64, 10 M samples): sin / cos 9.3e-8, asin 1.7e-7. Larger |x| = stock code.
use core::arch::asm;

#[inline(always)]
pub fn sqrtf(x: f32) -> f32 {
    let r: f32;
    unsafe { asm!("sqrt.s {0}, {1}", out(freg) r, in(freg) x, options(pure, nomem, nostack)) };
    r
}
#[inline(always)]
pub fn fabsf(x: f32) -> f32 {
    let r: f32;
    unsafe { asm!("abs.s {0}, {1}", out(freg) r, in(freg) x, options(pure, nomem, nostack)) };
    r
}
macro_rules! rnd {
    ($n:ident, $op:literal) => {
        #[inline(always)]
        pub fn $n(x: f32) -> f32 {
            if fabsf(x) < 8388608.0 {
                let r: f32;
                unsafe { asm!($op, "cvt.s.w {0}, {0}", out(freg) r, in(freg) x, options(pure, nomem, nostack)) };
                r
            } else {
                x // whole numbers, inf, NaN
            }
        }
    };
}
rnd!(floorf, "floor.w.s {0}, {1}");
rnd!(ceilf, "ceil.w.s {0}, {1}");
rnd!(truncf, "trunc.w.s {0}, {1}");
/// Half away from zero, like libm.
#[inline(always)]
pub fn roundf(x: f32) -> f32 {
    truncf(x + if x < 0.0 { -0.49999997 } else { 0.49999997 })
}

/// (quadrant, x - quadrant * pi/2)
#[inline(always)]
fn reduce(x: f32) -> (i32, f32) {
    let k = truncf(x * core::f32::consts::FRAC_2_PI + if x < 0.0 { -0.5 } else { 0.5 });
    let r = ((x - k * 1.5703125) - k * 4.837_513e-4) - k * 7.549_79e-8;
    (unsafe { k.to_int_unchecked::<i32>() }, r)
}
#[inline(always)]
fn ks(r: f32, z: f32) -> f32 {
    r + r * z * (-1.666_665_5e-1 + z * (8.332_161e-3 + z * -1.951_529_6e-4))
}
#[inline(always)]
fn kc(z: f32) -> f32 {
    1.0 - 0.5 * z + z * z * (4.166_664_6e-2 + z * (-1.388_731_6e-3 + z * 2.443_315_7e-5))
}
const LIM: f32 = 8192.0;

pub fn sinf(x: f32) -> f32 {
    if !(fabsf(x) < LIM) {
        return super::sinf::sinf(x);
    }
    let (q, r) = reduce(x);
    let z = r * r;
    let v = if q & 1 == 0 { ks(r, z) } else { kc(z) };
    if q & 2 == 0 { v } else { -v }
}
pub fn cosf(x: f32) -> f32 {
    if !(fabsf(x) < LIM) {
        return super::cosf::cosf(x);
    }
    let (q, r) = reduce(x);
    let z = r * r;
    let v = if q & 1 == 0 { kc(z) } else { ks(r, z) };
    if (q + 1) & 2 == 0 { v } else { -v }
}
pub fn sincosf(x: f32) -> (f32, f32) {
    if !(fabsf(x) < LIM) {
        return super::sincosf::sincosf(x);
    }
    let (q, r) = reduce(x);
    let z = r * r;
    let (s, c) = (ks(r, z), kc(z));
    match q & 3 {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}
pub fn tanf(x: f32) -> f32 {
    if !(fabsf(x) < LIM) {
        return super::tanf::tanf(x);
    }
    let (s, c) = sincosf(x);
    s / c
}
#[inline(always)]
pub fn hypotf(x: f32, y: f32) -> f32 {
    let (a, b) = (fabsf(x), fabsf(y));
    let m = if a > b { a } else { b };
    if m < 1.0e18 && m > 1.0e-15 {
        return sqrtf(x * x + y * y);
    }
    super::hypotf::hypotf(x, y)
}
pub fn asinf(x: f32) -> f32 {
    let a = fabsf(x);
    if !(a <= 1.0) {
        return super::asinf::asinf(x);
    }
    let big = a > 0.5;
    let (z, s) = if big {
        let z = 0.5 * (1.0 - a);
        (z, sqrtf(z))
    } else {
        (a * a, a)
    };
    let mut p = ((((4.216_32e-2 * z + 2.418_131_1e-2) * z + 4.547_002_6e-2) * z + 7.495_300_3e-2) * z + 1.666_675_2e-1) * z * s + s;
    if big {
        p = core::f32::consts::FRAC_PI_2 - (p + p);
    }
    if x < 0.0 { -p } else { p }
}
