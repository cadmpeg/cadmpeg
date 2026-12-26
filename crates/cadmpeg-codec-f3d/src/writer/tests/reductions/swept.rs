// SPDX-License-Identifier: Apache-2.0
//! Faces on a swept surface whose construction has no native record.

use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_test_support::swept::RevolvedSheet;

use super::write;

/// The distance that 1e-6 radian makes on the sheet, and the rounding of the file.
const ON_EDGE: f64 = 1.1e-5;

#[test]
fn the_edges_of_a_revolution_stay_on_its_written_spline() {
    for sheet in [RevolvedSheet::CYLINDER, RevolvedSheet::CONE] {
        let (_, decoded) = write(&sheet.model());
        for construction in &decoded.geometry.procedural_surfaces {
            let definition = construction.definition();
            assert!(!matches!(
                definition,
                ProceduralSurfaceDefinition::Revolution(_)
            ));
        }
        let gap = sheet.boundary_gap(&decoded);
        assert!(gap < ON_EDGE, "{sheet:?}: {gap}");
    }
}
