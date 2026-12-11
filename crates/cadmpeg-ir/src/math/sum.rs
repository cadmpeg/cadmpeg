// SPDX-License-Identifier: Apache-2.0
//! Finite sums with an exact-product fallback for floating-point range loss.

use crate::scalar::{FiniteReal, NonZeroReal};

/// A finite dot product with an exact-product fallback for range loss or cancellation.
///
/// A non-finite input, and a sum outside the finite range, leave the dot
/// product non-finite; it then carries the plain left-to-right sum of the
/// products.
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

/// The dot product where it is the plain left-to-right sum of the products,
/// as [`fast_dot`] states it; none where [`finite_dot`] decides otherwise.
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

// The smallest exponent a finite `f64` significand carries. Every exponent
// this module handles is biased by it, which keeps the biased value unsigned
// and makes the product shift below a `usize` with no conversion.
const MIN_SIGNIFICAND_EXPONENT: i32 = -1074;

// Four finite factors need at most 212 significand bits. The accumulator
// includes their entire exponent range, 64 low guard bits for rounded scaled
// terms, and enough high carry bits for any addressable collection of terms.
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

/// Borrowed word window over either the inline or wide accumulator storage.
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

/// The accumulator words `low..high`. Every word outside them is zero on both
/// sides, so a scan of the accumulator reads only these.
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

    /// Widen the window over the words `low..high`.
    fn include(&mut self, low: usize, high: usize) {
        self.low = self.low.min(low);
        self.high = self.high.max(high);
    }

    fn words(self) -> std::ops::Range<usize> {
        self.low..self.high.max(self.low)
    }
}

/// The largest biased significand exponent a finite `f64` states. The field is
/// eleven bits wide and a finite value never reaches the all-ones field, and
/// biasing by [`MIN_SIGNIFICAND_EXPONENT`] subtracts one more.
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

/// The least power of two a [`ScaledExponent`] holds. `ExactSignedSum::finish`
/// states `EXACT_PRODUCT_EXPONENT + highest_bit + 1` with `highest_bit` at
/// least zero, which is below everything `scaled_finite` can state.
const MIN_SCALED_EXPONENT: i32 = EXACT_PRODUCT_EXPONENT + 1;

/// The greatest power of two a [`ScaledExponent`] holds.
/// `ExactSignedSum::finish` states `EXACT_PRODUCT_EXPONENT + highest_bit + 2`
/// in its rounding-carry arm, with `highest_bit` at most one below the
/// accumulator's bit width.
// resource-cap: MAX_SCALED_EXPONENT = N
const MAX_SCALED_EXPONENT: i32 = EXACT_PRODUCT_EXPONENT + EXACT_SUM_WORDS_I32 * 64 + 1;

