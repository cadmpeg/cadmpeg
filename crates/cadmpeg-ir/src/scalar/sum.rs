// SPDX-License-Identifier: Apache-2.0
//! Finite sums with an exact-product fallback for floating-point range loss.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::scalar::{FiniteReal, NonZeroReal};

#[inline]
pub(crate) fn finite_dot<const N: usize>(
    coefficients: [f64; N],
    components: [f64; N],
) -> Result<FiniteReal, f64> {
    match plain_dot(coefficients, components) {
        Some(value) => Ok(value),
        None => finite_dot_slow(coefficients, components),
    }
}

#[inline]
pub(crate) fn plain_dot<const N: usize>(
    coefficients: [f64; N],
    components: [f64; N],
) -> Option<FiniteReal> {
    let products = std::array::from_fn(|index| coefficients[index] * components[index]);
    let (sum, scale) = plain_sum(coefficients, components, products)?;
    (sum.get().abs() >= scale * f64::EPSILON).then_some(sum)
}

#[cold]
#[inline(never)]
fn finite_dot_slow<const N: usize>(
    coefficients: [f64; N],
    components: [f64; N],
) -> Result<FiniteReal, f64> {
    let products = std::array::from_fn(|index| coefficients[index] * components[index]);
    if let Some(value) = fast_dot(coefficients, components, products) {
        return Ok(value);
    }
    let plain = || {
        products
            .into_iter()
            .reduce(|sum, product| sum + product)
            .unwrap_or(0.0)
    };
    if coefficients
        .iter()
        .chain(&components)
        .any(|value| !value.is_finite())
    {
        return Err(plain());
    }
    let mut sum = ExactSignedSum::default();
    for (coefficient, component) in coefficients.into_iter().zip(components) {
        sum.add_product(coefficient, component);
    }
    sum.finite_sum().ok_or_else(plain)
}

const MIN_SIGNIFICAND_EXPONENT: i32 = -1074;

const EXACT_PRODUCT_EXPONENT: i32 = 4 * MIN_SIGNIFICAND_EXPONENT - 64;
const EXACT_SUM_WORDS: usize = 138;
const EXACT_SUM_WORDS_I32: i32 = 138;
const SMALL_SUM_WORDS: usize = 8;
const SUBNORMAL_UNIT_BIT: usize = 3286;

#[derive(Clone)]
struct WideWords {
    positive: [u64; EXACT_SUM_WORDS],
    negative: [u64; EXACT_SUM_WORDS],
}

#[derive(Clone)]
enum Accumulator {
    Empty,
    Small {
        base: usize,
        positive: [u64; SMALL_SUM_WORDS],
        negative: [u64; SMALL_SUM_WORDS],
    },
    Wide(Box<WideWords>),
}

#[derive(Clone, Copy)]
struct Words<'a> {
    base: usize,
    slice: &'a [u64],
}

impl Words<'_> {
    const EMPTY: Self = Self {
        base: 0,
        slice: &[],
    };

    #[cfg(test)]
    fn full(words: &[u64; EXACT_SUM_WORDS]) -> Words<'_> {
        Words {
            base: 0,
            slice: words,
        }
    }

    fn get(self, index: usize) -> u64 {
        index
            .checked_sub(self.base)
            .and_then(|offset| self.slice.get(offset))
            .copied()
            .unwrap_or(0)
    }
}

#[derive(Clone)]
pub(crate) struct ExactSignedSum {
    storage: Accumulator,
    window: Window,
    invalid: bool,
}

