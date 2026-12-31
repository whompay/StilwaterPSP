#[allow(dead_code)]
pub trait FloatExt {
    fn atan2(self, x: f32) -> f32;
    fn ceil(self) -> f32;
    fn hypot(self, other: f32) -> f32;
    fn cos(self) -> f32;
    fn exp(self) -> f32;
    fn floor(self) -> f32;
    fn powf(self, exponent: f32) -> f32;
    fn powi(self, n: i32) -> f32; // s33 car33: desktop sr_ui.rs keys168
    fn rem_euclid(self, divisor: f32) -> f32;
    fn round(self) -> f32;
    fn sin(self) -> f32;
    fn sin_cos(self) -> (f32, f32);
    fn sqrt(self) -> f32;
    fn tan(self) -> f32;
    fn asin(self) -> f32;
}

impl FloatExt for f32 {
    fn atan2(self, x: f32) -> f32 {
        libm::atan2f(self, x)
    }
    fn ceil(self) -> f32 {
        libm::ceilf(self)
    }
    fn hypot(self, other: f32) -> f32 {
        libm::hypotf(self, other)
    }
    fn cos(self) -> f32 {
        libm::cosf(self)
    }
    fn exp(self) -> f32 {
        libm::expf(self)
    }
    fn floor(self) -> f32 {
        libm::floorf(self)
    }
    fn powf(self, exponent: f32) -> f32 {
        libm::powf(self, exponent)
    }
    fn powi(self, n: i32) -> f32 {
        let mut r = 1.0;
        for _ in 0..n.unsigned_abs() {
            r *= self;
        }
        if n < 0 { 1.0 / r } else { r }
    }
    fn rem_euclid(self, divisor: f32) -> f32 {
        let remainder = self % divisor;
        if remainder < 0.0 {
            remainder + divisor.abs()
        } else {
            remainder
        }
    }
    fn round(self) -> f32 {
        libm::roundf(self)
    }
    fn sin(self) -> f32 {
        libm::sinf(self)
    }
    fn sin_cos(self) -> (f32, f32) {
        libm::sincosf(self)
    }
    fn sqrt(self) -> f32 {
        // s18 perf18: Allegrex hardware sqrt.s (libm::sqrtf is a software bit loop on MIPS). Safe:
        // FPU traps are off in every thread (crash16, watchdog::fpu_safe); x < 0 gives NaN like libm.
        // s19 play19: cfg blocks (a cfg on the tail expression does not compile)
        #[cfg(target_os = "psp")]
        {
            if crate::world::PERF18_OLD {
                return libm::sqrtf(self);
            }
            let r: f32;
            unsafe { core::arch::asm!("sqrt.s {0}, {1}", out(freg) r, in(freg) self, options(pure, nomem, nostack)) };
            return r;
        }
        #[allow(unreachable_code)]
        libm::sqrtf(self)
    }
    fn tan(self) -> f32 {
        libm::tanf(self)
    }
    fn asin(self) -> f32 {
        libm::asinf(self)
    }
}
