// SPDX-License-Identifier: Apache-2.0

use crate::decode::operation::ExtrudeExtent;
use crate::decode::sweep::extent::{
    blind_extrusion_from_carriers, generated_bounded_cylinder_extent,
    generated_nurbs_translation_extent, generated_rectilinear_plane_extent, ExtrusionCarrierSpan,
};
use crate::decode::sweep::planes::{
    generated_cap_plane_extent, ordered_parallel_cap_extent, plane_travel,
};
use crate::plane::PlaneEquation;
use crate::test_support::feature_entity_table;
use crate::test_support::positional_cylinder_frame;
use crate::test_support::table_entry;
use crate::test_support::{cylinder_geometry, model_surface, plane_geometry, surface_row};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::NonZeroLength;

#[test]
fn terminal_plane_orients_oppositely_parameterized_extrusion_carriers() {
    let carriers = [
        ExtrusionCarrierSpan {
            starts: vec![[0.0, 5.5, 0.0]],
            vector: [0.0, 2.0, 0.0],
        },
        ExtrusionCarrierSpan {
            starts: vec![[4.0, 7.5, 0.0]],
            vector: [0.0, -2.0, 0.0],
        },
    ];
    let terminal_plane = [([0.0, 7.5, 0.0], [0.0, 1.0, 0.0])];
    assert_eq!(
        blind_extrusion_from_carriers(&carriers, &terminal_plane, None, None),
        Some((
            ExtrudeExtent::OneSided(NonZeroLength::new(2.0).expect("nonzero length fixture")),
            [0.0, 1.0, 0.0],
        ))
    );

    let reversed = [
        ExtrusionCarrierSpan {
            starts: vec![[4.0, 7.5, 0.0]],
            vector: [0.0, -2.0, 0.0],
        },
        ExtrusionCarrierSpan {
            starts: vec![[0.0, 5.5, 0.0]],
            vector: [0.0, 2.0, 0.0],
        },
    ];
    assert_eq!(
        blind_extrusion_from_carriers(&reversed, &terminal_plane, None, None),
        blind_extrusion_from_carriers(&carriers, &terminal_plane, None, None)
    );
    assert!(blind_extrusion_from_carriers(&carriers, &[], None, None).is_none());
}

#[test]
fn stored_end_cap_orients_a_unidirectional_carrier() {
    let carriers = [ExtrusionCarrierSpan {
        starts: vec![[0.0, -1.0, 0.0]],
        vector: [0.0, 2.0, 0.0],
    }];
    let end = PlaneEquation {
        origin: [0.0, -1.0, 0.0],
        normal: [0.0, -1.0, 0.0],
    };
    let planes = [(end.origin, end.normal)];
    assert_eq!(
        blind_extrusion_from_carriers(&carriers, &planes, None, Some(end)),
        Some((
            ExtrudeExtent::OneSided(NonZeroLength::new(2.0).expect("nonzero length fixture")),
            [0.0, -1.0, 0.0],
        ))
    );
    let other_end = PlaneEquation {
        origin: [0.0, 1.0, 0.0],
        ..end
    };
    assert_eq!(
        blind_extrusion_from_carriers(&carriers, &planes, None, Some(other_end)),
        Some((
            ExtrudeExtent::OneSided(NonZeroLength::new(2.0).expect("nonzero length fixture")),
            [0.0, 1.0, 0.0],
        ))
    );
}

