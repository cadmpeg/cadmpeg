//! Bounded byte cursor for CATIA record payloads.
//!
//! It backs the reference-token reader (`object_ref`) and the finite-checked
//! scalar and compound reads (`f64`, `point3`, `vector3`, `unit3`, `skip`)
//! that drive the analytic surface frame readers in `analytic.rs`.

use cadmpeg_core::decode::View;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};

/// A cursor over a CATIA record payload, tracking an absolute byte offset.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cursor<'a> {
    view: View<'a>,
}

impl<'a> Cursor<'a> {
    /// Creates a cursor positioned at `position` within `bytes`.
    ///
    /// `None` states a position past the payload: it names no byte of
    /// `bytes`, and the payload's own end is a position, so a cursor there is
    /// a cursor with nothing left to read rather than one that refuses. The
    /// caller states what a position outside the payload means for its
    /// record.
    pub(crate) fn new_at(bytes: &'a [u8], position: usize) -> Option<Self> {
        let mut view = View::over_retained(bytes);
        view.seek(position)?;
        Some(Self { view })
    }

    /// Returns the absolute cursor offset.
    pub(super) fn position(&self) -> usize {
        self.view.position()
    }

    /// Reads the reference token at the cursor, advancing past it. See
    /// `wire::tokens::object_ref`.
    pub(super) fn object_ref(&mut self) -> Option<u32> {
        let mut view = self.view;
        let value = object_ref(&mut view)?;
        self.view = view;
        Some(value)
    }
}

/// Reads the reference token of `wire::tokens::object_ref` from `view`. A
/// token that does not read can leave the view past its first bytes.
pub(crate) fn object_ref(view: &mut View<'_>) -> Option<u32> {
    let lead = view.u8()?;
    if lead >= 0x80 {
        return Some(u32::from(lead - 0x80));
    }
    if !matches!(lead, 0x08 | 0x10 | 0x18 | 0x20 | 0x28 | 0x30 | 0x38) {
        return None;
    }
    let mut value = 0;
    for (flag, shift) in [(0x08, 0), (0x10, 8), (0x20, 16)] {
        if lead & flag != 0 {
            value |= u32::from(view.u8()?) << shift;
        }
    }
    Some(value)
}

/// Finite-checked scalar and compound reads.
///
/// The analytic surface readers (`analytic.rs`) consume `f64`, `point3`,
/// `vector3`, `unit3`, and `skip`, backed by the private `f64_raw` helper.
impl Cursor<'_> {
    /// Advances past `count` bytes, failing if they run past the end.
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

    /// Reads three finite `f64` components as a point.
    pub(crate) fn point3(&mut self) -> Option<FinitePoint3> {
        FinitePoint3::new(Point3::new(
            self.f64_raw()?,
            self.f64_raw()?,
            self.f64_raw()?,
        ))
    }

    /// Reads three finite `f64` components as a vector, without normalising.
    pub(crate) fn vector3(&mut self) -> Option<FiniteVector3> {
        FiniteVector3::new(Vector3::new(
            self.f64_raw()?,
            self.f64_raw()?,
            self.f64_raw()?,
        ))
    }

    /// Reads three finite `f64` components and normalises them to a unit
    /// direction, failing on a degenerate (near-zero-length) vector.
    pub(crate) fn unit3(&mut self) -> Option<UnitVector3> {
        UnitVector3::normalized(self.vector3()?.get())
    }
}

#[cfg(test)]
mod tests {
    use super::Cursor;

    #[test]
    fn an_object_reference_advances_past_its_token() {
        let mut position = 0;
        let mut cursor =
            Cursor::new_at(&[0x28, 0x34, 0x02], position).expect("a position inside the payload");
        assert_eq!(cursor.object_ref(), Some(0x02_0034));
        position = cursor.position();
        assert_eq!(position, 3);
    }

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
