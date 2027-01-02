// SPDX-License-Identifier: Apache-2.0
//! Checked shifted scalar atoms and their decoded values.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ShiftedBinary64([u8; 8], FiniteReal);

impl Eq for ShiftedBinary64 {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LocatedBinary64 {
    pub(crate) scalar: ShiftedBinary64,
    pub(crate) offset: usize,
}

impl ShiftedBinary64 {
    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        Self::try_from(<[u8; 8]>::try_from(bytes).ok()?).ok()
    }

    pub(crate) fn raw(self) -> [u8; 8] {
        self.0
    }

    pub(crate) fn as_bytes(&self) -> &[u8; 8] {
        &self.0
    }

    pub(crate) fn value(self) -> FiniteReal {
        self.1
    }

    pub(crate) fn from_wire(value: f64, raw: [u8; 8]) -> Result<Self, &'static str> {
        super::check_wire(
            Self::try_from(raw).ok(),
            |a| a.value().get() == value,
            "raw_scalars must contain shifted binary64 markers",
            "scalars must match raw_scalars",
        )
    }
}

impl TryFrom<[u8; 8]> for ShiftedBinary64 {
    type Error = &'static str;

    fn try_from(bytes: [u8; 8]) -> Result<Self, Self::Error> {
        if !is_shifted_ieee_f64_marker(bytes[0]) {
            return Err("raw_scalars must contain shifted binary64 markers");
        }
        let mut decoded = bytes;
        decoded[0] = decoded[0]
            .checked_add(0x10_u8)
            .ok_or("raw_scalars must contain shifted binary64 markers")?;
        // endian-exception: reconstructed-scalar
        let value = f64::from_be_bytes(decoded);
        let value =
            FiniteReal::new(value).ok_or("raw_scalars must contain shifted binary64 markers")?;
        Ok(Self(bytes, value))
    }
}

pub(super) fn is_shifted_ieee_f64_marker(marker: u8) -> bool {
    matches!(marker, 0x20..=0x3f | 0xa0..=0xbf)
}

pub(super) fn is_shifted_ieee_f32_marker(marker: u8) -> bool {
    matches!(marker, 0x40..=0x5f | 0xc0..=0xdf)
}

pub(super) struct ShiftedFourBytes {
    pub(super) raw: [u8; 4],
    pub(super) decoded: [u8; 4],
}

