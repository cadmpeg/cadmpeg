// SPDX-License-Identifier: Apache-2.0

use super::generated_cap_plane_extent;
use crate::decode::holes::sweep::extrusion_extent_and_direction;
use crate::decode::operation::ExtrudeExtent;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::NonZeroLength;

fn service_feature_plane_equations(
    scan: &crate::container::ContainerScan<'_>,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
) -> Option<Vec<([f64; 3], [f64; 3])>> {
    super::feature_plane_equations(scan, ir, source_carriers, feature_id).map(|planes| {
        planes
            .into_iter()
            .map(|plane| (plane.origin, plane.normal))
            .collect::<Vec<_>>()
    })
}

fn expected_linear_plane_extent() -> (ExtrudeExtent, [f64; 3]) {
    (
        ExtrudeExtent::OneSided(NonZeroLength::new(8.0).expect("nonzero length fixture")),
        [0.0, 0.0, 1.0],
    )
}

fn plane_row(id: u32) -> crate::surface::SurfaceRow {
    crate::surface::SurfaceRow {
        id,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 917,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: usize::try_from(id).expect("fixture index fits usize"),
    }
}

fn plane_surface(id: u32, z: f64) -> Surface {
    Surface {
        id: SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, z),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid PlaneSurface fixture"),
        )),
        source_object: None,
    }
}

fn plane_outline(id: u32, z: f64) -> crate::surface::OutlinePlane {
    crate::surface::OutlinePlane {
        surface_id: id,
        origin: [0.0, 0.0, z],
        normal: cadmpeg_ir::units::UnitVector3::Z_AXIS,
        u_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
        offset: usize::try_from(id).expect("fixture index fits usize"),
    }
}

fn cylinder_surface(id: u32, origin: Point3, axis: Vector3) -> Surface {
    Surface {
        id: SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                origin,
                axis,
                Vector3::new(1.0, 0.0, 0.0),
                0.75,
            )
            .expect("valid CylinderSurface fixture"),
        )),
        source_object: None,
    }
}

#[test]
fn generated_table_cap_classes_use_placed_cap_planes() {
    let entry =
        |entity_id, class_id, source_entity_id| crate::feature::entity::FeatureEntityTableEntry {
            payload: crate::feature::entity::entry_payload(class_id, source_entity_id, None, None),

            entity_id,
            prefixed: false,
            offset: 0,
            end_offset: 0,
        };
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.entity_tables.push(
        crate::feature::entity::FeatureEntityTable::new(
            7,
            29,
            vec![
                entry(31, 204, None),
                entry(32, 203, None),
                entry(33, 200, Some(11)),
            ],
            &std::collections::BTreeSet::new(),
            0,
        )
        .with_surface_ids([31, 32, 33]),
    );
    for id in [31, 32, 33] {
        scan.surfaces.rows.push(crate::surface::SurfaceRow {
            id,
            kind: crate::surface::SurfaceKind::Plane,
            feature_id: 7,
            reversed: id == 31,
            boundary_type: crate::surface::BoundaryType::Code00,
            next_surface: 0,
            offset: usize::try_from(id).expect("fixture index fits usize"),
        });
    }
    scan.planes.positional_frames.extend([
        crate::surface::OutlinePlane {
            surface_id: 31,
            origin: [4.0, -2.0, 2.0],
            normal: cadmpeg_ir::units::UnitVector3::Z_AXIS,
            u_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
            offset: 31,
        },
        crate::surface::OutlinePlane {
            surface_id: 32,
            origin: [4.0, -2.0, 8.0],
            normal: cadmpeg_ir::units::UnitVector3::Z_AXIS,
            u_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
            offset: 32,
        },
    ]);

    assert_eq!(
        generated_cap_plane_extent(
            &scan,
            &CadIr::empty(),
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            7,
        )
        .expect("cap planes admitted"),
        Some((
            Some(ExtrudeExtent::OneSided(
                NonZeroLength::new(6.0).expect("nonzero length fixture")
            )),
            [0.0, 0.0, 1.0],
        ))
    );
}

#[test]
fn feature_plane_extent_reconciles_native_and_transferred_carriers() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.extend([plane_row(31), plane_row(32)]);
    scan.planes
        .outlines
        .extend([plane_outline(31, 2.0), plane_outline(32, 8.0)]);
    let mut ir = CadIr::empty();
    ir.geometry
        .surfaces
        .extend([plane_surface(31, 2.0), plane_surface(32, 8.0)]);

    assert_eq!(
        service_feature_plane_equations(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            917
        )
        .and_then(|planes| {
            extrusion_extent_and_direction([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], planes)
        }),
        Some(expected_linear_plane_extent())
    );

    ir.geometry.surfaces[1] = plane_surface(32, 9.0);
    assert!(service_feature_plane_equations(
        &scan,
        &ir,
        &crate::decode::source_carriers::SourceUnitCarriers::default(),
        917
    )
    .is_none());

    ir.geometry.surfaces[1] = Surface {
        id: SurfaceId::mint("creo:visibgeom:surface#32".to_string()).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        source_object: None,
    };
    assert_eq!(
        service_feature_plane_equations(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            917
        )
        .and_then(|planes| {
            extrusion_extent_and_direction([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], planes)
        }),
        Some(expected_linear_plane_extent())
    );
}

