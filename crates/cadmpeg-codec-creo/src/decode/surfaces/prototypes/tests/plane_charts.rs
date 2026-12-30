// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

use crate::decode::source_carriers::SourceUnitCarriers;

/// The planes that the named prototype of plane 7 places and marks as charted.
fn prototype_planes(local_system: &[u8]) -> (Vec<SurfaceGeometry>, Vec<u32>) {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    payload.extend_from_slice(b"srf_prim_ptr(plane)\0\xe0\x02local_sys\0\xf9\x04\x03");
    payload.extend_from_slice(local_system);
    payload.extend_from_slice(b"\xe0\x00parent_feats\0\xf8\x01\x04");
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");
    let data = crate::test_support::build_prt("c", &[("ND:0:VisibGeom:0", payload)]);
    let scan = crate::container::scan_bytes_ok(data);
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut carriers = SourceUnitCarriers::default();
    crate::decode::with_service_context(|ctx| {
        super::super::transfer_first_instance_prototype_surfaces(
            ctx,
            &scan,
            &mut ir,
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut Vec::new(),
            &mut carriers,
        )
    })
    .expect("transfer the named prototype");
    let planes = ir
        .geometry
        .surfaces
        .into_iter()
        .map(|surface| surface.geometry)
        .collect();
    (planes, carriers.prototype_plane_ids().collect())
}

#[test]
fn a_complete_named_plane_prototype_states_the_chart_of_its_row() {
    let (planes, charted) =
        prototype_planes(&[0x10, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x10, 0x18, 0xe5]);
    let [SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane))] = planes.as_slice() else {
        panic!("one plane from the named prototype");
    };
    assert_eq!(
        *plane.frame().reference().as_raw(),
        cadmpeg_ir::math::Vector3::new(-1.0, 0.0, 0.0)
    );
    assert_eq!(charted, [7]);
}

#[test]
fn a_named_plane_prototype_without_its_last_row_states_no_chart() {
    let (planes, charted) = prototype_planes(&[0x10, 0x18, 0xe5, 0x0f, 0x18, 0xe5]);
    assert!(planes.is_empty());
    assert!(charted.is_empty());
}
