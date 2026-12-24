// SPDX-License-Identifier: Apache-2.0
//! Faces on a swept surface that is written as its solved form.

use cadmpeg_test_support::swept::RevolvedSheet;

use crate::test_support::exchange::{decode_source, written_step};
use crate::StepSchema;

/// The distance that 1e-6 radian makes on the sheet, and the rounding of the file.
const ON_EDGE: f64 = 1.1e-5;

#[test]
fn the_edges_of_a_revolution_stay_on_its_written_spline() {
    for sheet in [RevolvedSheet::CYLINDER, RevolvedSheet::CONE] {
        let (text, _) = written_step(&sheet.model(), StepSchema::Ap214);
        assert!(text.contains("B_SPLINE_SURFACE"));
        let gap = sheet.boundary_gap(decode_source(text).ir());
        assert!(gap < ON_EDGE, "{sheet:?}: {gap}");
    }
}