#[test]
fn end_cap_role_accepts_an_owned_nonvisible_start_and_unlinked_side() {
    use crate::feature::entity::FeatureEntityTable;
    use crate::surface::{ExtrusionVariant, SurfaceKind};
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.entity_tables.push(FeatureEntityTable::new(
        7,
        29,
        vec![
            table_entry(31, 204, None),
            table_entry(32, 203, None),
            table_entry(33, 200, Some(5)),
            table_entry(34, 200, None),
        ],
        &std::collections::BTreeSet::from([32, 33, 34]),
        0,
    ));
    let row = |id, kind| surface_row(id, kind, 7, 0);
    scan.surfaces
        .nonvisible_rows
        .push(row(31, SurfaceKind::Plane));
    scan.surfaces.rows.extend([
        row(32, SurfaceKind::Plane),
        row(
            33,
            SurfaceKind::Extrusion(ExtrusionVariant::TabulatedCylinder),
        ),
        row(
            34,
            SurfaceKind::Extrusion(ExtrusionVariant::TabulatedCylinder),
        ),
    ]);
    let carrier = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 2.0)],
                vec![Point3::new(1.0, 1.0, 0.0), Point3::new(1.0, 1.0, 2.0)],
                vec![Point3::new(2.0, 0.0, 0.0), Point3::new(2.0, 0.0, 2.0)],
            ],
            None,
        ),
        false,
    )
    .expect("valid translated carrier");
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.extend([
        model_surface(
            32,
            plane_geometry([0.0, 0.0, 0.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
        ),
        Surface {
            id: SurfaceId::mint("creo:visibgeom:surface#33".to_string()).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(carrier)),
            source_object: None,
        },
        Surface {
            id: SurfaceId::mint("creo:visibgeom:surface#34".to_string()).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            source_object: None,
        },
    ]);
    let sources = crate::decode::source_carriers::SourceUnitCarriers::default();
    let length = NonZeroLength::new(2.0).expect("nonzero length fixture");
    assert_eq!(
        generated_nurbs_translation_extent(&scan, &ir, &sources, 7, None).expect("admitted extent"),
        Some((ExtrudeExtent::OneSided(length), [0.0, 0.0, -1.0])),
    );
    scan.surfaces.rows[2].kind = SurfaceKind::Plane;
    assert_eq!(
        generated_nurbs_translation_extent(&scan, &ir, &sources, 7, None).expect("admitted extent"),
        Some((ExtrudeExtent::OneSided(length), [0.0, 0.0, 1.0])),
    );
}