impl Default for ExactSignedSum {
    fn default() -> Self {
        Self {
            storage: Accumulator::Empty,
            window: Window::EMPTY,
            invalid: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Window {
    low: usize,
    high: usize,
}

impl Window {
    const EMPTY: Self = Self {
        low: EXACT_SUM_WORDS,
        high: 0,
    };

    fn include(&mut self, low: usize, high: usize) {
        self.low = self.low.min(low);
        self.high = self.high.max(high);
    }

    fn words(self) -> std::ops::Range<usize> {
        self.low..self.high.max(self.low)
    }
}

// resource-cap: MAX_BIASED_SIGNIFICAND_EXPONENT = N
const MAX_BIASED_SIGNIFICAND_EXPONENT: i32 = 0x7fe - 1;

/// The widest significand a finite `f64` states, the hidden bit included.
///
/// [`finite_significand`] proves it. Its subnormal branch answers a nonzero
/// `fraction`, which is below `1 << 52`, and its normal branch answers
/// `(1 << 52) | fraction`. The highest set bit is therefore at most 52 and the
/// width at most 53.
// resource-cap: MAX_SIGNIFICAND_BITS = N
const MAX_SIGNIFICAND_BITS: i32 = 53;

const MIN_SCALED_EXPONENT: i32 = EXACT_PRODUCT_EXPONENT + 1;

/// The greatest power of two a [`ScaledExponent`] holds.
/// `ExactSignedSum::finish` states `EXACT_PRODUCT_EXPONENT + highest_bit + 2`
/// in its rounding-carry arm, with `highest_bit` at most one below the
/// accumulator's bit width.
// resource-cap: MAX_SCALED_EXPONENT = N
const MAX_SCALED_EXPONENT: i32 = EXACT_PRODUCT_EXPONENT + EXACT_SUM_WORDS_I32 * 64 + 1;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ScaledExponent(i32);

/// `ScaledValue::of_nonzero` states the exponent of the value's own
/// significand, `MIN_SIGNIFICAND_EXPONENT + biased + bits`, with `biased` from
/// zero to `MAX_BIASED_SIGNIFICAND_EXPONENT` and `bits` from one to
/// `MAX_SIGNIFICAND_BITS`: the raise of a subnormal value is taken back off.
const _: () = assert!(MIN_SIGNIFICAND_EXPONENT + 1 >= MIN_SCALED_EXPONENT);
const _: () = assert!(
    MIN_SIGNIFICAND_EXPONENT + MAX_BIASED_SIGNIFICAND_EXPONENT + MAX_SIGNIFICAND_BITS
        <= MAX_SCALED_EXPONENT
);

/// `ExactSignedSum::finish` states `EXACT_PRODUCT_EXPONENT + highest_bit + 1`,
/// and `+ 2` in its rounding-carry arm, with `highest_bit` indexing an
/// accumulator `EXACT_SUM_WORDS` words of 64 bits wide.
const _: () = assert!(EXACT_PRODUCT_EXPONENT + 1 >= MIN_SCALED_EXPONENT);
const _: () =
    assert!(EXACT_PRODUCT_EXPONENT + (EXACT_SUM_WORDS_I32 * 64 - 1) + 2 <= MAX_SCALED_EXPONENT);

impl ScaledExponent {
    fn difference(self, other: Self) -> Option<i32> {
        self.0.checked_sub(other.0)
    }
}

#[derive(Clone, Copy)]
pub struct ScaledValue {
    sign: f64,
    mantissa: f64,
    pub(crate) exponent: ScaledExponent,
}

impl ScaledValue {
    /// Twice a positive interval width whose half-width is finite. The
    /// exponent is at most one above a finite binary64 exponent.
    pub(crate) fn doubled(self) -> Self {
        Self {
            exponent: ScaledExponent(self.exponent.0.checked_add(1).unwrap_or(self.exponent.0)),
            ..self
        }
    }

    pub(crate) fn exponent(self) -> i32 {
        self.exponent.0
    }

    pub(crate) fn rescale(self, exponent: i32) -> Option<FiniteReal> {
        crate::scalar::scale_power_of_two(
            self.sign * self.mantissa,
            self.exponent.0.checked_sub(exponent)?,
        )
    }

    pub(crate) fn scaled_by(self, scale_exponent: ScaledExponent) -> f64 {
        self.exponent
            .difference(scale_exponent)
            .and_then(|exp| crate::scalar::scale_power_of_two(self.sign * self.mantissa, exp))
            .map_or(self.sign * f64::INFINITY, FiniteReal::get)
    }
    #[inline]
    pub(crate) fn finite(self) -> Result<FiniteReal, f64> {
        crate::scalar::scale_power_of_two(self.sign * self.mantissa, self.exponent.0)
            .ok_or(self.sign * f64::INFINITY)
    }

    #[inline]
    pub fn quotient(self, denominator: Self) -> Result<FiniteReal, f64> {
        let ratio = self.sign * denominator.sign * (self.mantissa / denominator.mantissa);
        self.exponent
            .difference(denominator.exponent)
            .and_then(|exp| crate::scalar::scale_power_of_two(ratio, exp))
            .ok_or(ratio.signum() * f64::INFINITY)
    }

    /// Divide by up to five nonzero extended-range factors before rounding to
    /// binary64, doubling the quotient when `doubled` is set. Each normalized
    /// mantissa is in `[0.5, 1)`, so the small product of mantissa quotients
    /// stays in range independently of exponent. A quotient that overflows
    /// carries its signed infinity.
    ///
    /// Plain `+` and `-`: every exponent lies in
    /// `MIN_SCALED_EXPONENT..=MAX_SCALED_EXPONENT`, and six of them and a
    /// doubling stay far inside `i32`.
    pub(crate) fn quotient_by_factors<const N: usize>(
        self,
        denominators: [Self; N],
        doubled: bool,
    ) -> Result<FiniteReal, f64> {
        const { assert!(N <= 5) };
        let mut mantissa = self.sign * self.mantissa;
        let mut exponent = self.exponent.0.checked_add(i32::from(doubled));
        for denominator in denominators {
            mantissa /= denominator.sign * denominator.mantissa;
            exponent = exponent.and_then(|exp| exp.checked_sub(denominator.exponent.0));
        }
        exponent
            .and_then(|exp| crate::scalar::scale_power_of_two(mantissa, exp))
            .ok_or(mantissa.signum() * f64::INFINITY)
    }

    /// `self / denominator` times `2^exponent_shift`, without rounding either
    /// operand into the binary64 range first: the ratio of the two mantissas
    /// lies in `(0.5, 2)`, and only the final scaling rounds. The caller
    /// states the bound that keeps the product finite.
    ///
    /// Plain `+`: the exponent difference lies in the `ScaledExponent` span,
    /// and a shift within the binary64 exponent range keeps the sum far inside
    /// `i32`.
    pub(crate) fn quotient_shifted_product(self, denominator: Self, exponent_shift: i32) -> f64 {
        let Some(exponent) = self
            .exponent
            .difference(denominator.exponent)
            .and_then(|diff| diff.checked_add(exponent_shift))
        else {
            let sign = self.sign * denominator.sign;
            return if exponent_shift > 0 {
                sign * f64::INFINITY
            } else {
                sign * 0.0
            };
        };
        crate::math::power_of_two_product(
            self.sign * denominator.sign * (self.mantissa / denominator.mantissa),
            exponent,
        )
    }

    /// The scaled form of a nonzero finite value: its sign, the mantissa of
    /// its magnitude in `[0.5, 1)`, and the power of two between them.
    ///
    /// A subnormal magnitude is first raised by `2^RAISE`, which is exact and
    /// makes it normal, and the raise is taken back off the exponent. A normal
    /// magnitude's significand is `(1 << 52) | fraction`, whose highest bit is
    /// set, so its 53 bits form the mantissa without a search. Every nonzero
    /// finite value has this form, so nothing is checked.
    #[inline]
    pub(crate) fn of_nonzero(value: NonZeroReal) -> Self {
        // The least subnormal magnitude is `2^-1074`; raised, it is `2^-1010`,
        // above the least normal magnitude `2^-1022`.
        const RAISE: i32 = 64;
        const OFFSET: i32 = MIN_SIGNIFICAND_EXPONENT + MAX_SIGNIFICAND_BITS - 1;
        let value = value.get();
        let (normal, raised) = if value.abs() < f64::MIN_POSITIVE {
            (value * 2.0_f64.powi(RAISE), RAISE)
        } else {
            (value, 0)
        };
        let bits = normal.to_bits();
        let field_bits = ((bits >> 52) & 0x7ff).to_le_bytes();
        // endian-exception: reconstructed-scalar
        let field = i32::from(u16::from_le_bytes([field_bits[0], field_bits[1]]));
        let significand = (1_u64 << 52) | (bits & ((1_u64 << 52) - 1));
        let exponent = field
            .checked_add(OFFSET)
            .and_then(|exp| exp.checked_sub(raised))
            .unwrap_or(MIN_SCALED_EXPONENT);
        Self {
            sign: if bits >> 63 != 0 { -1.0 } else { 1.0 },
            mantissa: f64::from_bits((1022_u64 << 52) | (significand & ((1_u64 << 52) - 1))),
            exponent: ScaledExponent(exponent),
        }
    }

    pub(crate) fn product_of_nonzero<const N: usize>(factors: [NonZeroReal; N]) -> Option<Self> {
        let mut sum = ExactSignedSum::default();
        sum.add_factors(factors.map(NonZeroReal::get));
        if sum.invalid {
            return None;
        }
        let negative = factors
            .iter()
            .fold(false, |negative, factor| negative ^ (factor.get() < 0.0));
        let magnitude = sum.side(negative);
        rounded_magnitude(
            negative,
            magnitude,
            sum.window.low,
            highest_bit(magnitude, sum.window)?,
        )
    }
}

fn highest_bit(magnitude: Words<'_>, window: Window) -> Option<u16> {
    let words = window.words();
    let start = words
        .start
        .max(magnitude.base)
        .checked_sub(magnitude.base)?
        .min(magnitude.slice.len());
    let end = words
        .end
        .max(magnitude.base)
        .checked_sub(magnitude.base)?
        .min(magnitude.slice.len());
    let offset = magnitude.slice[start..end]
        .iter()
        .rposition(|value| *value != 0)?;
    let word = magnitude.base.checked_add(start)?.checked_add(offset)?;
    let bit = word
        .checked_mul(64)?
        .checked_add(cadmpeg_core::decode::index_from_u32(
            magnitude.slice[start.checked_add(offset)?].checked_ilog2()?,
        ))?;
    u16::try_from(bit).ok()
}

fn finite_significand(value: f64) -> Option<(bool, u64, u16)> {
    if !value.is_finite() {
        return None;
    }
    let bits = value.to_bits();
    let negative = bits >> 63 != 0;
    let exponent_field = u16::try_from((bits >> 52) & 0x7ff).ok()?;
    let fraction = bits & ((1_u64 << 52) - 1);
    if exponent_field == 0 {
        (fraction != 0).then_some((negative, fraction, 0))
    } else {
        Some((
            negative,
            (1_u64 << 52) | fraction,
            exponent_field.checked_sub(1)?,
        ))
    }
}

fn add_word_wide(
    words: &mut [u64; EXACT_SUM_WORDS],
    window: &mut Window,
    low: usize,
    index: usize,
    value: u64,
) {
    let (sum, mut carry) = words[index].overflowing_add(value);
    words[index] = sum;
    let Some(mut index) = index.checked_add(1) else {
        return;
    };
    while carry {
        let (sum, next) = words[index].overflowing_add(1);
        words[index] = sum;
        carry = next;
        let Some(next_index) = index.checked_add(1) else {
            break;
        };
        index = next_index;
    }
    window.include(low, index);
}

impl ExactSignedSum {
    #[cfg(test)]
    fn from_positive(positive: &[u64; EXACT_SUM_WORDS], window: Window) -> Self {
        Self {
            storage: Accumulator::Wide(Box::new(WideWords {
                positive: *positive,
                negative: [0; EXACT_SUM_WORDS],
            })),
            window,
            invalid: false,
        }
    }

    #[cfg(test)]
    fn word_pair(&self, index: usize) -> (u64, u64) {
        (self.side(false).get(index), self.side(true).get(index))
    }

    fn side(&self, negative: bool) -> Words<'_> {
        match &self.storage {
            Accumulator::Empty => Words::EMPTY,
            Accumulator::Small {
                base,
                positive,
                negative: neg,
            } => Words {
                base: *base,
                slice: if negative { neg } else { positive },
            },
            Accumulator::Wide(wide) => Words {
                base: 0,
                slice: if negative {
                    &wide.negative
                } else {
                    &wide.positive
                },
            },
        }
    }

    fn promote_to_wide(&mut self) {
        if let Accumulator::Small {
            base,
            positive,
            negative,
        } = self.storage
        {
            let mut wide = Box::new(WideWords {
                positive: [0; EXACT_SUM_WORDS],
                negative: [0; EXACT_SUM_WORDS],
            });
            let Some(end) = base.checked_add(SMALL_SUM_WORDS) else {
                return;
            };
            wide.positive[base..end].copy_from_slice(&positive);
            wide.negative[base..end].copy_from_slice(&negative);
            self.storage = Accumulator::Wide(wide);
        }
    }

    fn add_word(&mut self, negative: bool, index: usize, value: u64) {
        if value == 0 {
            return;
        }
        if matches!(self.storage, Accumulator::Empty) {
            const SMALL_BASE_LIMIT: usize = EXACT_SUM_WORDS - SMALL_SUM_WORDS;
            let Some(shifted) = index.max(2).checked_sub(2) else {
                return;
            };
            let base = shifted.min(SMALL_BASE_LIMIT);
            self.storage = Accumulator::Small {
                base,
                positive: [0; SMALL_SUM_WORDS],
                negative: [0; SMALL_SUM_WORDS],
            };
        }
        if let Accumulator::Small { base, .. } = self.storage {
            if index < base
                || base
                    .checked_add(SMALL_SUM_WORDS)
                    .is_none_or(|end| index >= end)
            {
                self.promote_to_wide();
            }
        }
        self.add_limbs(negative, index, &[value]);
    }

    fn add_shifted(&mut self, negative: bool, value: u128, shift: usize) {
        let Ok(low) = u64::try_from(value & u128::from(u64::MAX)) else {
            self.invalid = true;
            return;
        };
        let Ok(high) = u64::try_from(value >> 64) else {
            self.invalid = true;
            return;
        };
        for (limb_index, limb) in [low, high].into_iter().enumerate() {
            if limb == 0 {
                continue;
            }
            let Some(bit) = limb_index
                .checked_mul(64)
                .and_then(|offset| shift.checked_add(offset))
            else {
                self.invalid = true;
                return;
            };
            let word = bit / 64;
            let remainder = bit % 64;
            if remainder == 0 {
                self.add_word(negative, word, limb);
            } else {
                let Ok(shift_left) = u32::try_from(remainder) else {
                    self.invalid = true;
                    return;
                };
                let Some(low_part) = limb.checked_shl(shift_left) else {
                    self.invalid = true;
                    return;
                };
                let Some(shift_right) = 64_u32.checked_sub(shift_left) else {
                    self.invalid = true;
                    return;
                };
                let Some(high_part) = limb.checked_shr(shift_right) else {
                    self.invalid = true;
                    return;
                };
                let Some(next_word) = word.checked_add(1) else {
                    self.invalid = true;
                    return;
                };
                self.add_word(negative, word, low_part);
                self.add_word(negative, next_word, high_part);
            }
        }
    }

    pub(crate) fn add_product(&mut self, left: f64, right: f64) {
        self.add_factors([left, right]);
    }

    pub(crate) fn add_factors<const N: usize>(&mut self, factors: [f64; N]) {
        assert!(N <= 4);
        if factors.contains(&0.0) {
            return;
        }
        let mut product = [0_u64; 4];
        let mut words = 0_usize;
        let mut negative = false;
        let mut exponent = 0_i32;
        for factor in factors {
            let Some((sign, significand, biased)) = finite_significand(factor) else {
                return;
            };
            negative ^= sign;
            let Some(next_exp) = exponent
                .checked_add(MIN_SIGNIFICAND_EXPONENT)
                .and_then(|exp| exp.checked_add(i32::from(biased)))
            else {
                self.invalid = true;
                return;
            };
            exponent = next_exp;
            if words == 0 {
                product[0] = significand;
                words = 1;
                continue;
            }
            if significand == 1_u64 << 52 {
                let Some(next_exp) = exponent.checked_add(52) else {
                    self.invalid = true;
                    return;
                };
                exponent = next_exp;
                continue;
            }
            let mut carry = 0_u128;
            for word in &mut product[..words] {
                let Some(value) = u128::from(*word)
                    .checked_mul(u128::from(significand))
                    .and_then(|prod| prod.checked_add(carry))
                else {
                    self.invalid = true;
                    return;
                };
                let Ok(low_limb) = u64::try_from(value & u128::from(u64::MAX)) else {
                    self.invalid = true;
                    return;
                };
                *word = low_limb;
                carry = value >> 64;
            }
            let Ok(carry_limb) = u64::try_from(carry) else {
                self.invalid = true;
                return;
            };
            product[words] = carry_limb;
            if product[words] != 0 {
                let Some(next_words) = words.checked_add(1) else {
                    self.invalid = true;
                    return;
                };
                words = next_words;
            }
        }
        let Some(shift) = exponent
            .checked_sub(EXACT_PRODUCT_EXPONENT)
            .and_then(|diff| usize::try_from(diff).ok())
        else {
            self.invalid = true;
            return;
        };
        let remainder = shift % 64;
        let mut limbs = [0_u64; 5];
        let Ok(shift_left) = u32::try_from(remainder) else {
            self.invalid = true;
            return;
        };
        let Some(shift_right) = 64_u32.checked_sub(shift_left) else {
            self.invalid = true;
            return;
        };
        for (index, word) in product[..words].iter().enumerate() {
            let Some(shifted) = word.checked_shl(shift_left) else {
                self.invalid = true;
                return;
            };
            limbs[index] |= shifted;
            if remainder != 0 {
                let Some(next_idx) = index.checked_add(1) else {
                    self.invalid = true;
                    return;
                };
                let Some(hi) = word.checked_shr(shift_right) else {
                    self.invalid = true;
                    return;
                };
                limbs[next_idx] = hi;
            }
        }
        let mut low = 0_usize;
        let Some(mut high) = words.checked_add(usize::from(remainder != 0)) else {
            self.invalid = true;
            return;
        };
        while high > low {
            let Some(prev) = high.checked_sub(1) else {
                break;
            };
            if limbs[prev] != 0 {
                break;
            }
            high = prev;
        }
        while low < high && limbs[low] == 0 {
            let Some(next) = low.checked_add(1) else {
                break;
            };
            low = next;
        }
        let Some(start_word) = (shift / 64).checked_add(low) else {
            self.invalid = true;
            return;
        };
        self.add_limbs(negative, start_word, &limbs[low..high]);
    }

    fn add_limbs(&mut self, negative: bool, index: usize, limbs: &[u64]) {
        if limbs.is_empty() {
            return;
        }
        if matches!(self.storage, Accumulator::Empty) && limbs.len() <= SMALL_SUM_WORDS {
            const SMALL_BASE_LIMIT: usize = EXACT_SUM_WORDS - SMALL_SUM_WORDS;
            let Some(shifted) = index.max(2).checked_sub(2) else {
                return;
            };
            let base = shifted.min(SMALL_BASE_LIMIT);
            let Some(index_end) = index.checked_add(limbs.len()) else {
                return;
            };
            let Some(base_end) = base.checked_add(SMALL_SUM_WORDS) else {
                return;
            };
            if index >= base && index_end <= base_end {
                let mut positive = [0_u64; SMALL_SUM_WORDS];
                let mut neg = [0_u64; SMALL_SUM_WORDS];
                let Some(offset) = index.checked_sub(base) else {
                    return;
                };
                let Some(offset_end) = offset.checked_add(limbs.len()) else {
                    return;
                };
                let target = if negative { &mut neg } else { &mut positive };
                target[offset..offset_end].copy_from_slice(limbs);
                self.storage = Accumulator::Small {
                    base,
                    positive,
                    negative: neg,
                };
                self.window.include(index, index_end);
                return;
            }
        }
        if let Accumulator::Small {
            base,
            positive,
            negative: neg,
        } = &mut self.storage
        {
            let base = *base;
            let Some(index_end) = index.checked_add(limbs.len()) else {
                return;
            };
            let Some(base_end) = base.checked_add(SMALL_SUM_WORDS) else {
                return;
            };
            if index >= base && index_end <= base_end {
                let target = if negative { neg } else { positive };
                let Some(offset) = index.checked_sub(base) else {
                    return;
                };
                let Some(offset_end) = offset.checked_add(limbs.len()) else {
                    return;
                };
                let mut carry = false;
                for (slot, &limb) in target[offset..offset_end].iter_mut().zip(limbs) {
                    let (sum, first) = slot.overflowing_add(limb);
                    let (sum, second) = sum.overflowing_add(u64::from(carry));
                    *slot = sum;
                    carry = first || second;
                }
                let mut cursor = offset_end;
                while carry && cursor < SMALL_SUM_WORDS {
                    let (sum, next) = target[cursor].overflowing_add(1);
                    target[cursor] = sum;
                    carry = next;
                    let Some(next_cursor) = cursor.checked_add(1) else {
                        break;
                    };
                    cursor = next_cursor;
                }
                if !carry {
                    let Some(win_end) = base.checked_add(cursor) else {
                        return;
                    };
                    self.window.include(index, win_end);
                    return;
                }
                self.promote_to_wide();
                if let Accumulator::Wide(wide) = &mut self.storage {
                    let target = if negative {
                        &mut wide.negative
                    } else {
                        &mut wide.positive
                    };
                    add_word_wide(target, &mut self.window, index, base_end, 1);
                }
                return;
            }
        }
        if let Accumulator::Wide(wide) = &mut self.storage {
            let target = if negative {
                &mut wide.negative
            } else {
                &mut wide.positive
            };
            for (word, limb) in (index..).zip(limbs) {
                if *limb != 0 {
                    add_word_wide(target, &mut self.window, word, word, *limb);
                }
            }
            return;
        }
        for (word, limb) in (index..).zip(limbs) {
            self.add_word(negative, word, *limb);
        }
    }

    pub(crate) fn add_scaled_product(
        &mut self,
        value: Option<ScaledValue>,
        factor: FiniteReal,
    ) -> Option<()> {
        let Some(value) = value else {
            return Some(());
        };
        let Some((negative, significand, exponent)) =
            finite_significand(value.sign * value.mantissa)
        else {
            return Some(());
        };
        let Some((factor_negative, factor_significand, factor_exponent)) =
            finite_significand(factor.get())
        else {
            return Some(());
        };
        let product = u128::from(significand).checked_mul(u128::from(factor_significand))?;
        let shift = value
            .exponent
            .0
            .checked_add(2 * MIN_SIGNIFICAND_EXPONENT)?
            .checked_add(i32::from(exponent))?
            .checked_add(i32::from(factor_exponent))?
            .checked_sub(EXACT_PRODUCT_EXPONENT)?;
        let shift = usize::try_from(shift).ok()?;
        if shift.checked_add(128)? >= EXACT_SUM_WORDS * 64 {
            return None;
        }
        self.add_shifted(negative ^ factor_negative, product, shift);
        Some(())
    }

    pub(crate) fn finish(&mut self) -> Option<ScaledValue> {
        if self.invalid {
            return None;
        }
        let window = self.window;
        let (negative, magnitude) = self.signed_difference()?;
        rounded_magnitude(
            negative,
            magnitude,
            window.low,
            highest_bit(magnitude, window)?,
        )
    }

    /// Round a sum in the subnormal range directly onto the binary64 grid.
    /// Rounding through a 53-bit scaled mantissa first can discard a tail that
    /// breaks a tie at half of the smallest subnormal.
    pub(crate) fn finite_sum(&mut self) -> Option<FiniteReal> {
        const SUBNORMAL_HIGH_BIT: usize = SUBNORMAL_UNIT_BIT + 52;
        const SUBNORMAL_GUARD_BIT: usize = SUBNORMAL_UNIT_BIT - 1;
        if self.invalid {
            return None;
        }
        let window = self.window;
        let Some((negative, magnitude)) = self.signed_difference() else {
            return Some(FiniteReal::ZERO);
        };
        let highest = highest_bit(magnitude, window)?;
        let highest_bit = usize::from(highest);
        if highest_bit >= SUBNORMAL_HIGH_BIT {
            return rounded_magnitude(negative, magnitude, window.low, highest)?
                .finite()
                .ok();
        }
        let mut units = 0_u64;
        if highest_bit >= SUBNORMAL_UNIT_BIT {
            let count = highest_bit
                .checked_add(1)?
                .checked_sub(SUBNORMAL_UNIT_BIT)?;
            units = bit_field(magnitude, SUBNORMAL_UNIT_BIT, count)?;
        }
        let guard = bit_is_set(magnitude, SUBNORMAL_GUARD_BIT)?;
        let sticky = any_bit_below(magnitude, window.low, SUBNORMAL_GUARD_BIT)?;
        if guard && (sticky || units & 1 != 0) {
            units = units.checked_add(1)?;
        }
        if units == 0 {
            return Some(FiniteReal::ZERO);
        }
        FiniteReal::subnormal_units(negative, units)
    }

    fn signed_difference(&mut self) -> Option<(bool, Words<'_>)> {
        let words = self.window.words();
        if words.is_empty() {
            return None;
        }
        let (base, positive, negative): (usize, &mut [u64], &mut [u64]) = match &mut self.storage {
            Accumulator::Empty => return None,
            Accumulator::Small {
                base,
                positive,
                negative,
            } => (*base, positive, negative),
            Accumulator::Wide(wide) => (0, &mut wide.positive, &mut wide.negative),
        };
        let range = (words.start.checked_sub(base)?)..(words.end.checked_sub(base)?);
        let is_negative = positive[range.clone()]
            .iter()
            .zip(&negative[range.clone()])
            .rev()
            .find_map(|(left, right)| match left.cmp(right) {
                std::cmp::Ordering::Greater => Some(false),
                std::cmp::Ordering::Less => Some(true),
                std::cmp::Ordering::Equal => None,
            })?;
        let (larger, smaller) = if is_negative {
            (negative, &*positive)
        } else {
            (positive, &*negative)
        };
        let mut borrow = false;
        for index in range {
            let (difference, first_borrow) = larger[index].overflowing_sub(smaller[index]);
            let (difference, second_borrow) = difference.overflowing_sub(u64::from(borrow));
            larger[index] = difference;
            borrow = first_borrow || second_borrow;
        }
        Some((
            is_negative,
            Words {
                base,
                slice: larger,
            },
        ))
    }
}

fn bit_is_set(words: Words<'_>, bit: usize) -> Option<bool> {
    let shift = u32::try_from(bit % 64).ok()?;
    let mask = 1_u64.checked_shl(shift)?;
    Some(words.get(bit / 64) & mask != 0)
}

fn bit_field(words: Words<'_>, low: usize, count: usize) -> Option<u64> {
    let (word, offset) = (low / 64, low % 64);
    let offset_u32 = u32::try_from(offset).ok()?;
    let mut field = words.get(word).checked_shr(offset_u32)?;
    if offset != 0 {
        let next_word = word.checked_add(1)?;
        if next_word < EXACT_SUM_WORDS {
            let high_shift = 64_u32.checked_sub(offset_u32)?;
            field |= words.get(next_word).checked_shl(high_shift)?;
        }
    }
    if count < 64 {
        let count_u32 = u32::try_from(count).ok()?;
        let mask = 1_u64.checked_shl(count_u32)?.checked_sub(1)?;
        Some(field & mask)
    } else {
        Some(field)
    }
}

fn any_bit_below(words: Words<'_>, low: usize, bit: usize) -> Option<bool> {
    let (word, offset) = (bit / 64, bit % 64);
    let scan_low = low.min(word);
    let start = scan_low
        .max(words.base)
        .checked_sub(words.base)?
        .min(words.slice.len());
    let end = word
        .max(words.base)
        .checked_sub(words.base)?
        .min(words.slice.len());
    let offset_u32 = u32::try_from(offset).ok()?;
    let mask = 1_u64.checked_shl(offset_u32)?.checked_sub(1)?;
    Some(words.slice[start..end].iter().any(|value| *value != 0) || words.get(word) & mask != 0)
}

fn rounded_magnitude(
    negative: bool,
    magnitude: Words<'_>,
    low: usize,
    highest_bit: u16,
) -> Option<ScaledValue> {
    let keep = highest_bit.checked_add(1)?.min(53);
    let low_bit = usize::from(highest_bit.checked_add(1)?.checked_sub(keep)?);
    let mut significand = bit_field(magnitude, low_bit, usize::from(keep))?;
    if keep == 53 {
        let guard_bit = highest_bit
            .checked_sub(keep)
            .and_then(|bit| bit_is_set(magnitude, usize::from(bit)))
            .unwrap_or(false);
        let sticky = highest_bit
            .checked_sub(keep)
            .and_then(|bit| any_bit_below(magnitude, low, usize::from(bit)))
            .unwrap_or(false);
        if guard_bit && (sticky || significand & 1 != 0) {
            significand = significand.checked_add(1)?;
            if significand == 1_u64 << 53 {
                let exponent = EXACT_PRODUCT_EXPONENT
                    .checked_add(i32::from(highest_bit))?
                    .checked_add(2)?;
                return Some(ScaledValue {
                    sign: if negative { -1.0 } else { 1.0 },
                    mantissa: 0.5,
                    exponent: ScaledExponent(exponent),
                });
            }
        }
    }
    let neg_keep = i32::from(keep).checked_neg()?;
    let exponent = EXACT_PRODUCT_EXPONENT
        .checked_add(i32::from(highest_bit))?
        .checked_add(1)?;
    Some(ScaledValue {
        sign: if negative { -1.0 } else { 1.0 },
        mantissa: cadmpeg_core::convert::f64_from_u64(significand)?
            * crate::math::normal_power_of_two(neg_keep)?,
        exponent: ScaledExponent(exponent),
    })
}

pub(crate) fn scaled_finite(value: f64) -> Option<ScaledValue> {
    NonZeroReal::new(value).map(ScaledValue::of_nonzero)
}

/// `value / denominator`, multiplied by each factor through one quotient that
/// keeps the extended exponent range. A knot span below the normal range makes
/// the plain quotient overflow although every product here is finite, and one
/// quotient states the same rounding for every factor.
///
/// A zero value, and a zero denominator that a repeated knot states, make every
/// product zero. `None` states a product that no finite `f64` holds.
pub(crate) fn scaled_ratio_products<const N: usize>(
    value: FiniteReal,
    denominator: FiniteReal,
    factors: [FiniteReal; N],
) -> Option<[FiniteReal; N]> {
    normal_ratio_products(value, denominator, factors)
        .or_else(|| extended_ratio_products(value, denominator, factors))
}

fn extended_ratio_products<const N: usize>(
    value: FiniteReal,
    denominator: FiniteReal,
    factors: [FiniteReal; N],
) -> Option<[FiniteReal; N]> {
    let (Some(value), Some(denominator)) =
        (scaled_finite(value.get()), scaled_finite(denominator.get()))
    else {
        return Some([FiniteReal::ZERO; N]);
    };
    let ratio = value.sign * denominator.sign * (value.mantissa / denominator.mantissa);
    let exponent = value.exponent.difference(denominator.exponent)?;
    let mut products = [FiniteReal::ZERO; N];
    for (product, factor) in products.iter_mut().zip(factors) {
        let Some(factor) = scaled_finite(factor.get()) else {
            continue;
        };
        *product = crate::scalar::scale_power_of_two(
            ratio * factor.sign * factor.mantissa,
            exponent.checked_add(factor.exponent.0)?,
        )?;
    }
    Some(products)
}

/// [`scaled_ratio_products`] in plain binary64 while the quotient is above the
/// least normal magnitude, which a quotient rounded to subnormal precision can
/// reach, and every product is normal; `None` leaves the case to the scaled
/// form.
fn normal_ratio_products<const N: usize>(
    value: FiniteReal,
    denominator: FiniteReal,
    factors: [FiniteReal; N],
) -> Option<[FiniteReal; N]> {
    if value.get() == 0.0 || denominator.get() == 0.0 {
        return Some([FiniteReal::ZERO; N]);
    }
    let ratio = value.get() / denominator.get();
    if !ratio.is_finite() || ratio.abs() <= f64::MIN_POSITIVE {
        return None;
    }
    let mut products = [FiniteReal::ZERO; N];
    for (product, factor) in products.iter_mut().zip(factors) {
        if factor.get() == 0.0 {
            continue;
        }
        let plain = ratio * factor.get();
        if !plain.is_normal() {
            return None;
        }
        *product = FiniteReal::new(plain)?;
    }
    Some(products)
}

const SEPARABLE_VALUES: usize = 16;

pub(crate) fn separable_product_sum(left: &[f64], right: &[f64], factor: f64) -> LaneSum {
    if !factor.is_finite() {
        return LaneSum::Replay;
    }
    let mut left_terms = [0.0; SEPARABLE_VALUES];
    let mut right_terms = [0.0; SEPARABLE_VALUES];
    let (Some(left_len), Some(right_len)) = (
        expansion(left, &mut left_terms),
        expansion(right, &mut right_terms),
    ) else {
        return LaneSum::Replay;
    };
    let (left, right) = (&left_terms[..left_len], &right_terms[..right_len]);
    if left.is_empty() || right.is_empty() || factor == 0.0 {
        return LaneSum::Settled(None);
    }
    if let ([left], [right], 1.0) = (left, right, factor) {
        let product = left * right;
        if product.is_finite() && product.abs() >= 2.0 * f64::MIN_POSITIVE {
            return LaneSum::Settled(scaled_finite(product));
        }
    }
    if left.len() <= 2 && right.len() <= 2 {
        let mut eft = EftSum::<16>::new();
        let mut ok = true;
        for &l in left {
            for &r in right {
                if !eft.add_product3(l, r, factor) {
                    ok = false;
                    break;
                }
            }
            if !ok {
                break;
            }
        }
        if ok {
            if let LaneSum::Settled(value) = eft.finish_lane() {
                return LaneSum::Settled(value);
            }
        }
    }
    let mut sum = ExactSignedSum::default();
    for &left in left {
        for &right in right {
            sum.add_factors([left, right, factor]);
        }
    }
    LaneSum::Settled(sum.finish())
}

/// Write the exact sum of `values` into `terms` as a nonoverlapping
/// expansion of nonzero components (Shewchuk's grow-expansion with zero
/// elimination), and return its length; none where a value, a partial sum or
/// its error term is not finite, or where `values` do not fit.
fn expansion(values: &[f64], terms: &mut [f64; SEPARABLE_VALUES]) -> Option<usize> {
    if values.len() > SEPARABLE_VALUES {
        return None;
    }
    let mut len = 0;
    for &value in values {
        if !value.is_finite() {
            return None;
        }
        let mut carried = value;
        let mut kept = 0;
        for at in 0..len {
            let (sum, error) = two_sum(carried, terms[at]);
            if !sum.is_finite() || !error.is_finite() {
                return None;
            }
            carried = sum;
            if error != 0.0 {
                terms[kept] = error;
                kept = kept.checked_add(1)?;
            }
        }
        if carried != 0.0 {
            terms[kept] = carried;
            kept = kept.checked_add(1)?;
        }
        len = kept;
    }
    Some(len)
}

/// The rounded sum of two numbers and the exact error of that sum.
#[inline]
pub(crate) fn two_sum(x: f64, y: f64) -> (f64, f64) {
    let sum = x + y;
    let b_virtual = sum - x;
    let err = (x - (sum - b_virtual)) + (y - b_virtual);
    (sum, err)
}

/// Error term `e = a * b - p` of a rounded binary64 product `p = a * b`.
/// Uses Dekker's Veltkamp split in the normal non-overflow/non-underflow band
/// so SSE2 targets without hardware FMA avoid software `libm::fma` calls while
/// remaining bit-identical to `a.mul_add(b, -p)`.
#[inline]
fn two_prod_err(a: f64, b: f64, p: f64, abs_p: f64) -> f64 {
    const DEKKER_FACTOR_MAX: f64 = 1.0e290;
    const DEKKER_PROD_MIN: f64 = 1.0e-285;
    const DEKKER_PROD_MAX: f64 = 1.0e300;
    const SPLIT: f64 = 134_217_729.0; // 2^27 + 1
    if a.abs() <= DEKKER_FACTOR_MAX
        && b.abs() <= DEKKER_FACTOR_MAX
        && (DEKKER_PROD_MIN..=DEKKER_PROD_MAX).contains(&abs_p)
    {
        let ca = SPLIT * a;
        let a_hi = ca - (ca - a);
        let a_lo = a - a_hi;
        let cb = SPLIT * b;
        let b_hi = cb - (cb - b);
        let b_lo = b - b_hi;
        ((a_hi * b_hi - p) + a_hi * b_lo + a_lo * b_hi) + a_lo * b_lo
    } else {
        a.mul_add(b, -p)
    }
}

const EFT_SAFE_LOW: f64 = 1.0e-288;
const EFT_SAFE_HIGH: f64 = 1.0e288;

/// Bounded Shewchuk grow-expansion accumulator for normal-range products.
/// When every intermediate term stays strictly inside normal range and the
/// non-leading tail is strictly below `0.125 * EPS * |hi|` (well inside the
/// `0.25 * ulp(hi)` lower-midpoint distance at powers of two), the leading
/// component is bit-identical to [`ExactSignedSum`].
pub(crate) struct EftSum<const CAP: usize> {
    exp: [f64; CAP],
    len: usize,
}

impl<const CAP: usize> EftSum<CAP> {
    #[inline]
    pub(crate) const fn new() -> Self {
        Self {
            exp: [0.0; CAP],
            len: 0,
        }
    }

    #[inline]
    pub(crate) fn push(&mut self, term: f64) -> bool {
        if term == 0.0 {
            return true;
        }
        if !term.is_normal() || term.abs() > EFT_SAFE_HIGH {
            return false;
        }
        let mut q = term;
        let mut write = 0_usize;
        for idx in 0..self.len {
            let (s, e) = two_sum(q, self.exp[idx]);
            if !s.is_finite()
                || s.abs() > EFT_SAFE_HIGH
                || (s != 0.0 && !s.is_normal())
                || (e != 0.0 && !e.is_normal())
            {
                return false;
            }
            q = s;
            if e != 0.0 {
                if write >= CAP {
                    return false;
                }
                self.exp[write] = e;
                let Some(next) = write.checked_add(1) else {
                    return false;
                };
                write = next;
            }
        }
        if q != 0.0 {
            if !q.is_normal() || write >= CAP {
                return false;
            }
            self.exp[write] = q;
            let Some(next) = write.checked_add(1) else {
                return false;
            };
            write = next;
        }
        self.len = write;
        true
    }

    #[inline]
    pub(crate) fn add_product2(&mut self, a: f64, b: f64) -> bool {
        if !a.is_finite() || !b.is_finite() {
            return false;
        }
        if a == 0.0 || b == 0.0 {
            return true;
        }
        let p = a * b;
        let abs_p = p.abs();
        if !(EFT_SAFE_LOW..=EFT_SAFE_HIGH).contains(&abs_p) {
            return false;
        }
        let e = two_prod_err(a, b, p, abs_p);
        self.push(p) && self.push(e)
    }

    #[inline]
    pub(crate) fn add_product3(&mut self, a: f64, b: f64, c: f64) -> bool {
        if !a.is_finite() || !b.is_finite() || !c.is_finite() {
            return false;
        }
        if a == 0.0 || b == 0.0 || c == 0.0 {
            return true;
        }
        let p1 = a * b;
        let abs_p1 = p1.abs();
        if !(EFT_SAFE_LOW..=EFT_SAFE_HIGH).contains(&abs_p1) {
            return false;
        }
        let e1 = two_prod_err(a, b, p1, abs_p1);
        let q1 = p1 * c;
        let abs_q1 = q1.abs();
        if !(EFT_SAFE_LOW..=EFT_SAFE_HIGH).contains(&abs_q1) {
            return false;
        }
        let f1 = two_prod_err(p1, c, q1, abs_q1);
        if !self.push(q1) || !self.push(f1) {
            return false;
        }
        if e1 != 0.0 {
            let q2 = e1 * c;
            let abs_q2 = q2.abs();
            if !(EFT_SAFE_LOW..=EFT_SAFE_HIGH).contains(&abs_q2) {
                return false;
            }
            let f2 = two_prod_err(e1, c, q2, abs_q2);
            if !self.push(q2) || !self.push(f2) {
                return false;
            }
        }
        true
    }

    #[inline]
    pub(crate) fn finish_finite(&self) -> Option<FiniteReal> {
        const { assert!(CAP <= 64) };
        if self.len == 0 {
            return Some(FiniteReal::ZERO);
        }
        let last = self.len.checked_sub(1)?;
        let hi = self.exp[last];
        if !hi.is_normal() {
            return None;
        }
        if self.len == 1 {
            return FiniteReal::new(hi);
        }
        let mut tail_sum = 0.0_f64;
        let mut tail_abs = 0.0_f64;
        for &term in &self.exp[..last] {
            tail_sum += term;
            tail_abs += term.abs();
        }
        let (rounded, rem) = two_sum(hi, tail_sum);
        if !tail_sum.is_finite()
            || !tail_abs.is_finite()
            || !rounded.is_finite()
            || !rem.is_finite()
        {
            return None;
        }
        let rounded_abs = rounded.abs();
        if !rounded.is_normal() || rounded_abs < EFT_SAFE_LOW {
            return None;
        }
        // Strictly below 0.24 * EPS * |rounded|, well inside the 0.25 * ulp
        // lower-midpoint distance at powers of two after folding `tail_sum`.
        let tail_err = tail_abs * (128.0 * f64::EPSILON);
        if tail_err.is_finite() && (rem.abs() + tail_err) < rounded_abs * (0.24 * f64::EPSILON) {
            FiniteReal::new(rounded)
        } else {
            None
        }
    }

    #[inline]
    pub(crate) fn finish_lane(&self) -> LaneSum {
        match self.finish_finite() {
            Some(value) => LaneSum::Settled(scaled_finite(value.get())),
            None => LaneSum::Replay,
        }
    }
}

/// Register-only error-free 3-lane dot product returning the exact IEEE
/// rounded binary64 value when every product stays in the normal range and
/// the residual error after folding the error sum stays strictly inside the
/// `0.25 * ulp` lower-midpoint distance at powers of two.
#[inline]
pub(crate) fn dot3_eft_exact(left: [f64; 3], right: [f64; 3]) -> Option<FiniteReal> {
    let [a0, a1, a2] = left;
    let [b0, b1, b2] = right;
    if !(a0.is_finite()
        && a1.is_finite()
        && a2.is_finite()
        && b0.is_finite()
        && b1.is_finite()
        && b2.is_finite())
    {
        return None;
    }
    let p0 = a0 * b0;
    let p1 = a1 * b1;
    let p2 = a2 * b2;
    let ap0 = p0.abs();
    let ap1 = p1.abs();
    let ap2 = p2.abs();
    let ok0 = a0 == 0.0 || b0 == 0.0 || (EFT_SAFE_LOW..=EFT_SAFE_HIGH).contains(&ap0);
    let ok1 = a1 == 0.0 || b1 == 0.0 || (EFT_SAFE_LOW..=EFT_SAFE_HIGH).contains(&ap1);
    let ok2 = a2 == 0.0 || b2 == 0.0 || (EFT_SAFE_LOW..=EFT_SAFE_HIGH).contains(&ap2);
    if !(ok0 && ok1 && ok2) {
        return None;
    }
    let e0 = if a0 == 0.0 || b0 == 0.0 {
        0.0
    } else {
        two_prod_err(a0, b0, p0, ap0)
    };
    let e1 = if a1 == 0.0 || b1 == 0.0 {
        0.0
    } else {
        two_prod_err(a1, b1, p1, ap1)
    };
    let e2 = if a2 == 0.0 || b2 == 0.0 {
        0.0
    } else {
        two_prod_err(a2, b2, p2, ap2)
    };
    let (s1, t1) = two_sum(p0, p1);
    let (s2, t2) = two_sum(s1, p2);
    if !(s1.is_finite()
        && s2.is_finite()
        && s2.abs() <= EFT_SAFE_HIGH
        && (t1 == 0.0 || t1.is_normal())
        && (t2 == 0.0 || t2.is_normal())
        && (e0 == 0.0 || e0.is_normal())
        && (e1 == 0.0 || e1.is_normal())
        && (e2 == 0.0 || e2.is_normal()))
    {
        return None;
    }
    let err_sum = ((e0 + e1) + e2) + (t1 + t2);
    let (hi, rem) = two_sum(s2, err_sum);
    if !hi.is_finite() || !err_sum.is_finite() || !rem.is_finite() {
        return None;
    }
    if hi == 0.0 {
        return (err_sum == 0.0 && e0 == 0.0 && e1 == 0.0 && e2 == 0.0 && t1 == 0.0 && t2 == 0.0)
            .then_some(FiniteReal::ZERO);
    }
    let hi_abs = hi.abs();
    if !hi.is_normal() || hi_abs < EFT_SAFE_LOW {
        return None;
    }
    let err_mag = ((e0.abs() + e1.abs()) + e2.abs()) + (t1.abs() + t2.abs());
    let err_bound = err_mag * (16.0 * f64::EPSILON);
    if err_bound.is_finite() && (rem.abs() + err_bound) < hi_abs * (0.24 * f64::EPSILON) {
        FiniteReal::new(hi)
    } else {
        None
    }
}

/// Exact error-free dot product via `two_prod` and Shewchuk expansion for up
/// to three normal-range products when plain binary64 cancels. Returns `None`
/// on subnormal/overflow risk or tie-breaking boundaries.
///
/// Kept out of line so that the plain pass of [`fast_dot`] stays small
/// enough to inline into its callers.
#[inline(never)]
pub(crate) fn exact_small_dot<const N: usize>(
    coefficients: [f64; N],
    components: [f64; N],
    products: [f64; N],
) -> Option<FiniteReal> {
    const SAFE_LOW: f64 = 1.0e-288;
    const SAFE_HIGH: f64 = 1.0e288;
    if N > 3 {
        return None;
    }
    let mut exp = [0.0_f64; 6];
    let mut len = 0_usize;
    let mut push = |term: f64| -> bool {
        if term == 0.0 {
            return true;
        }
        if !term.is_normal() || term.abs() > SAFE_HIGH {
            return false;
        }
        let mut q = term;
        let mut write = 0_usize;
        for idx in 0..len {
            let (s, e) = two_sum(q, exp[idx]);
            if !s.is_finite() || (e != 0.0 && !e.is_normal()) {
                return false;
            }
            q = s;
            if e != 0.0 {
                exp[write] = e;
                let Some(next) = write.checked_add(1) else {
                    return false;
                };
                write = next;
            }
        }
        if q != 0.0 {
            if !q.is_normal() {
                return false;
            }
            exp[write] = q;
            let Some(next) = write.checked_add(1) else {
                return false;
            };
            write = next;
        }
        len = write;
        true
    };
    for index in 0..N {
        let a = coefficients[index];
        let b = components[index];
        if !a.is_finite() || !b.is_finite() {
            return None;
        }
        if a == 0.0 || b == 0.0 {
            continue;
        }
        let p = products[index];
        let abs_p = p.abs();
        if !(SAFE_LOW..=SAFE_HIGH).contains(&abs_p) {
            return None;
        }
        let e = two_prod_err(a, b, p, abs_p);
        if !push(p) || !push(e) {
            return None;
        }
    }
    if len == 0 {
        return Some(FiniteReal::ZERO);
    }
    let last = len.checked_sub(1)?;
    let hi = exp[last];
    if !hi.is_normal() {
        return None;
    }
    if len == 1 {
        return FiniteReal::new(hi);
    }
    let mut tail_abs = 0.0_f64;
    for &term in &exp[..last] {
        tail_abs += term.abs();
    }
    // Strictly below a quarter ULP of `hi`, so rounding cannot cross a midpoint.
    if tail_abs < hi.abs() * (f64::EPSILON * 0.25) {
        FiniteReal::new(hi)
    } else {
        None
    }
}

#[inline]
pub(crate) fn fast_dot<const N: usize>(
    coefficients: [f64; N],
    components: [f64; N],
    products: [f64; N],
) -> Option<FiniteReal> {
    let (sum, scale) = plain_sum(coefficients, components, products)?;
    if sum.get().abs() >= scale * f64::EPSILON {
        return Some(sum);
    }
    exact_small_dot(coefficients, components, products)
}

/// Slow dot-product fallback after a caller's inline `plain_dot` check has
/// already rejected the plain sum. Avoids re-evaluating `plain_sum` before
/// trying [`exact_small_dot`] and falling back to [`ExactSignedSum`].
#[cold]
#[inline(never)]
pub(crate) fn dot_after_plain<const N: usize>(
    coefficients: [f64; N],
    components: [f64; N],
    products: [f64; N],
) -> f64 {
    let plain = || {
        products
            .into_iter()
            .reduce(|sum, product| sum + product)
            .unwrap_or(0.0)
    };
    if coefficients
        .iter()
        .chain(&components)
        .any(|value| !value.is_finite())
    {
        return plain();
    }
    if let Some(value) = exact_small_dot(coefficients, components, products) {
        return value.get();
    }
    let mut sum = ExactSignedSum::default();
    for (coefficient, component) in coefficients.into_iter().zip(components) {
        sum.add_product(coefficient, component);
    }
    sum.finite_sum().map_or_else(plain, FiniteReal::get)
}

#[inline]
fn plain_sum<const N: usize>(
    coefficients: [f64; N],
    components: [f64; N],
    products: [f64; N],
) -> Option<(FiniteReal, f64)> {
    let mut sum = 0.0_f64;
    let mut scale = 0.0_f64;
    let mut rounded = false;
    for index in 0..N {
        let abs = products[index].abs();
        rounded |=
            abs < f64::MIN_POSITIVE && coefficients[index] != 0.0 && components[index] != 0.0;
        scale = scale.max(abs);
        sum += products[index];
    }
    if rounded {
        return None;
    }
    Some((FiniteReal::new(sum)?, scale))
}

pub(crate) enum ProductSum {
    Undefined,
    Zero,
    Value(ScaledValue),
}

impl ProductSum {
    fn from_scaled(value: Option<ScaledValue>) -> Self {
        match value {
            Some(value) => Self::Value(value),
            None => Self::Zero,
        }
    }
}

pub(crate) fn product_sum<const N: usize>(
    terms: impl Iterator<Item = Option<[f64; N]>> + Clone,
) -> ProductSum {
    let mut sum = 0.0_f64;
    let mut largest = 0.0_f64;
    let mut exact = false;
    for factors in terms.clone() {
        let Some(factors) = factors else {
            return ProductSum::Undefined;
        };
        if factors.iter().any(|value| !value.is_finite()) {
            return ProductSum::Undefined;
        }
        if factors.contains(&0.0) {
            continue;
        }
        let mut product = 1.0;
        for factor in factors {
            product *= factor;
            exact |= !product.is_normal();
        }
        sum += product;
        largest = largest.max(product.abs());
        exact |= !sum.is_finite();
    }
    exact |= largest != 0.0 && sum.abs() / largest < f64::EPSILON;
    if !exact {
        return ProductSum::from_scaled(scaled_finite(sum));
    }
    let mut sum = ExactSignedSum::default();
    for factors in terms {
        let Some(factors) = factors else {
            return ProductSum::Undefined;
        };
        sum.add_factors(factors);
    }
    ProductSum::from_scaled(sum.finish())
}

#[derive(Clone, Copy)]
pub(crate) struct LaneProductSums<const LANES: usize> {
    sum: [f64; LANES],
    largest: [f64; LANES],
    /// A shared prefix left the normal range or the lane product underflowed.
    outside: [bool; LANES],
}

impl<const LANES: usize> Default for LaneProductSums<LANES> {
    fn default() -> Self {
        Self {
            sum: [0.0; LANES],
            largest: [0.0; LANES],
            outside: [false; LANES],
        }
    }
}

impl<const LANES: usize> LaneProductSums<LANES> {
    pub(crate) fn add<const SHARED: usize>(
        &mut self,
        shared: [f64; SHARED],
        lanes: [f64; LANES],
    ) -> Option<()> {
        for value in shared {
            if !value.is_finite() {
                return None;
            }
        }
        for value in lanes {
            if !value.is_finite() {
                return None;
            }
        }
        self.add_finite(shared, lanes);
        Some(())
    }

    #[inline]
    pub(crate) fn add_finite<const SHARED: usize>(
        &mut self,
        shared: [f64; SHARED],
        lanes: [f64; LANES],
    ) {
        let mut product = 1.0_f64;
        let mut smallest = f64::INFINITY;
        for factor in shared {
            if factor == 0.0 {
                return;
            }
            product *= factor;
            smallest = smaller(smallest, product.abs());
        }
        if smallest < f64::MIN_POSITIVE || !product.is_finite() {
            for (lane, factor) in lanes.into_iter().enumerate() {
                self.outside[lane] |= factor != 0.0;
            }
            return;
        }
        for (lane, factor) in lanes.into_iter().enumerate() {
            let term = product * factor;
            let magnitude = term.abs();
            self.sum[lane] += term;
            self.largest[lane] = larger(self.largest[lane], magnitude);
            self.outside[lane] |= factor != 0.0 && magnitude < f64::MIN_POSITIVE;
        }
    }

    pub(crate) fn finish(&self) -> [LaneSum; LANES] {
        std::array::from_fn(|lane| {
            let (sum, largest) = (self.sum[lane], self.largest[lane]);
            let outside = self.outside[lane] || largest > f64::MAX || !sum.is_finite();
            let exact = outside || (largest != 0.0 && sum.abs() / largest < f64::EPSILON);
            if exact {
                LaneSum::Replay
            } else {
                LaneSum::Settled(scaled_finite(sum))
            }
        })
    }
}

#[inline]
fn smaller(left: f64, right: f64) -> f64 {
    if right < left {
        right
    } else {
        left
    }
}

#[inline]
fn larger(left: f64, right: f64) -> f64 {
    if right > left {
        right
    } else {
        left
    }
}

#[derive(Clone, Copy)]
pub(crate) enum LaneSum {
    Settled(Option<ScaledValue>),
    Replay,
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod eft_tests {
    use super::{separable_product_sum, EftSum, ExactSignedSum, LaneSum};

    fn exact_triple_sum(terms: &[[f64; 3]]) -> Option<u64> {
        let mut sum = ExactSignedSum::default();
        for &t in terms {
            sum.add_factors(t);
        }
        sum.finite_sum().map(|v| v.get().to_bits())
    }

    #[test]
    fn eft_sum_matches_exact_signed_sum_including_cancellation() {
        let cases: &[&[[f64; 3]]] = &[
            &[],
            &[[1.0, 2.0, 3.0], [-1.0, 2.0, 3.0]],
            &[[1.0, 1.0, 1.0], [1.0e-16, 1.0, 1.0], [-1.0, 1.0, 1.0]],
            &[
                [0.1, 0.2, 0.3],
                [0.4, -0.5, 0.6],
                [-0.1, 0.2, 0.3],
                [1.0e-15, 0.7, -0.9],
            ],
            &[[1.0, 0.0, 5.0], [3.0, 4.0, 0.0]],
            // Exact midpoint/tie boundary where EFT conservatively declines.
            &[[1.0, 1.0, 1.0], [f64::EPSILON * 0.25, 1.0, 1.0]],
            // Subnormal product where EFT declines and falls back to ExactSignedSum.
            &[[1.0e-200, 1.0e-120, 1.0], [1.0, 2.0, 3.0]],
        ];
        for terms in cases {
            let mut eft = EftSum::<32>::new();
            let mut ok = true;
            for &[a, b, c] in *terms {
                ok &= eft.add_product3(a, b, c);
            }
            if ok {
                if let Some(got) = eft.finish_finite() {
                    assert_eq!(
                        Some(got.get().to_bits()),
                        exact_triple_sum(terms),
                        "{terms:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn separable_product_sum_fast_paths_match_exact_signed_sum() {
        let pairs: &[(&[f64], &[f64], f64)] = &[
            (&[], &[1.0, 2.0], 3.0),
            (&[1.0, -1.0], &[2.0, 3.0], 5.0),
            (&[1.0, 2.0], &[3.0, 4.0], 0.0),
            (&[1.0, 1.0e-16, -1.0], &[0.5, 0.25], 7.0),
            (&[1.5, -0.75], &[2.25, 0.125], -3.5),
            (&[1.0 + f64::EPSILON, -1.0], &[1.0, 1.0e-16], 1.0),
            (&[1.0e-200, 2.0e-200], &[1.0e-120, 1.0e-120], 1.0),
        ];
        for &(left, right, factor) in pairs {
            let LaneSum::Settled(got) = separable_product_sum(left, right, factor) else {
                panic!("expected settled for {left:?}, {right:?}, {factor}");
            };
            let mut exact = ExactSignedSum::default();
            for &l in left {
                for &r in right {
                    exact.add_factors([l, r, factor]);
                }
            }
            let expected = exact
                .finish()
                .and_then(|v| v.finite().ok())
                .map(|v| v.get().to_bits());
            let actual = got.and_then(|v| v.finite().ok()).map(|v| v.get().to_bits());
            assert_eq!(actual, expected, "{left:?} x {right:?} * {factor}");
        }
    }

    #[test]
    fn add_factors_short_circuits_zero_after_nonzero_factors() {
        let mut s1 = ExactSignedSum::default();
        s1.add_factors([1.25, 2.5, 0.0]);
        s1.add_factors([3.0, 4.0]);
        let mut s2 = ExactSignedSum::default();
        s2.add_factors([3.0, 4.0]);
        assert_eq!(
            s1.finite_sum().map(|v| v.get().to_bits()),
            s2.finite_sum().map(|v| v.get().to_bits())
        );
    }

    #[test]
    fn dot3_eft_exact_matches_exact_signed_sum_bit_for_bit() {
        let cases: &[([f64; 3], [f64; 3])] = &[
            ([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]),
            ([0.3, 0.4, 0.5], [0.3, 0.4, 0.5]),
            ([0.6, 0.8, 0.0], [-0.8, 0.6, 0.0]),
            ([1.0, 1.0e-16, -1.0], [1.0, 1.0, 1.0]),
            ([0.1, 0.2, 0.3], [0.7, -0.5, 0.9]),
            (
                [1.0 + f64::EPSILON * 0.5, 1.0, 0.0],
                [1.0, f64::EPSILON * 0.5, 0.0],
            ),
            ([1.0e-200, 0.0, 0.0], [1.0e-120, 0.0, 0.0]),
            ([1.0e200, 0.0, 0.0], [1.0e200, 0.0, 0.0]),
            (
                [1.0, 0.0, 0.0],
                [1.0, f64::EPSILON * 0.25, f64::EPSILON * 0.25],
            ),
            ([1.0, 0.0, 0.0], [1.0, -f64::EPSILON * 0.25, 0.0]),
        ];
        for &(left, right) in cases {
            if let Some(got) = super::dot3_eft_exact(left, right) {
                let mut exact = ExactSignedSum::default();
                for (a, b) in left.into_iter().zip(right) {
                    exact.add_product(a, b);
                }
                let want = exact.finite_sum().unwrap();
                assert_eq!(
                    got.get().to_bits(),
                    want.get().to_bits(),
                    "{left:?} . {right:?}"
                );
            }
        }
    }
}