/// The power of two that scales a [`ScaledValue`]'s mantissa back to the value.
///
/// The field is private and the type has no constructor of its own, so the two
/// construction expressions in [`ScaledValue::of_nonzero`] and
/// [`ExactSignedSum::finish`] are the only values that exist. Neither reads an
/// exponent from outside, and the four `const` assertions below state that
/// both reach only `MIN_SCALED_EXPONENT..=MAX_SCALED_EXPONENT`.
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
    /// The exponent shift that rescales a value in this frame into `other`'s.
    ///
    /// Plain `-`: both sides lie in `MIN_SCALED_EXPONENT..=MAX_SCALED_EXPONENT`,
    /// so the difference is at most `MAX_SCALED_EXPONENT - MIN_SCALED_EXPONENT`
    /// in magnitude.
    fn difference(self, other: Self) -> i32 {
        self.0 - other.0
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ScaledValue {
    sign: f64,
    mantissa: f64,
    pub(crate) exponent: ScaledExponent,
}

impl ScaledValue {
    /// Twice a positive interval width whose half-width is finite. The
    /// exponent is at most one above a finite binary64 exponent.
    pub(crate) fn doubled(self) -> Self {
        Self {
            exponent: ScaledExponent(self.exponent.0 + 1),
            ..self
        }
    }

    pub(crate) fn exponent(self) -> i32 {
        self.exponent.0
    }

    pub(crate) fn rescale(self, exponent: i32) -> Option<FiniteReal> {
        super::scale_power_of_two(
            self.sign * self.mantissa,
            self.exponent.0.checked_sub(exponent)?,
        )
    }

    /// The value, rescaled into the frame whose exponent is `scale_exponent`.
    pub(crate) fn scaled_by(self, scale_exponent: ScaledExponent) -> f64 {
        super::scale_power_of_two(
            self.sign * self.mantissa,
            self.exponent.difference(scale_exponent),
        )
        .map_or(self.sign * f64::INFINITY, FiniteReal::get)
    }
    /// The value, or the signed infinity it overflows to. The mantissa is
    /// finite and nonzero, so only the scaling can leave the finite range.
    pub(crate) fn finite(self) -> Result<FiniteReal, f64> {
        super::scale_power_of_two(self.sign * self.mantissa, self.exponent.0)
            .ok_or(self.sign * f64::INFINITY)
    }

    /// `self / denominator`, or the signed infinity the quotient overflows
    /// to. Both mantissas are in `[0.5, 1)`, so their ratio is finite and
    /// nonzero, and the exponent difference lies in the `ScaledExponent` span:
    /// only the final scaling can leave the finite range.
    pub(crate) fn quotient(self, denominator: Self) -> Result<FiniteReal, f64> {
        let ratio = self.sign * denominator.sign * (self.mantissa / denominator.mantissa);
        super::scale_power_of_two(ratio, self.exponent.difference(denominator.exponent))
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
        let mut exponent = self.exponent.0 + i32::from(doubled);
        for denominator in denominators {
            mantissa /= denominator.sign * denominator.mantissa;
            exponent -= denominator.exponent.0;
        }
        super::scale_power_of_two(mantissa, exponent).ok_or(mantissa.signum() * f64::INFINITY)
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
        super::power_of_two_product(
            self.sign * denominator.sign * (self.mantissa / denominator.mantissa),
            self.exponent.difference(denominator.exponent) + exponent_shift,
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
    pub(crate) fn of_nonzero(value: NonZeroReal) -> Self {
        // The least subnormal magnitude is `2^-1074`; raised, it is `2^-1010`,
        // above the least normal magnitude `2^-1022`.
        const RAISE: i32 = 64;
        let value = value.get();
        let (normal, raised) = if value.abs() < f64::MIN_POSITIVE {
            (value * 2.0_f64.powi(RAISE), RAISE)
        } else {
            (value, 0)
        };
        let bits = normal.to_bits();
        // The mask keeps eleven bits, so the field is an `i32` by
        // construction; a normal field is at least one.
        let field_bits = ((bits >> 52) & 0x7ff).to_le_bytes();
        // endian-exception: reconstructed-scalar
        let field = i32::from(u16::from_le_bytes([field_bits[0], field_bits[1]]));
        let significand = (1_u64 << 52) | (bits & ((1_u64 << 52) - 1));
        Self {
            sign: if bits >> 63 != 0 { -1.0 } else { 1.0 },
            // The hidden bit and fraction encode the exact normalized mantissa.
            mantissa: f64::from_bits((1022_u64 << 52) | (significand & ((1_u64 << 52) - 1))),
            exponent: ScaledExponent(
                field - 1 + MIN_SIGNIFICAND_EXPONENT + MAX_SIGNIFICAND_BITS - raised,
            ),
        }
    }

    /// The scaled form of the exact product of nonzero finite factors,
    /// rounded once as [`ExactSignedSum::finish`] rounds the same product.
    ///
    /// The accumulator holds the one product on the side its sign names, and
    /// every factor's significand is nonzero, so that side is the product's
    /// magnitude and has a highest set bit. Nothing is checked.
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

/// The index of the highest set bit of a nonzero magnitude whose nonzero
/// words lie in `window`.
///
/// `word` indexes `EXACT_SUM_WORDS` words of 64 bits, so a bit index of the
/// accumulator is a `u16`. `checked_ilog2` answers `None` for a zero word,
/// which `rposition` has already excluded; the `?` states that rather than
/// asserting it.
fn highest_bit(magnitude: Words<'_>, window: Window) -> Option<u16> {
    let words = window.words();
    let start = (words.start.max(magnitude.base) - magnitude.base).min(magnitude.slice.len());
    let end = (words.end.max(magnitude.base) - magnitude.base).min(magnitude.slice.len());
    let offset = magnitude.slice[start..end]
        .iter()
        .rposition(|value| *value != 0)?;
    let word = magnitude.base + start + offset;
    u16::try_from(
        word * 64
            + cadmpeg_core::decode::index_from_u32(
                magnitude.slice[start + offset].checked_ilog2()?,
            ),
    )
    .ok()
}

/// The sign, the integer significand, and the significand's exponent biased by
/// [`MIN_SIGNIFICAND_EXPONENT`], of a finite `f64`.
///
/// The biased exponent is a `u16`: the field is eleven bits wide, and a finite
/// value never reaches the all-ones field, so the biased value is at most 2045.
fn finite_significand(value: f64) -> Option<(bool, u64, u16)> {
    if !value.is_finite() {
        return None;
    }
    let bits = value.to_bits();
    let negative = bits >> 63 != 0;
    // The mask keeps eleven bits, so the field is a `u16` by construction.
    let exponent_field = u16::try_from((bits >> 52) & 0x7ff).ok()?;
    let fraction = bits & ((1_u64 << 52) - 1);
    if exponent_field == 0 {
        (fraction != 0).then_some((negative, fraction, 0))
    } else {
        // A normal value's exponent is `field - 1075`, which is
        // `field - 1` once biased by `MIN_SIGNIFICAND_EXPONENT`.
        Some((negative, (1_u64 << 52) | fraction, exponent_field - 1))
    }
}

/// Add `value` at word `index`, carrying upwards, and widen `window` over every
/// word written.
fn add_word_wide(
    words: &mut [u64; EXACT_SUM_WORDS],
    window: &mut Window,
    low: usize,
    index: usize,
    value: u64,
) {
    let (sum, mut carry) = words[index].overflowing_add(value);
    words[index] = sum;
    let mut index = index + 1;
    while carry {
        let (sum, next) = words[index].overflowing_add(1);
        words[index] = sum;
        carry = next;
        index += 1;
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
            wide.positive[base..base + SMALL_SUM_WORDS].copy_from_slice(&positive);
            wide.negative[base..base + SMALL_SUM_WORDS].copy_from_slice(&negative);
            self.storage = Accumulator::Wide(wide);
        }
    }

    fn add_word(&mut self, negative: bool, index: usize, value: u64) {
        if value == 0 {
            return;
        }
        if matches!(self.storage, Accumulator::Empty) {
            let base = (index.max(2) - 2).min(EXACT_SUM_WORDS - SMALL_SUM_WORDS);
            self.storage = Accumulator::Small {
                base,
                positive: [0; SMALL_SUM_WORDS],
                negative: [0; SMALL_SUM_WORDS],
            };
        }
        if let Accumulator::Small { base, .. } = self.storage {
            if index < base || index >= base + SMALL_SUM_WORDS {
                self.promote_to_wide();
            }
        }
        self.add_limbs(negative, index, &[value]);
    }

    fn add_shifted(&mut self, negative: bool, value: u128, shift: usize) {
        let bytes = value.to_le_bytes();
        // endian-exception: reconstructed-scalar
        let low = u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]);
        // endian-exception: reconstructed-scalar
        let high = u64::from_le_bytes([
            bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15],
        ]);
        for (limb_index, limb) in [low, high].into_iter().enumerate() {
            if limb == 0 {
                continue;
            }
            let bit = shift + limb_index * 64;
            let word = bit / 64;
            let remainder = bit % 64;
            if remainder == 0 {
                self.add_word(negative, word, limb);
            } else {
                self.add_word(negative, word, limb << remainder);
                self.add_word(negative, word + 1, limb >> (64 - remainder));
            }
        }
    }

    pub(crate) fn add_product(&mut self, left: f64, right: f64) {
        self.add_factors([left, right]);
    }

    pub(crate) fn add_factors<const N: usize>(&mut self, factors: [f64; N]) {
        // All callers supply at most four factors, the tensor-product point case.
        assert!(N <= 4);
        // `product[..words]` holds the product of the significands multiplied
        // so far. A factor whose significand is the implicit bit alone is a
        // power of two; it scales the product by its exponent and multiplies
        // nothing. Either way the product times `2^exponent` is the exact
        // product of the factors read so far.
        let mut product = [0_u64; 4];
        let mut words = 0;
        let mut negative = false;
        let mut exponent = 0_i32;
        for factor in factors {
            let Some((sign, significand, biased)) = finite_significand(factor) else {
                return;
            };
            negative ^= sign;
            exponent += MIN_SIGNIFICAND_EXPONENT + i32::from(biased);
            if words == 0 {
                product[0] = significand;
                words = 1;
                continue;
            }
            if significand == 1 << 52 {
                exponent += 52;
                continue;
            }
            let mut carry = 0_u128;
            for word in &mut product[..words] {
                let value = u128::from(*word) * u128::from(significand) + carry;
                let bytes = value.to_le_bytes();
                // endian-exception: reconstructed-scalar
                *word = u64::from_le_bytes([
                    bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
                ]);
                carry = value >> 64;
            }
            // A product of `k` significands, each below `2^53`, fits in `k`
            // words, so the carry is the next word. The first factor fills
            // one word and at most three more multiply it.
            let bytes = carry.to_le_bytes();
            // endian-exception: reconstructed-scalar
            product[words] = u64::from_le_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
            ]);
            if product[words] != 0 {
                words += 1;
            }
        }
        let Ok(shift) = usize::try_from(exponent - EXACT_PRODUCT_EXPONENT) else {
            self.invalid = true;
            return;
        };
        // The product shifted onto word boundaries, least significant word
        // first.
        let remainder = shift % 64;
        let mut limbs = [0_u64; 5];
        for (index, word) in product[..words].iter().enumerate() {
            limbs[index] |= word << remainder;
            if remainder != 0 {
                limbs[index + 1] = word >> (64 - remainder);
            }
        }
        let mut low = 0;
        let mut high = words + usize::from(remainder != 0);
        while high > low && limbs[high - 1] == 0 {
            high -= 1;
        }
        while low < high && limbs[low] == 0 {
            low += 1;
        }
        self.add_limbs(negative, shift / 64 + low, &limbs[low..high]);
    }

    /// Add `limbs`, least significant first, from word `index` upwards. A
    /// value inside the inline window is added in one carry chain, and a wide
    /// accumulator takes each nonzero limb directly. Otherwise each limb goes
    /// through [`Self::add_word`], which leaves the accumulator in one of those
    /// two shapes before it adds.
    fn add_limbs(&mut self, negative: bool, index: usize, limbs: &[u64]) {
        if let Accumulator::Small {
            base,
            positive,
            negative: neg,
        } = &mut self.storage
        {
            let base = *base;
            if index >= base && index + limbs.len() <= base + SMALL_SUM_WORDS {
                let target = if negative { neg } else { positive };
                let mut cursor = index - base;
                let mut carry = false;
                for limb in limbs {
                    let (sum, first) = target[cursor].overflowing_add(*limb);
                    let (sum, second) = sum.overflowing_add(u64::from(carry));
                    target[cursor] = sum;
                    carry = first || second;
                    cursor += 1;
                }
                while carry && cursor < SMALL_SUM_WORDS {
                    let (sum, next) = target[cursor].overflowing_add(1);
                    target[cursor] = sum;
                    carry = next;
                    cursor += 1;
                }
                if !carry {
                    self.window.include(index, base + cursor);
                    return;
                }
                self.promote_to_wide();
                if let Accumulator::Wide(wide) = &mut self.storage {
                    let target = if negative {
                        &mut wide.negative
                    } else {
                        &mut wide.positive
                    };
                    add_word_wide(target, &mut self.window, index, base + SMALL_SUM_WORDS, 1);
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

    /// Add a rounded extended-range sum times a finite coefficient. Rational
    /// quotient derivatives use this to subtract weight derivatives before division.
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
        let product = u128::from(significand) * u128::from(factor_significand);
        let shift = value.exponent.0
            + 2 * MIN_SIGNIFICAND_EXPONENT
            + i32::from(exponent)
            + i32::from(factor_exponent)
            - EXACT_PRODUCT_EXPONENT;
        let shift = usize::try_from(shift).ok()?;
        if shift + 128 >= EXACT_SUM_WORDS * 64 {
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
        if self.invalid {
            return None;
        }
        let window = self.window;
        let Some((negative, magnitude)) = self.signed_difference() else {
            return Some(FiniteReal::ZERO);
        };
        let highest = highest_bit(magnitude, window)?;
        let highest_bit = usize::from(highest);
        if highest_bit >= SUBNORMAL_UNIT_BIT + 52 {
            return rounded_magnitude(negative, magnitude, window.low, highest)?
                .finite()
                .ok();
        }
        let mut units = 0_u64;
        if highest_bit >= SUBNORMAL_UNIT_BIT {
            units = bit_field(
                magnitude,
                SUBNORMAL_UNIT_BIT,
                highest_bit + 1 - SUBNORMAL_UNIT_BIT,
            );
        }
        let guard = bit_is_set(magnitude, SUBNORMAL_UNIT_BIT - 1);
        let sticky = any_bit_below(magnitude, window.low, SUBNORMAL_UNIT_BIT - 1);
        if guard && (sticky || units & 1 != 0) {
            units += 1;
        }
        if units == 0 {
            return Some(FiniteReal::ZERO);
        }
        FiniteReal::subnormal_units(negative, units)
    }

    /// Returns the sign and the magnitude of `positive - negative`, or `None`
    /// when the two accumulators are equal. The magnitude is written over the
    /// larger side, and its nonzero words lie in the window.
    ///
    /// The comparison that names the larger accumulator is the only route to
    /// the subtraction below, so the minuend is never the smaller side and the
    /// loop cannot leave a borrow in the highest word. Splitting the
    /// comparison from the subtraction would state that relation as an
    /// assertion instead of holding it.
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
        let range = (words.start - base)..(words.end - base);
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

fn bit_is_set(words: Words<'_>, bit: usize) -> bool {
    words.get(bit / 64) & (1_u64 << (bit % 64)) != 0
}

/// The `count` bits of `words` from bit `low` upwards, `count` at most 64,
/// with bit `low` as the least significant.
fn bit_field(words: Words<'_>, low: usize, count: usize) -> u64 {
    let (word, offset) = (low / 64, low % 64);
    let mut field = words.get(word) >> offset;
    if offset != 0 && word + 1 < EXACT_SUM_WORDS {
        field |= words.get(word + 1) << (64 - offset);
    }
    if count < 64 {
        field & ((1_u64 << count) - 1)
    } else {
        field
    }
}

/// Whether any bit of `words` below `bit` is set, when every word below word
/// `low` is zero.
fn any_bit_below(words: Words<'_>, low: usize, bit: usize) -> bool {
    let (word, offset) = (bit / 64, bit % 64);
    let scan_low = low.min(word);
    let start = (scan_low.max(words.base) - words.base).min(words.slice.len());
    let end = (word.max(words.base) - words.base).min(words.slice.len());
    words.slice[start..end].iter().any(|value| *value != 0)
        || words.get(word) & ((1_u64 << offset) - 1) != 0
}

/// The scaled form of an accumulator magnitude whose highest set bit is
/// `highest_bit`, rounded to 53 bits, half to even, with `negative` as its
/// sign. Every word below word `low` is zero.
fn rounded_magnitude(
    negative: bool,
    magnitude: Words<'_>,
    low: usize,
    highest_bit: u16,
) -> Option<ScaledValue> {
    let keep = (highest_bit + 1).min(53);
    let mut significand = bit_field(
        magnitude,
        usize::from(highest_bit + 1 - keep),
        usize::from(keep),
    );
    if keep == 53 {
        let guard_bit = highest_bit
            .checked_sub(keep)
            .is_some_and(|bit| bit_is_set(magnitude, usize::from(bit)));
        let sticky = highest_bit
            .checked_sub(keep)
            .is_some_and(|bit| any_bit_below(magnitude, low, usize::from(bit)));
        if guard_bit && (sticky || significand & 1 != 0) {
            significand += 1;
            if significand == 1_u64 << 53 {
                return Some(ScaledValue {
                    sign: if negative { -1.0 } else { 1.0 },
                    mantissa: 0.5,
                    exponent: ScaledExponent(EXACT_PRODUCT_EXPONENT + i32::from(highest_bit) + 2),
                });
            }
        }
    }
    Some(ScaledValue {
        sign: if negative { -1.0 } else { 1.0 },
        mantissa: cadmpeg_core::convert::f64_from_u64(significand)?
            * super::normal_power_of_two(-i32::from(keep))?,
        exponent: ScaledExponent(EXACT_PRODUCT_EXPONENT + i32::from(highest_bit) + 1),
    })
}

/// The scaled form of a finite nonzero value; a zero or non-finite value has
/// none.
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

/// [`scaled_ratio_products`] in the extended exponent range.
fn extended_ratio_products<const N: usize>(
    value: FiniteReal,
    denominator: FiniteReal,
    factors: [FiniteReal; N],
) -> Option<[FiniteReal; N]> {
    // A finite value has a scaled form exactly when it is not zero.
    let (Some(value), Some(denominator)) =
        (scaled_finite(value.get()), scaled_finite(denominator.get()))
    else {
        return Some([FiniteReal::ZERO; N]);
    };
    // Both significands are in `[0.5, 1)`, so the ratio is in `(0.5, 2)` and
    // every product below stays normal until `scale_power_of_two` states it.
    let ratio = value.sign * denominator.sign * (value.mantissa / denominator.mantissa);
    // Plain `+`: the difference lies inside the `ScaledExponent` span and a
    // factor's exponent inside the `f64` range.
    let exponent = value.exponent.difference(denominator.exponent);
    let mut products = [FiniteReal::ZERO; N];
    for (product, factor) in products.iter_mut().zip(factors) {
        let Some(factor) = scaled_finite(factor.get()) else {
            continue;
        };
        *product = super::scale_power_of_two(
            ratio * factor.sign * factor.mantissa,
            exponent + factor.exponent.0,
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

/// The most values [`separable_product_sum`] takes from each side: the
/// support of a degree 15 basis.
const SEPARABLE_VALUES: usize = 16;

/// The sum of the products `left[i] · right[j] · factor` over every pair,
/// settled as [`ExactSignedSum::finish`] rounds it; [`LaneSum::Replay`] where
/// a side has more than [`SEPARABLE_VALUES`] values or a value or partial sum
/// that is not finite.
///
/// The exact sum is `factor · (Σ left) · (Σ right)`. Each side is summed
/// exactly into a short expansion, and only the products of the expansion
/// components enter the accumulator, which holds the same exact value as
/// the products of every pair would and so rounds it the same way.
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
    if let ([left], [right], 1.0) = (left, right, factor) {
        // One rounding of a product that stays normal is the rounding of its
        // exact value to 53 bits.
        let product = left * right;
        if product.is_finite() && product.abs() >= 2.0 * f64::MIN_POSITIVE {
            return LaneSum::Settled(scaled_finite(product));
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
/// elimination), and return its length; none where a value or a partial sum
/// is not finite, or where `values` do not fit.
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
            if !sum.is_finite() {
                return None;
            }
            carried = sum;
            if error != 0.0 {
                terms[kept] = error;
                kept += 1;
            }
        }
        if carried != 0.0 {
            terms[kept] = carried;
            kept += 1;
        }
        len = kept;
    }
    Some(len)
}

#[inline]
fn two_sum(x: f64, y: f64) -> (f64, f64) {
    let sum = x + y;
    let b_virtual = sum - x;
    let err = (x - (sum - b_virtual)) + (y - b_virtual);
    (sum, err)
}

/// Exact error-free dot product via FMA `two_prod` and Shewchuk expansion for
/// up to three normal-range products when plain binary64 cancels. Returns
/// `None` on subnormal/overflow risk or tie-breaking boundaries.
///
/// Kept out of line so that the plain pass of [`fast_dot`] stays small
/// enough to inline into its callers.
#[inline(never)]
fn exact_small_dot<const N: usize>(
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
                write += 1;
            }
        }
        if q != 0.0 {
            if !q.is_normal() {
                return false;
            }
            exp[write] = q;
            write += 1;
        }
        len = write;
        true
    };
    for index in 0..N {
        let a = coefficients[index];
        let b = components[index];
        if a == 0.0 || b == 0.0 {
            continue;
        }
        let p = products[index];
        let abs_p = p.abs();
        if !(SAFE_LOW..=SAFE_HIGH).contains(&abs_p) {
            return None;
        }
        let e = a.mul_add(b, -p);
        if !push(p) || !push(e) {
            return None;
        }
    }
    if len == 0 {
        return Some(FiniteReal::ZERO);
    }
    let hi = exp[len - 1];
    if !hi.is_normal() {
        return None;
    }
    if len == 1 {
        return FiniteReal::new(hi);
    }
    let mut tail_abs = 0.0_f64;
    for &term in &exp[..len - 1] {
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

/// The left-to-right sum of the products from `0.0`, and the largest product
/// magnitude; none when the sum is not finite, or when a product with nonzero
/// factors lies below the normal range, where it may have rounded before it
/// reached the sum.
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

/// The outcome of [`product_sum`].
pub(crate) enum ProductSum {
    /// A term is absent, or a factor is not finite. The sum has no value.
    Undefined,
    /// The terms cancel to exactly zero.
    Zero,
    /// The sum, in the extended exponent range.
    Value(ScaledValue),
}

impl ProductSum {
    /// The two outcomes `ExactSignedSum::finish` and `scaled_finite` state,
    /// whose `None` is an exact zero.
    fn from_scaled(value: Option<ScaledValue>) -> Self {
        match value {
            Some(value) => Self::Value(value),
            None => Self::Zero,
        }
    }
}

/// Sum products without losing a finite result to an intermediate exponent.
/// Ordinary inputs use f64 arithmetic; range loss and cancellation replay the
/// same terms through the exact accumulator.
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

/// The f64 pass of [`product_sum`] over several sums whose terms share their
/// leading factors. Lane `k` of a term is the product of the shared factors
/// and then `lanes[k]`, formed in that order, so every product, partial sum
/// and range test of a lane is the one `product_sum` forms for the terms
/// `[shared.., lanes[k]]`.
#[derive(Clone, Copy)]
pub(crate) struct LaneProductSums<const LANES: usize> {
    sum: [f64; LANES],
    /// The largest magnitude of a lane product.
    largest: [f64; LANES],
    /// The smallest magnitude of a lane product or of a product of shared
    /// factors that a lane product is formed from.
    smallest: [f64; LANES],
}

impl<const LANES: usize> Default for LaneProductSums<LANES> {
    fn default() -> Self {
        Self {
            sum: [0.0; LANES],
            largest: [0.0; LANES],
            smallest: [f64::INFINITY; LANES],
        }
    }
}

impl<const LANES: usize> LaneProductSums<LANES> {
    /// Add one term. `None` states a factor that is not finite, for which
    /// `product_sum` leaves the sum undefined.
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

    /// [`Self::add`] for a term whose factors are all finite.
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
        // A zero lane factor adds negative zero, which leaves the sum
        // unchanged, so each lane takes the same steps without a branch.
        for (lane, factor) in lanes.into_iter().enumerate() {
            let live = factor != 0.0;
            let lane_product = product * factor;
            let term = if live { lane_product } else { -0.0 };
            let low = if live {
                smaller(smallest, lane_product.abs())
            } else {
                f64::INFINITY
            };
            self.sum[lane] += term;
            self.largest[lane] = larger(self.largest[lane], term.abs());
            self.smallest[lane] = smaller(self.smallest[lane], low);
        }
    }

    /// Each lane's sum where the f64 pass states it, or its replay.
    pub(crate) fn finish(&self) -> [LaneSum; LANES] {
        std::array::from_fn(|lane| {
            let (sum, largest) = (self.sum[lane], self.largest[lane]);
            // A product outside the normal range, and a sum that left the
            // finite range, which no later finite term brings back.
            let outside =
                self.smallest[lane] < f64::MIN_POSITIVE || largest > f64::MAX || !sum.is_finite();
            let exact = outside || (largest != 0.0 && sum.abs() / largest < f64::EPSILON);
            if exact {
                LaneSum::Replay
            } else {
                LaneSum::Settled(scaled_finite(sum))
            }
        })
    }
}

/// The smaller of two magnitudes that are not NaN.
#[inline]
fn smaller(left: f64, right: f64) -> f64 {
    if right < left {
        right
    } else {
        left
    }
}

/// The larger of two magnitudes that are not NaN.
#[inline]
fn larger(left: f64, right: f64) -> f64 {
    if right > left {
        right
    } else {
        left
    }
}

/// A lane of [`LaneProductSums`] after its f64 pass.
#[derive(Clone, Copy)]
pub(crate) enum LaneSum {
    /// The f64 pass states the sum. `None` is an exact zero.
    Settled(Option<ScaledValue>),
    /// A product left the normal range or the sum cancelled: `product_sum`
    /// replays the lane's terms through [`ExactSignedSum`].
    Replay,
}

#[cfg(test)]
mod tests;
