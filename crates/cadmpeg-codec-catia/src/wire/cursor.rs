//! Bounded byte cursor for CATIA record payloads.
//!
//! It backs the reference-token reader (`object_ref`) and the finite-checked
//! scalar and compound reads (`f64`, `point3`, `vector3`, `unit3`, `skip`)
//! that drive the analytic surface frame readers in `analytic.rs`.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

#[derive(Debug, Clone, Copy)]
pub(crate) struct Cursor<'a> {
    view: View<'a>,
}

impl<'a> Cursor<'a> {
    pub(crate) fn new_at(bytes: &'a [u8], position: usize) -> Option<Self> {
        let mut view = View::over_retained(bytes);
        view.seek(position)?;
        Some(Self { view })
    }

    pub(super) fn position(&self) -> usize {
        self.view.position()
    }

    pub(super) fn object_ref(&mut self) -> Option<u32> {
        let mut view = self.view;
        let value = object_ref(&mut view)?;
        self.view = view;
        Some(value)
    }
}

pub(crate) fn object_ref(view: &mut View<'_>) -> Option<u32> {
    let lead = view.u8()?;
    if lead >= 0x80 {
        return Some(u32::from(lead.checked_sub(0x80)?));
    }
    if !matches!(lead, 0x08 | 0x10 | 0x18 | 0x20 | 0x28 | 0x30 | 0x38) {
        return None;
    }
    let mut value = 0_u32;
    for (flag, shift) in [(0x08_u8, 0_u32), (0x10, 8), (0x20, 16)] {
        if lead & flag != 0 {
            value |= u32::from(view.u8()?).checked_shl(shift)?;
        }
    }
    Some(value)
}

/// Finite-checked scalar and compound reads.
///
/// The analytic surface readers (`analytic.rs`) consume `f64`, `point3`,
/// `vector3`, `unit3`, and `skip`, backed by the private `f64_raw` helper.
impl Cursor<'_> {
    pub(crate) fn skip(&mut self, count: usize) -> Option<()> {
        self.view.skip(count)
    }

    /// Reads an eight-byte little-endian `f64` without a finiteness check.
    fn f64_raw(&mut self) -> Option<f64> {
        self.view.f64_le()
    }

    /// Reads a finite eight-byte little-endian `f64`, rejecting NaN/infinity.
    pub(crate) fn f64(&mut self) -> Option<FiniteReal> {
        FiniteReal::new(self.f64_raw()?)
    }

    pub(crate) fn pair(&mut self) -> Option<[f64; 2]> {
        Some([self.f64()?.get(), self.f64()?.get()])
    }

    pub(crate) fn point3(&mut self) -> Option<FinitePoint3> {
        FinitePoint3::new(Point3::new(
            self.f64_raw()?,
            self.f64_raw()?,
            self.f64_raw()?,
        ))
    }

    pub(crate) fn vector3(&mut self) -> Option<FiniteVector3> {
        FiniteVector3::new(Vector3::new(
            self.f64_raw()?,
            self.f64_raw()?,
            self.f64_raw()?,
        ))
    }

    pub(crate) fn unit3(&mut self) -> Option<UnitVector3> {
        UnitVector3::normalized(self.vector3()?.get())
    }
}

#[cfg(test)]
mod tests {
    use super::Cursor;

    #[test]
    fn new_at_refuses_a_position_past_the_payload() {
        let bytes = [0x05u8, 0x08, 0x2a];
        assert!(
            Cursor::new_at(&bytes, 0).is_some(),
            "the first byte is a position"
        );
        assert!(
            Cursor::new_at(&bytes, bytes.len()).is_some(),
            "the payload's end is a position with nothing left to read"
        );
        assert!(Cursor::new_at(&bytes, bytes.len() + 1).is_none());
        assert!(Cursor::new_at(&bytes, usize::MAX).is_none());
        assert!(Cursor::new_at(&[], 1).is_none());
    }
}
