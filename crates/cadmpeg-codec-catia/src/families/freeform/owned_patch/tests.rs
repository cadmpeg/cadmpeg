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
fn bridge_radius_accepts_owner_chart_middle_and_terminal_controls() {
    for (middle, terminal) in [
        ([0x03, 0x05], [0x01, 0x05]),
        ([0x05, 0x05], [0x01, 0x05]),
        ([0x03, 0x05], [0x05, 0x05]),
    ] {
        let mut payload = vec![0x85, 0x15, 0x11, 0x0d, 0x09, 0x05, 0x11, 0x05];
        payload.extend_from_slice(&2.5_f64.to_le_bytes());
        payload.extend_from_slice(&middle);
        payload.extend_from_slice(&0.0_f64.to_le_bytes());
        payload.extend_from_slice(&terminal);
        assert_eq!(
            super::bridge_radius(&payload, false).map(|(_, radius)| radius),
            Some(2.5),
            "middle={middle:x?}, terminal={terminal:x?}"
        );
    }
    let mut sheet_payload = vec![0x85, 0x15, 0x11, 0x0d, 0x09, 0x05, 0x11, 0x05];
    sheet_payload.extend_from_slice(&2.5_f64.to_le_bytes());
    sheet_payload.extend_from_slice(&[0x01, 0x03]);
    sheet_payload.extend_from_slice(&0.0_f64.to_le_bytes());
    sheet_payload.extend_from_slice(&[0x01, 0x09]);
    assert_eq!(
        super::bridge_radius(&sheet_payload, true).map(|(_, radius)| radius),
        Some(2.5)
    );
    assert!(super::bridge_radius(&sheet_payload, false).is_none());
}
