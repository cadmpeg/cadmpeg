// SPDX-License-Identifier: Apache-2.0
//! Carriers the source states as a basis and a placement.

use cadmpeg_ir::topology::BodyKind;

use crate::test_support::placed_carriers::with_placed_carriers;

#[test]
fn a_placed_carrier_is_written_in_model_coordinates() {
    let cube = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture");
    let (_, direct) = super::write(&cube);
    let (report, decoded) = super::write(&with_placed_carriers(cube));
    assert_eq!(decoded.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(decoded.geometry.faces.len(), 6, "{:#?}", report.losses);
    assert_eq!(decoded.geometry.surfaces, direct.geometry.surfaces);
    assert_eq!(decoded.geometry.curves, direct.geometry.curves);
    assert!(!super::charges(&report, "f3d/writer.face-omitted"));
}
