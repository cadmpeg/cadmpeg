// SPDX-License-Identifier: Apache-2.0

use crate::test_support::test_geometry::xy_plane;
#[test]
fn resolved_visible_body_roster_keeps_pool_surfaces_as_scoped_supports() {
    use super::*;
    use cadmpeg_ir::geometry::Surface;
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::SourceGeometryRole;

    let bytes = [0xb2, 0x13, 0x5b, 0, 5, 0xb2, 0x13, 0x5b, 0, 5];
    let sources = vec![
        vec![SourceExtent::within(&bytes, 0, 5).expect("selected source")],
        vec![SourceExtent::within(&bytes, 5, 10).expect("other source")],
    ];
    let records = crate::wire::records::consolidated_records_in_sources(&bytes, &sources)
        .expect("body records");
    let geometry = xy_plane(Point3::new(0.0, 0.0, 0.0));
    for (ends, role) in [
        (None, None),
        (Some(vec![1]), Some(SourceGeometryRole::Support)),
        (Some(vec![2]), None),
    ] {
        let mut ir = CadIr::empty();
        for index in 0..3 {
            ir.geometry.surfaces.push(Surface {
                source_object: Some(
                    crate::assemble::cgm_source_key("surface", index).expect("source identity"),
                ),
                ..Surface::new(
                    SurfaceId::mint(format!("catia:test:surface#{index}")).expect("surface id"),
                    geometry.clone(),
                )
            });
        }
        let selection =
            ends.map(
                |allocation_ends| crate::container::body_selection::BodySelection {
                    source: 0,
                    allocation_ends,
                },
            );
        crate::test_support::with_service_context(|ctx| {
            append(
                &mut ir,
                &mut AnnotationBuilder::new(),
                &Stream {
                    data: &bytes,
                    sources: &sources,
                    records: &records,
                    selection: selection.as_ref(),
                },
                &BTreeMap::from([(0, 0), (4, 1), (5, 2)]),
                &mut crate::nurbs::LaneRefusals::new(),
                &mut FamilyEntityAdmission::new(ctx),
            )
        })
        .expect("body selection");
        assert_eq!(ir.geometry.surfaces.len(), 3);
        for (index, surface) in ir.geometry.surfaces.iter().enumerate() {
            assert_eq!(surface.geometry, geometry);
            assert_eq!(
                surface
                    .source_object
                    .as_ref()
                    .expect("source")
                    .geometry_role,
                if index < 2 { role } else { None }
            );
        }
    }
}

#[test]
fn bridge_radius_enforces_backward_distance_and_sheet_control_pairings() {
    let payload = |middle: [u8; 2], terminal: [u8; 2]| {
        let mut bytes = vec![0x85, 0x15, 0x11, 0x0d, 0x09, 0x05, 0x11, 0x05];
        bytes.extend_from_slice(&2.5_f64.to_le_bytes());
        bytes.extend_from_slice(&middle);
        bytes.extend_from_slice(&0.0_f64.to_le_bytes());
        bytes.extend_from_slice(&terminal);
        bytes
    };
    assert_eq!(
        super::bridge_radius(&payload([0x03, 0x05], [0x01, 0x05]), false).map(|(_, r)| r),
        Some(2.5)
    );
    for (middle, terminal) in [
        ([0x05, 0x05], [0x01, 0x05]),
        ([0x03, 0x05], [0x05, 0x05]),
        ([0x01, 0x03], [0x01, 0x09]),
    ] {
        assert!(
            super::bridge_radius(&payload(middle, terminal), false).is_none(),
            "backward-distance accepted middle={middle:x?}, terminal={terminal:x?}"
        );
    }
    for (middle, terminal) in [
        ([0x01, 0x03], [0x01, 0x09]),
        ([0x01, 0x03], [0x01, 0x05]),
        ([0x01, 0x05], [0x01, 0x05]),
        ([0x03, 0x05], [0x01, 0x05]),
        ([0x05, 0x03], [0x01, 0x05]),
    ] {
        assert_eq!(
            super::bridge_radius(&payload(middle, terminal), true).map(|(_, r)| r),
            Some(2.5),
            "sheet rejected middle={middle:x?}, terminal={terminal:x?}"
        );
    }
    for (middle, terminal) in [
        ([0x01, 0x03], [0x05, 0x05]),
        ([0x03, 0x05], [0x05, 0x05]),
        ([0x05, 0x05], [0x05, 0x05]),
        ([0x03, 0x05], [0x01, 0x09]),
    ] {
        assert!(
            super::bridge_radius(&payload(middle, terminal), true).is_none(),
            "sheet accepted middle={middle:x?}, terminal={terminal:x?}"
        );
    }
}
