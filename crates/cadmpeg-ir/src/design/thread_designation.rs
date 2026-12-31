// SPDX-License-Identifier: Apache-2.0
//! The standard designations that hole and thread records write.

use super::units::UnitSymbol;

/// A thread designation, by the parts of its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadDesignation<'a> {
    /// `M<diameter>x<pitch>`, in millimetres.
    Metric {
        /// The diameter text.
        diameter: &'a str,
        /// The pitch text.
        pitch: &'a str,
    },
    /// `<size>-<count> UNC` or `UNF`, in inches and threads per inch.
    Unified {
        /// The size text.
        size: &'a str,
        /// The threads per inch.
        count: &'a str,
    },
}

impl<'a> ThreadDesignation<'a> {
    /// The parts of `text`. A format that writes a blank as another character
    /// replaces it first.
    #[must_use]
    pub fn read(text: &'a str) -> Option<Self> {
        if let Some(metric) = text.strip_prefix('M') {
            let (diameter, pitch) = metric.split_once(['x', 'X'])?;
            return Some(Self::Metric {
                diameter: diameter.trim(),
                pitch: pitch.trim(),
            });
        }
        let (size, thread) = text.split_once('-')?;
        let (count, series) = thread.split_once(' ')?;
        matches!(series, "UNC" | "UNF").then_some(Self::Unified { size, count })
    }

    /// The diameter in millimetres, from `size`: the number that the diameter
    /// or size text states.
    #[must_use]
    pub fn diameter_millimetres(&self, size: f64) -> f64 {
        match self {
            Self::Metric { .. } => size,
            Self::Unified { .. } => size * UnitSymbol::In.canonical().0,
        }
    }

    /// The pitch in millimetres, from `step`: the number that the pitch or
    /// thread count text states.
    #[must_use]
    pub fn pitch_millimetres(&self, step: f64) -> f64 {
        match self {
            Self::Metric { .. } => step,
            Self::Unified { .. } => UnitSymbol::In.canonical().0 / step,
        }
    }
}

fn whole(text: &str) -> Option<u32> {
    text.bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| text.parse().ok())
        .flatten()
}

/// A nominal inch size: a fraction of two positive whole numbers, else what
/// `decimal` reads.
pub fn inch_size(text: &str, decimal: impl FnOnce(&str) -> Option<f64>) -> Option<f64> {
    let Some((numerator, denominator)) = text.split_once('/') else {
        return decimal(text);
    };
    let part = |text| whole(text).filter(|value| *value > 0).map(f64::from);
    Some(part(numerator)? / part(denominator)?)
}

/// The size in inches of a Unified thread of `threads` per inch. `#n` is the
/// number size n (ASME B1.1), and so is a bare n up to 12 with 24 threads or
/// more, which no size of n inches has.
pub fn unified_size(
    size: &str,
    threads: f64,
    decimal: impl FnOnce(&str) -> Option<f64>,
) -> Option<f64> {
    let number = match size.strip_prefix('#') {
        Some(number) => Some(whole(number)?),
        None => whole(size).filter(|number| *number <= 12 && threads >= 24.0),
    };
    match number {
        Some(number) => Some(f64::from(number.checked_mul(13)?.checked_add(60)?) / 1000.0),
        None => inch_size(size, decimal),
    }
}