pub(super) fn shifted_four_bytes(bytes: &[u8]) -> Option<ShiftedFourBytes> {
    let raw = <[u8; 4]>::try_from(bytes).ok()?;
    if !is_shifted_ieee_f32_marker(raw[0]) {
        return None;
    }
    let decoded0 = raw[0].checked_sub(0x10_u8)?;
    Some(ShiftedFourBytes {
        raw,
        decoded: [decoded0, raw[1], raw[2], raw[3]],
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ShiftedBinary32([u8; 4], FiniteReal);

impl Eq for ShiftedBinary32 {}

impl ShiftedBinary32 {
    pub(crate) fn from_wire(value: f64, raw: [u8; 4]) -> Result<Self, &'static str> {
        super::check_wire(
            Self::read(&raw),
            |s| s.value().get() == value,
            "raw_values must contain shifted binary32 atoms",
            "values must match raw_values atoms",
        )
    }

    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        let atom = shifted_four_bytes(bytes)?;
        // endian-exception: reconstructed-scalar
        let value = FiniteReal::new(f64::from(f32::from_be_bytes(atom.decoded)))?;
        Some(Self(atom.raw, value))
    }

    pub(crate) fn raw(self) -> [u8; 4] {
        self.0
    }

    pub(super) fn as_bytes(&self) -> &[u8; 4] {
        &self.0
    }

    pub(crate) fn value(self) -> FiniteReal {
        self.1
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShiftedScalar {
    Binary32(ShiftedBinary32),
    Binary64(ShiftedBinary64),
}

impl ShiftedScalar {
    pub(crate) fn from_wire(value: f64, raw: &[u8]) -> Result<Self, &'static str> {
        super::check_wire(
            Self::read(raw),
            |s| s.raw().len() == raw.len() && s.value().get() == value,
            "raw_values must contain shifted scalar atoms",
            "values must match exact raw_values atoms",
        )
    }

    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        match PayloadScalarAtom::read(bytes)? {
            PayloadScalarAtom::Zero => None,
            PayloadScalarAtom::Binary32(atom) => Some(Self::Binary32(atom)),
            PayloadScalarAtom::Binary64(atom) => Some(Self::Binary64(atom)),
        }
    }

    pub(crate) fn value(self) -> FiniteReal {
        match self {
            Self::Binary32(atom) => atom.value(),
            Self::Binary64(atom) => atom.value(),
        }
    }

    pub(crate) fn raw(&self) -> &[u8] {
        match self {
            Self::Binary32(atom) => atom.as_bytes(),
            Self::Binary64(atom) => atom.as_bytes(),
        }
    }
}

/// Wire spelling of a scalar atom's derived width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PayloadScalarEncoding {
    Zero,
    Binary32,
    Binary64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PayloadScalarAtom {
    Zero,
    Binary32(ShiftedBinary32),
    Binary64(ShiftedBinary64),
}

impl PayloadScalarAtom {
    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        let &first = bytes.first()?;
        if first == 0 {
            Some(Self::Zero)
        } else if is_shifted_ieee_f32_marker(first) {
            ShiftedBinary32::read(bytes.get(..4)?).map(Self::Binary32)
        } else if is_shifted_ieee_f64_marker(first) {
            ShiftedBinary64::read(bytes.get(..8)?).map(Self::Binary64)
        } else {
            None
        }
    }

    pub(crate) fn value(self) -> FiniteReal {
        match self {
            Self::Zero => FiniteReal::ZERO,
            Self::Binary32(atom) => atom.value(),
            Self::Binary64(atom) => atom.value(),
        }
    }

    pub(crate) fn raw(&self) -> &[u8] {
        match self {
            Self::Zero => &[0],
            Self::Binary32(atom) => &atom.0,
            Self::Binary64(atom) => &atom.0,
        }
    }

    pub(crate) fn encoding(self) -> PayloadScalarEncoding {
        match self {
            Self::Zero => PayloadScalarEncoding::Zero,
            Self::Binary32(_) => PayloadScalarEncoding::Binary32,
            Self::Binary64(_) => PayloadScalarEncoding::Binary64,
        }
    }

    pub(crate) fn from_wire(
        value: f64,
        encoding: PayloadScalarEncoding,
        raw: &[u8],
    ) -> Result<Self, &'static str> {
        accept_scalar(
            Self::read(raw),
            &(raw.len(), encoding, value),
            |atom| (atom.raw().len(), atom.encoding(), atom.value().get()),
            [
                "raw_values must contain complete scalar atoms",
                "raw_values must contain exactly one scalar atom per entry",
                "encodings must match raw_values",
                "values must match raw_values",
            ],
        )
    }
}

/// The atom read from a stated entry, if the entry states its width, encoding
/// and value. The errors are for an unread atom and for each of the three.
pub(crate) fn accept_scalar<A, E: PartialEq>(
    atom: Option<A>,
    stated: &(usize, E, f64),
    found: impl FnOnce(&A) -> (usize, E, f64),
    [unread, width, encoding, value]: [&'static str; 4],
) -> Result<A, &'static str> {
    let atom = atom.ok_or(unread)?;
    let found = found(&atom);
    if found.0 != stated.0 {
        return Err(width);
    }
    if found.1 != stated.1 {
        return Err(encoding);
    }
    if found.2 != stated.2 {
        return Err(value);
    }
    Ok(atom)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepeatedScalar<O> {
    pub(crate) scalar: ShiftedBinary64,
    pub(crate) witness_offsets: [O; 2],
}
