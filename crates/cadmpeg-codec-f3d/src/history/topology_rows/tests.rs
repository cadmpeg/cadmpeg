// SPDX-License-Identifier: Apache-2.0

use super::plane_of_face;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalPlane, AsmHistoricalTopology,
};
use cadmpeg_ir::math::{Point3, Vector3};

#[test]
fn a_face_has_a_plane_where_one_row_binds_its_surface_and_one_row_states_the_plane() {
    let binding = |entity, carrier| AsmHistoricalCarrierBinding { entity, carrier };
    let plane = |surface, height| AsmHistoricalPlane {
        surface,
        origin: Point3::new(0.0, 0.0, height),
        normal: Vector3::new(0.0, 0.0, 1.0),
    };
    let topology = AsmHistoricalTopology {
        face_surfaces: vec![
            binding(1, 10),
            binding(2, 10),
            binding(2, 11),
            binding(3, 12),
            binding(4, 13),
        ]
        .into(),
        surface_planes: vec![
            plane(10, 0.0),
            plane(11, 1.0),
            plane(12, 0.0),
            plane(12, 1.0),
        ]
        .into(),
        ..Default::default()
    };
    let surface = |face| plane_of_face(&topology, face).map(|plane| plane.surface);
    assert_eq!(surface(1), Some(10));
    assert_eq!(surface(2), None, "two surfaces");
    assert_eq!(surface(3), None, "two planes");
    assert_eq!(surface(4), None, "no plane");
    assert_eq!(surface(5), None, "no surface");
}