#[test]
fn feature_plane_extent_accepts_complete_transferred_carriers_without_local_frames() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.extend([plane_row(31), plane_row(32)]);
    let mut ir = CadIr::empty();
    ir.geometry
        .surfaces
        .extend([plane_surface(31, 2.0), plane_surface(32, 8.0)]);

    assert_eq!(
        service_feature_plane_equations(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            917
        )
        .and_then(|planes| {
            extrusion_extent_and_direction([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], planes)
        }),
        Some(expected_linear_plane_extent())
    );
}

#[test]
fn feature_plane_extent_rejects_ambiguous_or_non_plane_carriers() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.extend([plane_row(31), plane_row(32)]);
    scan.planes.outlines.extend([
        plane_outline(31, 2.0),
        plane_outline(31, 2.0),
        plane_outline(32, 8.0),
    ]);
    let mut ir = CadIr::empty();
    ir.geometry
        .surfaces
        .extend([plane_surface(31, 2.0), plane_surface(32, 8.0)]);
    assert!(service_feature_plane_equations(
        &scan,
        &ir,
        &crate::decode::source_carriers::SourceUnitCarriers::default(),
        917
    )
    .is_none());

    scan.planes.outlines.remove(1);
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 2.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("valid CylinderSurface fixture"),
    ));
    assert!(service_feature_plane_equations(
        &scan,
        &ir,
        &crate::decode::source_carriers::SourceUnitCarriers::default(),
        917
    )
    .is_none());
}

