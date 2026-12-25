// SPDX-License-Identifier: Apache-2.0
//! Design content IGES has no place for is left out and reported; the shape
//! beside it is written (§3.4, Content the target cannot hold).

use super::partial::tetrahedron;
use super::write_at;
use crate::test_support::decode;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::design::with_design_content;

use crate::IgesVersion;

/// The tetrahedron without entity labels or levels.
fn tetrahedron_without_design_content() -> CadIr {
    let mut ir = tetrahedron();
    ir.model.attributes.clear();
    ir.model.presentation_layers.clear();
    ir
}

#[test]
fn a_solid_with_design_content_is_written_and_the_content_reported() {
    let mut ir = tetrahedron_without_design_content();
    with_design_content(&mut ir);

    let (report, bytes) = write_at(&ir, IgesVersion::V5_3);
    let omitted = report
        .losses
        .iter()
        .filter(|loss| loss.code.namespace() == "export")
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        omitted,
        [
            "the iges write does not represent model arena `attributes`: 1 record(s) omitted",
            "the iges write does not represent model arena `design.parameters`: 1 record(s) omitted",
        ]
    );
    let decoded = decode(bytes);
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 4);
}