#[test]
fn cylinder_row_without_a_carrier_leaves_the_extent_to_the_other_cylinder() {
    use crate::surface::{
        InlineSurfaceCarrier, InlineType26MinorRadius, SurfaceBodyBoundary, SurfaceKind,
        SurfaceParameterCarrier, SurfaceParameterRecord,
    };
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.extend([
        surface_row(33, SurfaceKind::Cylinder, 7, 0),
        surface_row(34, SurfaceKind::Cylinder, 7, 1),
    ]);
    scan.surfaces.parameters.push(SurfaceParameterRecord {
        surface_id: 33,
        body: Vec::new(),
        scalar_tokens: Vec::new(),
        opaque_spans: Vec::new(),
        scalar_frames: Vec::new(),
        carrier: SurfaceParameterCarrier::Resolved(InlineSurfaceCarrier::Cylinder {
            frame: positional_cylinder_frame(
                [0.0, 0.0, -6.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
                1.0,
                Some(5.0),
            ),
            split_bounds: None,
        }),
        boundary: SurfaceBodyBoundary::CompoundClose,
        offset: 0,
        type26_minor_radius: InlineType26MinorRadius::Absent,
        body_offset: 0,
    });
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(model_surface(
        33,
        cylinder_geometry([0.0, 0.0, -6.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0),
    ));
    let sources = crate::decode::source_carriers::SourceUnitCarriers::default();
    assert_eq!(
        generated_bounded_cylinder_extent(&scan, &ir, &sources, 7, None).expect("admitted extent"),
        Some((
            ExtrudeExtent::OneSided(NonZeroLength::new(5.0).expect("nonzero length fixture")),
            [0.0, 0.0, 1.0],
        )),
    );
}

#[test]
fn ordered_parallel_caps_define_blind_direction_and_depth() {
    let start = PlaneEquation {
        origin: [2.0, 7.0, 3.0],
        normal: [0.0, 0.0, -2.0],
    };
    let end = PlaneEquation {
        origin: [-4.0, 11.0, 13.0],
        normal: [0.0, 0.0, 5.0],
    };

    assert_eq!(
        ordered_parallel_cap_extent(start, end),
        Some((
            ExtrudeExtent::OneSided(NonZeroLength::new(10.0).expect("nonzero length fixture")),
            [0.0, 0.0, 1.0],
        ))
    );
    assert_eq!(
        ordered_parallel_cap_extent(end, start),
        Some((
            ExtrudeExtent::OneSided(NonZeroLength::new(10.0).expect("nonzero length fixture")),
            [0.0, 0.0, -1.0],
        ))
    );

    let tilted = PlaneEquation {
        origin: end.origin,
        normal: [0.0, 1.0, 1.0],
    };
    assert!(ordered_parallel_cap_extent(start, tilted).is_none());
    assert!(ordered_parallel_cap_extent(start, start).is_none());
}

#[test]
fn plane_travel_admits_a_tilt_up_to_the_bound_of_its_caller() {
    let start = PlaneEquation {
        origin: [0.0, 0.0, 0.85],
        normal: [0.0, 0.0, 1.0],
    };
    let end = PlaneEquation {
        origin: [0.0, 0.0, 7.35],
        normal: [0.0, 1.0e-6, -1.0],
    };
    assert_eq!(
        plane_travel(start, end, 1.0e-5),
        Some((
            [0.0, 0.0, 1.0],
            NonZeroLength::new(6.5).expect("nonzero length fixture"),
        ))
    );
    assert_eq!(plane_travel(start, end, 1.0e-7), None);
}

#[test]
fn generated_table_cap_classes_bind_the_ordered_cap_planes() {
    let table = feature_entity_table(
        7,
        29,
        vec![
            table_entry(31, 204, None),
            table_entry(32, 203, None),
            table_entry(33, 200, Some(11)),
        ],
    )
    .with_surface_ids([31, 32, 33]);
    let row = |id| crate::surface::SurfaceRow {
        id,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 7,
        reversed: id == 31,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: usize::try_from(id).expect("fixture index fits usize"),
    };
    let plane = |id, z| {
        model_surface(
            id,
            plane_geometry([4.0, -2.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        )
    };
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.entity_tables.push(table.clone());
    scan.surfaces.rows.extend([row(31), row(32), row(33)]);
    let mut ir = CadIr::empty();
    ir.geometry
        .surfaces
        .extend([plane(31, 2.0), plane(32, 8.0)]);

    assert_eq!(
        generated_cap_plane_extent(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            7
        )
        .expect("cap planes admitted"),
        Some((
            Some(ExtrudeExtent::OneSided(
                NonZeroLength::new(6.0).expect("nonzero length fixture")
            )),
            [0.0, 0.0, 1.0],
        ))
    );

    scan.features.entity_tables[0].entries[2].payload =
        crate::feature::entity::EntryPayload::Source { entity: None };
    assert!(generated_cap_plane_extent(
        &scan,
        &ir,
        &crate::decode::source_carriers::SourceUnitCarriers::default(),
        7
    )
    .expect("cap planes admitted")
    .is_none());
    scan.features.entity_tables[0] = table.clone();
    scan.features.entity_tables.push(table);
    assert!(generated_cap_plane_extent(
        &scan,
        &ir,
        &crate::decode::source_carriers::SourceUnitCarriers::default(),
        7
    )
    .expect("cap planes admitted")
    .is_none());
}

#[test]
fn retained_cap_envelopes_define_travel_before_an_unlinked_cylinder() {
    use crate::surface::{PlaneEnvelope, PlaneEnvelopeRecord, SurfaceKind};

    let mut scan = crate::test_support::empty_container_scan();
    scan.features.entity_tables.push(
        feature_entity_table(
            7,
            79,
            vec![
                table_entry(31, 204, None),
                table_entry(32, 203, None),
                table_entry(33, 200, Some(4)),
                table_entry(34, 200, None),
            ],
        )
        .with_surface_ids([34]),
    );
    let row = |id, kind| surface_row(id, kind, 7, 0);
    scan.surfaces
        .nonvisible_rows
        .extend([row(31, SurfaceKind::Plane), row(32, SurfaceKind::Plane)]);
    scan.surfaces.rows.push(row(34, SurfaceKind::Cylinder));
    let envelope = |id, z| PlaneEnvelopeRecord {
        surface_id: id,
        body: Vec::new(),
        envelope: PlaneEnvelope::Standard {
            bounds_2d: [[Some(-1.0), Some(-1.0)], [Some(1.0), Some(1.0)]],
            corners_3d: [
                [Some(-1.0), Some(-1.0), Some(z)],
                [Some(1.0), Some(1.0), Some(z)],
            ],
        },
        corner_coordinate_equal: [Some(false), Some(false), Some(true)],
        scalar_tokens: Vec::new(),
        row_offset: 0,
        offset: 0,
    };
    scan.planes
        .nonvisible_envelopes
        .extend([envelope(31, -6.0), envelope(32, 7.0)]);
    let sources = crate::decode::source_carriers::SourceUnitCarriers::default();
    let mut ir = CadIr::empty();
    assert_eq!(
        generated_cap_plane_extent(&scan, &ir, &sources, 7).expect("admitted"),
        Some((
            Some(ExtrudeExtent::OneSided(
                NonZeroLength::new(13.0).expect("nonzero")
            )),
            [0.0, 0.0, 1.0]
        ))
    );
    if let PlaneEnvelope::Standard { corners_3d, .. } =
        &mut scan.planes.nonvisible_envelopes[1].envelope
    {
        corners_3d[0][0] = Some(-0.8);
        corners_3d[1][0] = Some(0.8);
    }
    scan.surfaces
        .nonvisible_rows
        .push(row(33, SurfaceKind::Plane));
    scan.planes.nonvisible_envelopes.push(PlaneEnvelopeRecord {
        surface_id: 33,
        body: Vec::new(),
        envelope: PlaneEnvelope::Standard {
            bounds_2d: [[None, None], [None, None]],
            corners_3d: [
                [Some(0.0), Some(-0.5), Some(-6.0)],
                [Some(0.0), Some(0.5), Some(7.0)],
            ],
        },
        corner_coordinate_equal: [Some(true), Some(false), Some(false)],
        scalar_tokens: Vec::new(),
        row_offset: 0,
        offset: 0,
    });
    assert_eq!(
        generated_cap_plane_extent(&scan, &ir, &sources, 7).expect("admitted"),
        Some((
            Some(ExtrudeExtent::OneSided(
                NonZeroLength::new(13.0).expect("nonzero")
            )),
            [0.0, 0.0, 1.0]
        ))
    );
    scan.surfaces
        .nonvisible_rows
        .last_mut()
        .expect("side")
        .feature_id = 8;
    assert!(generated_cap_plane_extent(&scan, &ir, &sources, 7)
        .expect("admitted")
        .is_none());
    scan.surfaces
        .nonvisible_rows
        .last_mut()
        .expect("side")
        .feature_id = 7;
    if let PlaneEnvelope::Standard { corners_3d, .. } =
        &mut scan.planes.nonvisible_envelopes[2].envelope
    {
        corners_3d[0][0] = Some(1.5);
    }
    assert!(generated_cap_plane_extent(&scan, &ir, &sources, 7)
        .expect("admitted")
        .is_none());
    if let PlaneEnvelope::Standard { corners_3d, .. } =
        &mut scan.planes.nonvisible_envelopes[2].envelope
    {
        corners_3d[0][0] = Some(0.0);
        corners_3d[1][2] = Some(6.0);
    }
    assert!(generated_cap_plane_extent(&scan, &ir, &sources, 7)
        .expect("admitted")
        .is_none());
    scan.planes.nonvisible_envelopes.pop();
    scan.surfaces.nonvisible_rows.pop();
    scan.planes.nonvisible_envelopes[1] = envelope(32, 7.0);
    let circular = scan.features.entity_tables[0].clone();
    scan.features.entity_tables[0] = feature_entity_table(
        7,
        29,
        vec![
            table_entry(31, 204, None),
            table_entry(32, 203, None),
            table_entry(33, 200, Some(4)),
            table_entry(35, 200, Some(5)),
            table_entry(36, 200, Some(6)),
            table_entry(37, 200, Some(7)),
        ],
    );
    assert_eq!(
        generated_cap_plane_extent(&scan, &ir, &sources, 7).expect("admitted"),
        Some((
            Some(ExtrudeExtent::OneSided(
                NonZeroLength::new(13.0).expect("nonzero")
            )),
            [0.0, 0.0, 1.0]
        ))
    );
    scan.features.entity_tables[0] = feature_entity_table(
        7,
        29,
        vec![
            table_entry(31, 204, None),
            table_entry(32, 203, None),
            table_entry(33, 200, Some(4)),
            table_entry(38, 200, None),
        ],
    );
    scan.surfaces.rows.push(row(33, SurfaceKind::Plane));
    scan.planes.envelopes.push(PlaneEnvelopeRecord {
        surface_id: 33,
        body: Vec::new(),
        envelope: PlaneEnvelope::Standard {
            bounds_2d: [[None, None], [None, None]],
            corners_3d: [
                [Some(-1.0), Some(-0.5), Some(-5.0)],
                [Some(-1.0), Some(0.5), Some(6.0)],
            ],
        },
        corner_coordinate_equal: [Some(true), Some(false), Some(false)],
        scalar_tokens: Vec::new(),
        row_offset: 0,
        offset: 0,
    });
    assert_eq!(
        generated_cap_plane_extent(&scan, &ir, &sources, 7).expect("admitted"),
        Some((
            Some(ExtrudeExtent::OneSided(
                NonZeroLength::new(13.0).expect("nonzero")
            )),
            [0.0, 0.0, 1.0]
        ))
    );
    if let PlaneEnvelope::Standard { corners_3d, .. } = &mut scan.planes.envelopes[0].envelope {
        corners_3d[1][2] = Some(8.0);
    }
    assert!(generated_cap_plane_extent(&scan, &ir, &sources, 7)
        .expect("admitted")
        .is_none());
    scan.planes.envelopes.clear();
    assert!(generated_cap_plane_extent(&scan, &ir, &sources, 7)
        .expect("admitted")
        .is_none());
    scan.surfaces.rows.pop();
    scan.features.entity_tables[0] = circular;
    if let PlaneEnvelope::Standard { corners_3d, .. } =
        &mut scan.planes.nonvisible_envelopes[1].envelope
    {
        corners_3d[0][0] = Some(1.0);
    }
    assert!(generated_cap_plane_extent(&scan, &ir, &sources, 7)
        .expect("admitted")
        .is_none());
    scan.planes.nonvisible_envelopes[1] = envelope(32, 7.0);
    scan.planes.nonvisible_envelopes.push(envelope(32, 7.0));
    assert!(generated_cap_plane_extent(&scan, &ir, &sources, 7)
        .expect("admitted")
        .is_none());

    scan.planes.nonvisible_envelopes.pop();
    let mut end_envelope = scan
        .planes
        .nonvisible_envelopes
        .pop()
        .expect("end envelope");
    if let PlaneEnvelope::Standard { corners_3d, .. } = &mut end_envelope.envelope {
        corners_3d[1][1] = corners_3d[0][1];
    }
    end_envelope.corner_coordinate_equal[1] = Some(true);
    scan.planes.envelopes.push(end_envelope);
    scan.surfaces.nonvisible_rows.pop();
    scan.surfaces.rows.push(row(32, SurfaceKind::Plane));
    scan.features.entity_tables[0].table_class_id = 29;
    let frame = positional_cylinder_frame(
        [0.0, 0.0, -6.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        1.0,
        Some(5.0),
    );
    scan.surfaces
        .parameters
        .push(crate::surface::SurfaceParameterRecord {
            surface_id: 34,
            body: Vec::new(),
            scalar_tokens: Vec::new(),
            opaque_spans: Vec::new(),
            scalar_frames: Vec::new(),
            carrier: crate::surface::SurfaceParameterCarrier::Resolved(
                crate::surface::InlineSurfaceCarrier::Cylinder {
                    frame,
                    split_bounds: None,
                },
            ),
            boundary: crate::surface::SurfaceBodyBoundary::CompoundClose,
            offset: 0,
            type26_minor_radius: crate::surface::InlineType26MinorRadius::Absent,
            body_offset: 0,
        });
    ir.geometry.surfaces.extend([
        model_surface(
            32,
            plane_geometry([0.0, 0.0, 7.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ),
        model_surface(
            34,
            cylinder_geometry([0.0, 0.0, -6.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0),
        ),
    ]);
    assert_eq!(
        generated_cap_plane_extent(&scan, &ir, &sources, 7).expect("admitted"),
        Some((
            Some(ExtrudeExtent::OneSided(
                NonZeroLength::new(13.0).expect("nonzero")
            )),
            [0.0, 0.0, 1.0]
        ))
    );
    let long_frame = positional_cylinder_frame(
        [0.0, 0.0, -6.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        1.0,
        Some(14.0),
    );
    scan.surfaces.parameters[0].carrier = crate::surface::SurfaceParameterCarrier::Resolved(
        crate::surface::InlineSurfaceCarrier::Cylinder {
            frame: long_frame,
            split_bounds: None,
        },
    );
    assert!(generated_cap_plane_extent(&scan, &ir, &sources, 7)
        .expect("admitted")
        .is_none());
    scan.surfaces.parameters[0].carrier = crate::surface::SurfaceParameterCarrier::Resolved(
        crate::surface::InlineSurfaceCarrier::Cylinder {
            frame,
            split_bounds: None,
        },
    );
    scan.planes.envelopes.push(envelope(32, 7.0));
    assert!(generated_cap_plane_extent(&scan, &ir, &sources, 7)
        .expect("admitted")
        .is_none());
}

#[test]
fn rectilinear_generated_planes_define_one_axial_extrusion_family() {
    {
        let row = |id, reversed| crate::surface::SurfaceRow {
            id,
            kind: crate::surface::SurfaceKind::Plane,
            feature_id: 7,
            reversed,
            boundary_type: crate::surface::BoundaryType::Code00,
            next_surface: 0,
            offset: usize::try_from(id).expect("fixture index fits usize"),
        };
        let mut scan = crate::test_support::empty_container_scan();
        scan.surfaces.rows.extend([
            row(37, false),
            row(31, false),
            row(32, true),
            row(33, true),
            row(34, true),
            row(36, false),
            row(35, true),
        ]);
        let plane = |id, origin, normal| Surface {
            id: SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    origin,
                    normal,
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .expect("valid PlaneSurface fixture"),
            )),
            source_object: None,
        };
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.extend([
            Surface {
                id: SurfaceId::mint("creo:visibgeom:surface#37".to_string())
                    .expect("identity grammar"),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
                source_object: None,
            },
            plane(31, Point3::new(0.0, 6.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
            plane(32, Point3::new(0.0, 48.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
            plane(33, Point3::new(4.0, 48.0, 0.0), Vector3::new(1.0, 0.0, 0.0)),
            plane(
                34,
                Point3::new(-4.0, 48.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            ),
            plane(36, Point3::new(0.0, 30.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
            plane(35, Point3::new(0.0, 48.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
        ]);
        let mut section = crate::feature::definitions::FeatureSection3d {
            sketch_plane_entity_id: Some(30),
            sketch_plane_flip: Some(crate::feature::definitions::BinaryFlag::Clear),
            reference_planes: crate::feature::definitions::ReferencePlanes::Named(vec![29]),
            orientation: crate::feature::definitions::FeatureSectionOrientation {
                section_flip: Some(crate::feature::definitions::BinaryFlag::Set),
                ..Default::default()
            },
            ..crate::test_support::blank_section()
        };

        assert_eq!(
            generated_rectilinear_plane_extent(
                &scan,
                &ir,
                &crate::decode::source_carriers::SourceUnitCarriers::default(),
                7,
                Some(&section)
            )
            .expect("admitted extent"),
            None
        );
        scan.surfaces.rows.retain(|row| row.id != 37);
        assert_eq!(
            generated_rectilinear_plane_extent(
                &scan,
                &ir,
                &crate::decode::source_carriers::SourceUnitCarriers::default(),
                7,
                Some(&section)
            )
            .expect("admitted extent"),
            Some((
                ExtrudeExtent::OneSided(NonZeroLength::new(42.0).expect("nonzero length fixture")),
                [0.0, -1.0, 0.0],
            ))
        );
        section.sketch_plane_flip = Some(crate::feature::definitions::BinaryFlag::Set);
        assert_eq!(
            generated_rectilinear_plane_extent(
                &scan,
                &ir,
                &crate::decode::source_carriers::SourceUnitCarriers::default(),
                7,
                Some(&section)
            )
            .expect("admitted extent"),
            Some((
                ExtrudeExtent::OneSided(NonZeroLength::new(42.0).expect("nonzero length fixture")),
                [0.0, 1.0, 0.0],
            ))
        );
        section.orientation.section_flip = Some(crate::feature::definitions::BinaryFlag::Clear);
        assert_eq!(
            generated_rectilinear_plane_extent(
                &scan,
                &ir,
                &crate::decode::source_carriers::SourceUnitCarriers::default(),
                7,
                Some(&section)
            )
            .expect("admitted extent"),
            Some((
                ExtrudeExtent::OneSided(NonZeroLength::new(42.0).expect("nonzero length fixture")),
                [0.0, -1.0, 0.0],
            ))
        );
        assert!(generated_rectilinear_plane_extent(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            7,
            None
        )
        .expect("admitted extent")
        .is_none());
        let mut incomplete_section = section.clone();
        incomplete_section.sketch_plane_entity_id = None;
        assert!(generated_rectilinear_plane_extent(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            7,
            Some(&incomplete_section)
        )
        .expect("admitted extent")
        .is_none());

        scan.surfaces.rows[3].reversed = false;
        assert!(generated_rectilinear_plane_extent(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            7,
            Some(&section)
        )
        .expect("admitted extent")
        .is_none());
        scan.surfaces.rows[3].reversed = true;
        ir.geometry.surfaces.pop();
        assert!(generated_rectilinear_plane_extent(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            7,
            Some(&section)
        )
        .expect("admitted extent")
        .is_none());
    };
}