#[test]
fn generated_arc_cylinder_extent_reconciles_transferred_carriers() {
    let entry = crate::feature::entity::FeatureEntityTableEntry {
        entity_id: 33,
        payload: crate::feature::entity::entry_payload(200, Some(11), None, None),
        prefixed: false,
        offset: 0,
        end_offset: 0,
    };
    let frame = crate::surface::PositionalCylinderFrame::new(
        [0.0, 4.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
        0.75,
        Some(34.0),
    )
    .expect("valid positional cylinder frame");
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.entity_tables.push(
        crate::feature::entity::FeatureEntityTable::new(
            7,
            29,
            vec![entry],
            &std::collections::BTreeSet::new(),
            0,
        )
        .with_surface_ids([33]),
    );
    scan.surfaces.rows.push(crate::surface::SurfaceRow {
        id: 33,
        kind: crate::surface::SurfaceKind::Cylinder,
        feature_id: 7,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 33,
    });
    scan.surfaces
        .parameters
        .push(crate::surface::SurfaceParameterRecord {
            surface_id: 33,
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
    let definition = crate::feature::definitions::FeatureDefinition {
        identity: crate::feature::definitions::DefinitionIdentity::Parsed {
            schema_id: std::num::NonZeroU32::new(7),
            owner_feature_id: Some(7),
        },
        body: Vec::new(),
        parameter_frames: Vec::new(),
        outlines: Vec::new(),
        variables: None,
        segments: Some(crate::feature::definitions::FeatureSegmentTable {
            declared_count: 1,
            has_elided_prototype: false,
            entity_ref: None,
            rows: (vec![crate::feature::definitions::FeatureSegment {
                kind: crate::feature::definitions::FeatureSegmentKind::Arc([1, 2]),
                directions: [None; 3],
                center_id: Some(3),
                arc_orientation: Some(0),
                vertical_horizontal: None,
                radius_ref: Some(4),
                radius2_ref: None,
                external_id: 11,
                body: Vec::new(),
                offset: 0,
            }])
            .into_iter()
            .map(crate::feature::segment_rows::SegmentRow::Ordinary)
            .collect(),
            offset: 0,
        }),
        trim_entities: None,
        trim_vertices: None,
        order_table: None,
        section_3d: None,
        dimensions: None,
        relations: None,
        saved_section: None,
        offset: 0,
    };
    let transform = crate::placement::FeatureSectionTransform::new(
        7,
        Some(7),
        frame.frame().origin(),
        [1.0, 0.0, 0.0],
        [0.0, 0.0, -1.0],
        0,
    )
    .expect("valid section frame");
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(cylinder_surface(
        33,
        Point3::new(0.0, 4.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    ));
    let expected = Some((
        ExtrudeExtent::OneSided(NonZeroLength::new(34.0).expect("nonzero length fixture")),
        [0.0, 1.0, 0.0],
    ));
    assert_eq!(
        super::generated_arc_cylinder_extent(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            &definition,
            &transform
        ),
        expected
    );

    ir.geometry.surfaces.clear();
    assert_eq!(
        super::generated_arc_cylinder_extent(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            &definition,
            &transform
        ),
        expected
    );
    ir.geometry.surfaces.push(cylinder_surface(
        33,
        Point3::new(0.0, 7.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    ));
    assert_eq!(
        super::generated_arc_cylinder_extent(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            &definition,
            &transform
        ),
        expected
    );
    ir.geometry.surfaces[0] =
        cylinder_surface(33, Point3::new(1.0, 4.0, 0.0), Vector3::new(0.0, 1.0, 0.0));
    assert!(super::generated_arc_cylinder_extent(
        &scan,
        &ir,
        &crate::decode::source_carriers::SourceUnitCarriers::default(),
        &definition,
        &transform
    )
    .is_none());

    ir.geometry.surfaces[0] =
        cylinder_surface(33, Point3::new(0.0, 4.0, 0.0), Vector3::new(0.0, -1.0, 0.0));
    assert!(super::generated_arc_cylinder_extent(
        &scan,
        &ir,
        &crate::decode::source_carriers::SourceUnitCarriers::default(),
        &definition,
        &transform
    )
    .is_none());

    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 4.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            0.75,
        )
        .expect("valid CylinderSurface fixture"),
    ));
    assert!(super::generated_arc_cylinder_extent(
        &scan,
        &ir,
        &crate::decode::source_carriers::SourceUnitCarriers::default(),
        &definition,
        &transform
    )
    .is_none());

    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 4.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            0.8,
        )
        .expect("valid CylinderSurface fixture"),
    ));
    assert!(super::generated_arc_cylinder_extent(
        &scan,
        &ir,
        &crate::decode::source_carriers::SourceUnitCarriers::default(),
        &definition,
        &transform
    )
    .is_none());

    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 4.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid PlaneSurface fixture"),
    ));
    assert!(super::generated_arc_cylinder_extent(
        &scan,
        &ir,
        &crate::decode::source_carriers::SourceUnitCarriers::default(),
        &definition,
        &transform
    )
    .is_none());

    ir.geometry.surfaces[0] =
        cylinder_surface(33, Point3::new(0.0, 4.0, 0.0), Vector3::new(0.0, 1.0, 0.0));
    ir.geometry.surfaces.push(ir.geometry.surfaces[0].clone());
    assert!(super::generated_arc_cylinder_extent(
        &scan,
        &ir,
        &crate::decode::source_carriers::SourceUnitCarriers::default(),
        &definition,
        &transform
    )
    .is_none());
    ir.geometry.surfaces.pop();

    ir.geometry.surfaces[0].geometry =
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
    assert_eq!(
        super::generated_arc_cylinder_extent(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            &definition,
            &transform
        ),
        expected
    );
}

