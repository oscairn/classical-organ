// SPDX-License-Identifier: AGPL-3.0-or-later
//! Four floats or four words, a lane each, that the processor works on together: written with NEON's own instructions,
//! since the compiler keeps a loop over four pipes scalar, and as plain arrays elsewhere. Every operation is one a scalar
//! has too, so both give the same bits.
use core::ops::{Add, Mul, Sub};

/// Pipes that go through the engine's loop together.
pub const LANES: usize = 4;

#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
mod arch {
    use core::arch::aarch64::*;
    pub type F = float32x4_t;
    pub type U = uint32x4_t;

    // SAFETY, of every block here: the build has NEON, and the types are 16 bytes on either side of a transmute.
    macro_rules! neon {
        ($($name:ident($($a:ident: $t:ty),*) -> $r:ty = $e:expr;)*) => {
            $(#[inline(always)]
            pub fn $name($($a: $t),*) -> $r {
                // SAFETY: as above
                #[allow(unused_unsafe)]
                unsafe { $e }
            })*
        };
    }
    neon! {
        f(x: [f32; 4]) -> F = core::mem::transmute::<[f32; 4], F>(x);
        floats(x: F) -> [f32; 4] = core::mem::transmute::<F, [f32; 4]>(x);
        u(x: [u32; 4]) -> U = core::mem::transmute::<[u32; 4], U>(x);
        words(x: U) -> [u32; 4] = core::mem::transmute::<U, [u32; 4]>(x);
        add(a: F, b: F) -> F = vaddq_f32(a, b);
        sub(a: F, b: F) -> F = vsubq_f32(a, b);
        mul(a: F, b: F) -> F = vmulq_f32(a, b);
        by(a: F, b: f32) -> F = vmulq_n_f32(a, b);
        plus(a: U, b: U) -> U = vaddq_u32(a, b);
        left(a: U, b: U) -> U = vshlq_u32(a, vreinterpretq_s32_u32(b));
        right(a: U, b: U) -> U = vshlq_u32(a, vnegq_s32(vreinterpretq_s32_u32(b)));
        float(a: U) -> F = vcvtq_f32_u32(a);
        signed(a: U) -> F = vcvtq_f32_s32(vreinterpretq_s32_u32(a));
        xorshift(a: U) -> U = {
            let a = veorq_u32(a, vshlq_n_u32::<13>(a));
            let a = veorq_u32(a, vshrq_n_u32::<17>(a));
            veorq_u32(a, vshlq_n_u32::<5>(a))
        };
        turn(r: [F; 4]) -> [F; 4] = {
            let [a, b, c, d] = [vtrn1q_f32(r[0], r[1]), vtrn2q_f32(r[0], r[1]), vtrn1q_f32(r[2], r[3]), vtrn2q_f32(r[2], r[3])]
                .map(|x| vreinterpretq_f64_f32(x));
            [vtrn1q_f64(a, c), vtrn1q_f64(b, d), vtrn2q_f64(a, c), vtrn2q_f64(b, d)].map(|x| vreinterpretq_f32_f64(x))
        };
        columns(r: [&[i16; 4]; 4]) -> [F; 4] = {
            let r = r.map(|r| vld1_s16(r.as_ptr()));
            let [a, b, c, d] = [vtrn1_s16(r[0], r[1]), vtrn2_s16(r[0], r[1]), vtrn1_s16(r[2], r[3]), vtrn2_s16(r[2], r[3])]
                .map(|x| vreinterpret_s32_s16(x));
            [vtrn1_s32(a, c), vtrn1_s32(b, d), vtrn2_s32(a, c), vtrn2_s32(b, d)]
                .map(|x| vcvtq_f32_s32(vmovl_s16(vreinterpret_s16_s32(x))))
        };
    }
}

#[cfg(not(all(target_arch = "aarch64", target_feature = "neon")))]
mod arch {
    use core::array::from_fn;
    pub type F = [f32; 4];
    pub type U = [u32; 4];

    macro_rules! plain {
        ($($name:ident($($a:ident: $t:ty),*) -> $r:ty = $e:expr;)*) => {
            $(#[inline(always)]
            pub fn $name($($a: $t),*) -> $r {
                $e
            })*
        };
    }
    plain! {
        f(x: [f32; 4]) -> F = x;
        floats(x: F) -> [f32; 4] = x;
        u(x: [u32; 4]) -> U = x;
        words(x: U) -> [u32; 4] = x;
        add(a: F, b: F) -> F = from_fn(|k| a[k] + b[k]);
        sub(a: F, b: F) -> F = from_fn(|k| a[k] - b[k]);
        mul(a: F, b: F) -> F = from_fn(|k| a[k] * b[k]);
        by(a: F, b: f32) -> F = a.map(|a| a * b);
        plus(a: U, b: U) -> U = from_fn(|k| a[k].wrapping_add(b[k]));
        left(a: U, b: U) -> U = from_fn(|k| a[k] << b[k]);
        right(a: U, b: U) -> U = from_fn(|k| a[k] >> b[k]);
        float(a: U) -> F = a.map(|a| a as f32);
        signed(a: U) -> F = a.map(|a| a as i32 as f32);
        xorshift(a: U) -> U = a.map(|a| {
            let a = a ^ a << 13;
            let a = a ^ a >> 17;
            a ^ a << 5
        });
        turn(r: [F; 4]) -> [F; 4] = from_fn(|j| from_fn(|k| r[k][j]));
        columns(r: [&[i16; 4]; 4]) -> [F; 4] = from_fn(|j| from_fn(|k| f32::from(r[k][j])));
    }
}

