// SPDX-License-Identifier: Apache-2.0
//! The class-`30` and class-`31` records of the B family, which offset a
//! surface (`docs/formats/catia.md` §6.5).

use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::IncreasingParameterInterval;

use crate::wire::bytes::{
    allocation_reference, compact_int, f64_le, read_f64_array, AllocationReference,
};
use crate::wire::records::ConsolidatedFamily;

/// The class of the result record for each result kind of a class-`30` record.
const RESULT_CLASSES: [(ConsolidatedFamily, u8); 9] = [
    (ConsolidatedFamily::B, 0x31),
    (ConsolidatedFamily::B, 0x28),
    (ConsolidatedFamily::B, 0x2a),
    (ConsolidatedFamily::B, 0x2b),
    (ConsolidatedFamily::B, 0x29),
    (ConsolidatedFamily::B, 0x27),
    (ConsolidatedFamily::A, 0x32),
    (ConsolidatedFamily::B, 0x2d),
    (ConsolidatedFamily::B, 0x2c),
];

/// A class-`30` construction use or a class-`31` offset of a surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::families) struct OffsetRecord {
    /// The record that states the offset surface itself. Class `31` has none.
    pub(in crate::families) result: Option<AllocationReference>,
    pub(in crate::families) support: AllocationReference,
    /// `None` when the bytes after the references have another form. The
    /// references do not need them.
    pub(in crate::families) scalars: Option<OffsetScalars>,
}

/// The fields of an offset record after its references.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::families) struct OffsetScalars {
    /// Signed distance from the support along its normal.
    pub(in crate::families) distance: FiniteReal,
    /// The family and class of the result record. Class `31` has none.
    pub(in crate::families) result_class: Option<(ConsolidatedFamily, u8)>,
    /// The U and V limits in the chart of the support.
    pub(in crate::families) limits: [IncreasingParameterInterval; 2],
}

impl OffsetRecord {
    /// Read the payload of a record of `class` `30` or `31`.
    pub(in crate::families) fn read(class: u8, payload: &[u8]) -> Option<Self> {
        let mut at = 0;
        let result = match class {
            0x30 => Some(allocation_reference(payload, &mut at)?),
            0x31 => None,
            _ => return None,
        };
        Some(Self {
            result,
            support: allocation_reference(payload, &mut at)?,
            scalars: OffsetScalars::read(result.is_some(), payload.get(at..)?),
        })
    }
}

impl OffsetScalars {
    fn read(has_result: bool, tail: &[u8]) -> Option<Self> {
        let distance = f64_le(tail, 0)?;
        let mut at = 8;
        let result_class = if has_result {
            let kind = if tail.len() == 42 {
                at += 2;
                u32::from(View::u16_le_at(tail, 8)?)
            } else {
                compact_int(tail, &mut at)?
            };
            Some(*RESULT_CLASSES.get(usize::try_from(kind).ok()?)?)
        } else {
            None
        };
        let limits = read_f64_array::<4>(tail, at)?.map(FiniteReal::get);
        if at + 32 != tail.len() {
            return None;
        }
        // Class `30` stores the limits by axis, and class `31` by corner.
        let by_axis = if has_result {
            limits
        } else {
            [limits[0], limits[2], limits[1], limits[3]]
        };
        Some(Self {
            distance,
            result_class,
            limits: [
                IncreasingParameterInterval::new([by_axis[0], by_axis[1]])?,
                IncreasingParameterInterval::new([by_axis[2], by_axis[3]])?,
            ],
        })
    }

    /// The limits as end points.
    pub(in crate::families) fn bounds(&self) -> [[f64; 2]; 2] {
        self.limits.map(IncreasingParameterInterval::endpoints)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(references: &[u8], distance: f64, kind: &[u8], limits: [f64; 4]) -> Vec<u8> {
        let mut bytes = references.to_vec();
        bytes.extend(distance.to_le_bytes());
        bytes.extend(kind);
        bytes.extend(limits.map(f64::to_le_bytes).concat());
        bytes
    }

    #[test]
    fn a_construction_use_states_its_result_class_in_two_widths() {
        for (kind, class) in [
            (&[0x15][..], (ConsolidatedFamily::B, 0x27)),
            (&[2, 0], (ConsolidatedFamily::B, 0x2a)),
        ] {
            let bytes = payload(&[0x09, 0x05], -2.5, kind, [0.0, 10.0, -5.0, 5.0]);
            let offset = OffsetRecord::read(0x30, &bytes).expect("two references");
            assert_eq!(offset.result.map(|result| result.value), Some(2));
            assert_eq!(offset.support.value, 1);
            let scalars = offset.scalars.expect("a construction-use tail");
            assert_eq!(scalars.distance.get(), -2.5);
            assert_eq!(scalars.result_class, Some(class));
            assert_eq!(scalars.bounds(), [[0.0, 10.0], [-5.0, 5.0]]);
        }
        for (kind, class) in (0_u8..).zip(RESULT_CLASSES) {
            for kind in [&[4 * kind + 1][..], &[kind, 0]] {
                let bytes = payload(&[0x05, 0x05], 4.0, kind, [-1.0, 1.0, -2.0, 2.0]);
                let offset = OffsetRecord::read(0x30, &bytes).expect("two references");
                let scalars = offset.scalars.expect("a construction-use tail");
                assert_eq!(scalars.result_class, Some(class));
            }
        }
    }

    #[test]
    fn an_offset_stores_its_limits_by_corner() {
        let bytes = payload(&[0x08, 0x34, 0x12], -2.0, &[], [0.0, -1.0, 4.0, 3.0]);
        let offset = OffsetRecord::read(0x31, &bytes).expect("one reference");
        assert_eq!(offset.result, None);
        assert_eq!(offset.support.value, 0x1234);
        let scalars = offset.scalars.expect("an offset tail");
        assert_eq!(scalars.distance.get(), -2.0);
        assert_eq!(scalars.result_class, None);
        assert_eq!(scalars.bounds(), [[0.0, 4.0], [-1.0, 3.0]]);
    }

    #[test]
    fn a_tail_of_another_form_leaves_the_references() {
        let references = [0x05, 0x09];
        for bytes in [
            references.to_vec(),
            payload(&references, 4.0, &[0x02], [-1.0, 1.0, -2.0, 2.0]),
            payload(&references, 4.0, &[0x25], [-1.0, 1.0, -2.0, 2.0]),
            payload(&references, 4.0, &[9, 0], [-1.0, 1.0, -2.0, 2.0]),
            payload(&references, 4.0, &[0x01], [1.0, 1.0, -2.0, 2.0]),
            payload(&references, f64::NAN, &[0x01], [-1.0, 1.0, -2.0, 2.0]),
            payload(&references, 4.0, &[0x01, 0, 0], [-1.0, 1.0, -2.0, 2.0]),
        ] {
            let offset = OffsetRecord::read(0x30, &bytes).expect("two references");
            assert_eq!(offset.support.value, 2);
            assert_eq!(offset.scalars, None);
        }
        assert_eq!(OffsetRecord::read(0x30, &references[..1]), None);
    }
}
