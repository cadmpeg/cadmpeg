// SPDX-License-Identifier: Apache-2.0
//! Fixture edits rebuild identity admission before the rows become readable.

use super::{SegmentRow, SegmentRows};
use crate::feature::definitions::{
    FeatureBoundedCurveSegment, FeatureCenteredLineSegment, FeatureCircleSegment,
    FeatureConicSegment, FeatureOpaqueSegment, FeaturePointSegment, FeatureReferenceLineSegment,
    FeatureSegment,
};

impl SegmentRows {
    fn replace_family(
        &mut self,
        belongs: impl Fn(&SegmentRow) -> bool,
        replacement: impl IntoIterator<Item = SegmentRow>,
    ) {
        *self = self
            .iter()
            .filter(|row| !belongs(row))
            .cloned()
            .chain(replacement)
            .collect();
    }
}

/// Defines the method that edits the rows of one family and admits the table
/// again.
macro_rules! family_edits {
    ($($edit:ident, $family:ident, $variant:ident, $row:ty;)*) => {
        impl SegmentRows {
            $(
                pub(crate) fn $edit<R>(&mut self, edit: impl FnOnce(&mut Vec<$row>) -> R) -> R {
                    let mut rows = self.$family().cloned().collect();
                    let result = edit(&mut rows);
                    self.replace_family(
                        |row| matches!(row, SegmentRow::$variant(_)),
                        rows.into_iter().map(SegmentRow::$variant),
                    );
                    result
                }
            )*
        }
    };
}

family_edits! {
    edit_ordinary, ordinary, Ordinary, FeatureSegment;
    edit_circles, circles, Circle, FeatureCircleSegment;
    edit_points, points, Point, FeaturePointSegment;
    edit_centered_lines, centered_lines, CenteredLine, FeatureCenteredLineSegment;
    edit_reference_lines, reference_lines, ReferenceLine, FeatureReferenceLineSegment;
    edit_bounded_curves, bounded_curves, BoundedCurve, FeatureBoundedCurveSegment;
    edit_conics, conics, Conic, FeatureConicSegment;
    edit_opaque, opaque, Opaque, FeatureOpaqueSegment;
}