/// Four floats.
#[derive(Clone, Copy)]
pub struct Floats(arch::F);
/// Four words, which wrap.
#[derive(Clone, Copy)]
pub struct Words(arch::U);

impl Floats {
    #[inline(always)]
    pub fn new(x: [f32; LANES]) -> Self {
        Self(arch::f(x))
    }
    #[inline(always)]
    pub fn all(x: f32) -> Self {
        Self::new([x; LANES])
    }
    #[inline(always)]
    pub fn array(self) -> [f32; LANES] {
        arch::floats(self.0)
    }
}

impl Words {
    #[inline(always)]
    pub fn new(x: [u32; LANES]) -> Self {
        Self(arch::u(x))
    }
    #[inline(always)]
    pub fn array(self) -> [u32; LANES] {
        arch::words(self.0)
    }
    /// Each lane moved up by its lane of `by`, below 32.
    #[inline(always)]
    pub fn left(self, by: Self) -> Self {
        Self(arch::left(self.0, by.0))
    }
    /// Each lane moved down by its lane of `by`, below 32.
    #[inline(always)]
    pub fn right(self, by: Self) -> Self {
        Self(arch::right(self.0, by.0))
    }
    #[inline(always)]
    pub fn floats(self) -> Floats {
        Floats(arch::float(self.0))
    }
    /// As signed numbers.
    #[inline(always)]
    pub fn signed(self) -> Floats {
        Floats(arch::signed(self.0))
    }
    /// The next words of [`crate::Random`].
    #[inline(always)]
    pub fn xorshift(self) -> Self {
        Self(arch::xorshift(self.0))
    }
}

/// Four rows as four columns.
#[inline(always)]
pub fn turn(rows: [Floats; 4]) -> [Floats; 4] {
    arch::turn(rows.map(|r| r.0)).map(Floats)
}

/// Four rows of four frames, a lane's a row, as a frame of each lane a column.
#[inline(always)]
pub fn columns(rows: [&[i16; 4]; LANES]) -> [Floats; 4] {
    arch::columns(rows).map(Floats)
}

/// Asks the processor to bring what is at `at` into its cache, while the work goes on. Any address is fine.
#[inline(always)]
pub fn fetch(at: *const i16) {
    #[cfg(target_arch = "aarch64")]
    // SAFETY: a prefetch is a hint: it changes nothing a program sees, and never faults
    unsafe {
        core::arch::asm!("prfm pldl1keep, [{}]", in(reg) at, options(readonly, nostack, preserves_flags))
    };
    #[cfg(not(target_arch = "aarch64"))]
    let _ = at;
}

impl Add for Floats {
    type Output = Self;
    #[inline(always)]
    fn add(self, b: Self) -> Self {
        Self(arch::add(self.0, b.0))
    }
}
impl Sub for Floats {
    type Output = Self;
    #[inline(always)]
    fn sub(self, b: Self) -> Self {
        Self(arch::sub(self.0, b.0))
    }
}
impl Mul for Floats {
    type Output = Self;
    #[inline(always)]
    fn mul(self, b: Self) -> Self {
        Self(arch::mul(self.0, b.0))
    }
}
impl Mul<f32> for Floats {
    type Output = Self;
    #[inline(always)]
    fn mul(self, b: f32) -> Self {
        Self(arch::by(self.0, b))
    }
}
impl Add for Words {
    type Output = Self;
    #[inline(always)]
    fn add(self, b: Self) -> Self {
        Self(arch::plus(self.0, b.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_lane_does_as_a_scalar() {
        let (x, y) = ([1.5f32, -2.25, 1e-3, 7.0], [3.0f32, 0.1, -5.5, 0.7]);
        let (a, b) = (Floats::new(x), Floats::new(y));
        let each = |f: fn(f32, f32) -> f32| core::array::from_fn(|k| f(x[k], y[k]));
        assert_eq!((a + b).array(), each(|x, y| x + y));
        assert_eq!((a - b).array(), each(|x, y| x - y));
        assert_eq!((a * b).array(), each(|x, y| x * y));
        assert_eq!((a * 0.3).array(), x.map(|x| x * 0.3));
        let (w, n) = ([1u32, 0x8000_0001, 0xdead_beef, u32::MAX], [4u32, 10, 22, 28]);
        let (c, by) = (Words::new(w), Words::new(n));
        assert_eq!((c + by).array(), core::array::from_fn(|k| w[k].wrapping_add(n[k])));
        assert_eq!(c.left(by).array(), core::array::from_fn(|k| w[k] << n[k]));
        assert_eq!(c.right(by).array(), core::array::from_fn(|k| w[k] >> n[k]));
        assert_eq!(c.floats().array(), w.map(|w| w as f32));
        assert_eq!(c.signed().array(), w.map(|w| w as i32 as f32));
        assert_eq!(c.xorshift().array(), w.map(|w| crate::Random(w).bits()));
        let rows: [[i16; 4]; 4] = core::array::from_fn(|k| core::array::from_fn(|j| (10 * k + j) as i16 - 15));
        let turned: [[f32; 4]; 4] = core::array::from_fn(|j| core::array::from_fn(|k| f32::from(rows[k][j])));
        assert_eq!(columns(rows.each_ref()).map(Floats::array), turned);
        assert_eq!(turn(rows.map(|r| Floats::new(r.map(f32::from)))).map(Floats::array), turned);
    }
}