#[test]
fn trimmed_perpendicular_sides_prove_only_travel_direction() {
    use crate::feature::entity::{entry_payload, FeatureEntityTable, FeatureEntityTableEntry};
    use crate::surface::{
        BoundaryType, PlaneEnvelope, PlaneEnvelopeRecord, SurfaceKind, SurfaceRow,
    };
    let entry = |entity_id, class_id, source| FeatureEntityTableEntry {
        entity_id,
        payload: entry_payload(class_id, source, None, None),
        prefixed: false,
        offset: 0,
        end_offset: 0,
    };
    let row = |id| SurfaceRow {
        id,
        kind: SurfaceKind::Plane,
        feature_id: 7,
        reversed: false,
        boundary_type: BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    };
    let envelope = |id, corners, equal| PlaneEnvelopeRecord {
        surface_id: id,
        body: Vec::new(),
        envelope: PlaneEnvelope::Standard {
            bounds_2d: [[None, None], [None, None]],
            corners_3d: corners,
        },
        corner_coordinate_equal: equal,
        scalar_tokens: Vec::new(),
        row_offset: 0,
        offset: 0,
    };
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.entity_tables.push(FeatureEntityTable::new(
        7,
        29,
        vec![
            entry(31, 204, None),
            entry(32, 203, None),
            entry(33, 200, Some(4)),
            entry(34, 200, Some(5)),
        ],
        &std::collections::BTreeSet::new(),
        0,
    ));
    scan.surfaces.nonvisible_rows.extend([row(31), row(32)]);
    scan.surfaces.rows.extend([row(33), row(34)]);
    scan.planes.nonvisible_envelopes.extend([
        envelope(
            31,
            [
                [Some(-1.0), Some(-1.0), Some(-6.0)],
                [Some(1.0), Some(1.0), Some(-6.0)],
            ],
            [Some(false), Some(false), Some(true)],
        ),
        envelope(
            32,
            [
                [Some(-0.8), Some(-0.8), Some(7.0)],
                [Some(0.8), Some(0.8), Some(7.0)],
            ],
            [Some(false), Some(false), Some(true)],
        ),
    ]);
    scan.planes.envelopes.extend([
        envelope(
            33,
            [
                [Some(0.6), Some(-0.5), Some(-5.0)],
                [Some(0.6), Some(0.5), Some(6.0)],
            ],
            [Some(true), Some(false), Some(false)],
        ),
        envelope(
            34,
            [
                [Some(-0.5), Some(0.6), Some(-5.0)],
                [Some(0.5), Some(0.6), Some(6.0)],
            ],
            [Some(false), Some(true), Some(false)],
        ),
    ]);
    let ir = CadIr::empty();
    let sources = crate::decode::source_carriers::SourceUnitCarriers::default();
    assert_eq!(
        generated_cap_plane_extent(&scan, &ir, &sources, 7).expect("admitted"),
        Some((None, [0.0, 0.0, 1.0]))
    );
    // Visible placed caps recover the span even when the retained envelopes
    // establish only the direction. Opposite placements must not override it.
    scan.surfaces
        .rows
        .extend(std::mem::take(&mut scan.surfaces.nonvisible_rows));
    scan.features.entity_tables[0] = scan.features.entity_tables[0]
        .clone()
        .with_surface_ids([31, 32, 33, 34]);
    scan.planes
        .positional_frames
        .extend([plane_outline(31, -6.0), plane_outline(32, 7.0)]);
    assert_eq!(
        generated_cap_plane_extent(&scan, &ir, &sources, 7).expect("admitted"),
        Some((
            Some(ExtrudeExtent::OneSided(NonZeroLength::new(13.0).unwrap())),
            [0.0, 0.0, 1.0]
        ))
    );
    scan.planes.positional_frames[0].origin[2] = 7.0;
    scan.planes.positional_frames[1].origin[2] = -6.0;
    assert_eq!(
        generated_cap_plane_extent(&scan, &ir, &sources, 7).expect("admitted"),
        Some((None, [0.0, 0.0, 1.0]))
    );
    scan.planes.positional_frames.clear();
    scan.surfaces
        .nonvisible_rows
        .extend(scan.surfaces.rows.drain(2..));
    let perpendicular = scan.planes.envelopes[1].clone();
    scan.planes.envelopes[1].corner_coordinate_equal = [Some(true), Some(false), Some(false)];
    if let PlaneEnvelope::Standard { corners_3d, .. } = &mut scan.planes.envelopes[1].envelope {
        *corners_3d = [
            [Some(-0.6), Some(-0.5), Some(-5.0)],
            [Some(-0.6), Some(0.5), Some(6.0)],
        ];
    }
    assert_eq!(
        generated_cap_plane_extent(&scan, &ir, &sources, 7).expect("admitted"),
        Some((None, [0.0, 0.0, 1.0]))
    );
    if let PlaneEnvelope::Standard { corners_3d, .. } = &mut scan.planes.envelopes[1].envelope {
        corners_3d[0][0] = Some(0.6);
        corners_3d[1][0] = Some(0.6);
    }
    assert!(generated_cap_plane_extent(&scan, &ir, &sources, 7)
        .expect("admitted")
        .is_none());
    scan.planes.envelopes[1] = perpendicular;
    let side = scan.planes.envelopes.pop().expect("side");
    assert!(generated_cap_plane_extent(&scan, &ir, &sources, 7)
        .expect("admitted")
        .is_none());
    scan.planes.envelopes.push(side);
    if let PlaneEnvelope::Standard { corners_3d, .. } = &mut scan.planes.envelopes[1].envelope {
        corners_3d[0][2] = Some(6.5);
        corners_3d[1][2] = Some(6.8);
    }
    assert!(generated_cap_plane_extent(&scan, &ir, &sources, 7)
        .expect("admitted")
        .is_none());
    for mut side in std::mem::take(&mut scan.planes.envelopes) {
        if let PlaneEnvelope::Standard { corners_3d, .. } = &mut side.envelope {
            corners_3d[0][2] = Some(-6.0);
            corners_3d[1][2] = Some(7.0);
        }
        scan.planes.nonvisible_envelopes.push(side);
    }
    scan.surfaces
        .nonvisible_rows
        .extend(std::mem::take(&mut scan.surfaces.rows));
    assert_eq!(
        generated_cap_plane_extent(&scan, &ir, &sources, 7).expect("admitted"),
        Some((None, [0.0, 0.0, 1.0]))
    );
}
