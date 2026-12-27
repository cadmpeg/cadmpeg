// SPDX-License-Identifier: Apache-2.0
//! Faces on a swept surface, which the writer states as its solved form.

use cadmpeg_test_support::swept::RevolvedSheet;

use super::written;

/// The distance that 1e-6 radian makes on the sheet, and rounding.
const ON_EDGE: f64 = 1.1e-5;

#[test]
fn the_edges_of_a_revolution_stay_on_its_written_spline() {
    for sheet in [RevolvedSheet::CYLINDER, RevolvedSheet::CONE] {
        let (read, losses) = written(&sheet.model());
        assert_eq!(read.geometry.faces.len(), 1, "{sheet:?}: {losses:?}");
        let gap = sheet.boundary_gap(&read);
        assert!(gap < ON_EDGE, "{sheet:?}: {gap}");
    }
}
