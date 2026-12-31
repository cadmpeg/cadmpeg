// SPDX-License-Identifier: Apache-2.0

use super::generated_cap_plane_extent;
use crate::decode::holes::sweep::extrusion_extent_and_direction;
use crate::decode::operation::ExtrudeExtent;
use crate::decode::sweep::extent::{
    generated_extrusion_travel, report_extent_conflicts, GeneratedTravel, SectionPlacement,
};
use crate::decode::tests::service_feature_plane_equations;
use crate::test_support::cylinder_geometry;
use crate::test_support::feature_entity_table;
use crate::test_support::model_surface;
use crate::test_support::plane_geometry;
use crate::test_support::positional_cylinder_frame;
use crate::test_support::resolved_surface_parameters;
use crate::test_support::surface_row;
use crate::test_support::table_entry;
use crate::test_support::z_outline_plane;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::NonZeroLength;

fn end_cap_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = crate::container::scan_bytes_ok(crate::test_support::build_prt(
        "extent",
        &[
            ("AllFeatur", Vec::new()),
            ("VisibGeom", b"srf_array\0\xf8\x01\xe3\x20\x22\x07\x01\x00\x00\x48\x00\x00\xe4\x2f\x00\x00\xe4\x48\x00\x00\xe4\x48\x00\x00\x2f\x00\x00\xe4\x48\x00\x00\xe3\x0f\x18\xe5\x0f\x18\xe5\x0f\x18\xe4\x48\x00\x00\xe3".to_vec()),
        ],
    ));
    scan.features.entity_tables.push(feature_entity_table(
        7,
        29,
        vec![
            table_entry(31, 204, None),
            table_entry(32, 203, None),
            table_entry(33, 200, Some(4)),
        ],
    ));
    scan.features.section_transforms.push(
        crate::placement::FeatureSectionTransform::new(
            70,
            Some(7),
            [0.0, 0.0, -10.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            0,
        )
        .expect("placed section"),
    );
    scan
}

#[test]
fn end_cap_at_stored_depth_orients_a_sweep_without_a_start_face() {
    let scan = end_cap_scan();
    assert_eq!(
        super::end_cap_travel(&scan, 7, 8.0, false),
        Some([0.0, 0.0, 1.0])
    );
    assert_eq!(
        super::end_cap_travel(&scan, 7, 8.0, true),
        Some([0.0, 0.0, 1.0])
    );
}

#[test]
fn end_cap_at_another_distance_or_with_ambiguous_ownership_is_unread() {
    let mut scan = end_cap_scan();
    assert_eq!(super::end_cap_travel(&scan, 7, 3.0, false), None);
    let transform = scan
        .features
        .section_transforms
        .first()
        .expect("frame")
        .clone();
    scan.features.section_transforms.push(transform);
    assert_eq!(super::end_cap_travel(&scan, 7, 8.0, false), None);
    scan.features.section_transforms.pop();
    let row = scan.surfaces.rows.first().expect("end row").clone();
    scan.surfaces.nonvisible_rows.push(row);
    assert_eq!(super::end_cap_travel(&scan, 7, 8.0, false), None);
}

fn expected_linear_plane_extent() -> (ExtrudeExtent, [f64; 3]) {
    (
        ExtrudeExtent::OneSided(NonZeroLength::new(8.0).expect("nonzero length fixture")),
        [0.0, 0.0, 1.0],
    )
}

fn plane_row(id: u32) -> crate::surface::SurfaceRow {
    surface_row(
        id,
        crate::surface::SurfaceKind::Plane,
        917,
        usize::try_from(id).expect("fixture index fits usize"),
    )
}

fn plane_surface(id: u32, z: f64) -> Surface {
    model_surface(
        id,
        plane_geometry([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
    )
}

fn cylinder_surface(id: u32, origin: [f64; 3], axis: [f64; 3]) -> Surface {
    model_surface(id, cylinder_geometry(origin, axis, [1.0, 0.0, 0.0], 0.75))
}

#[test]
fn generated_table_cap_classes_use_placed_cap_planes() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.entity_tables.push(
        feature_entity_table(
            7,
            29,
            vec![
                table_entry(31, 204, None),
                table_entry(32, 203, None),
                table_entry(33, 200, Some(11)),
            ],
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
            normal: cadmpeg_ir::scalar::UnitVector3::Z_AXIS,
            u_axis: cadmpeg_ir::scalar::UnitVector3::X_AXIS,
            offset: 31,
        },
        crate::surface::OutlinePlane {
            surface_id: 32,
            origin: [4.0, -2.0, 8.0],
            normal: cadmpeg_ir::scalar::UnitVector3::Z_AXIS,
            u_axis: cadmpeg_ir::scalar::UnitVector3::X_AXIS,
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
        .extend([z_outline_plane(31, 2.0, 31), z_outline_plane(32, 8.0, 32)]);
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

    ir.geometry.surfaces[1] = Surface::new(
        SurfaceId::mint("creo:visibgeom:surface#32".to_string()).expect("identity grammar"),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
    );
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
        z_outline_plane(31, 2.0, 31),
        z_outline_plane(31, 2.0, 31),
        z_outline_plane(32, 8.0, 32),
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
    let entry = table_entry(33, 200, Some(11));
    let frame = positional_cylinder_frame(
        [0.0, 4.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
        0.75,
        Some(34.0),
    );
    let mut scan = crate::test_support::empty_container_scan();
    scan.features
        .entity_tables
        .push(feature_entity_table(7, 29, vec![entry]).with_surface_ids([33]));
    scan.surfaces.rows.push(surface_row(
        33,
        crate::surface::SurfaceKind::Cylinder,
        7,
        33,
    ));
    scan.surfaces.parameters.push(resolved_surface_parameters(
        33,
        0,
        crate::surface::InlineSurfaceCarrier::Cylinder {
            frame,
            split_bounds: None,
        },
    ));
    let definition = crate::feature::definitions::FeatureDefinition {
        identity: crate::feature::definitions::DefinitionIdentity::Parsed {
            schema_id: std::num::NonZeroU32::new(7),
            owner_feature_id: Some(7),
        },
        body: Vec::new(),
        parameter_frames: Vec::new(),
        outlines: Vec::new(),
        variables: None,
        segments: Some(crate::test_support::segment_table(vec![
            crate::feature::definitions::FeatureSegment {
                construction: false,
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
            },
        ])),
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
    ir.geometry
        .surfaces
        .push(cylinder_surface(33, [0.0, 4.0, 0.0], [0.0, 1.0, 0.0]));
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
    ir.geometry
        .surfaces
        .push(cylinder_surface(33, [0.0, 7.0, 0.0], [0.0, 1.0, 0.0]));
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
    ir.geometry.surfaces[0] = cylinder_surface(33, [1.0, 4.0, 0.0], [0.0, 1.0, 0.0]);
    assert!(super::generated_arc_cylinder_extent(
        &scan,
        &ir,
        &crate::decode::source_carriers::SourceUnitCarriers::default(),
        &definition,
        &transform
    )
    .is_none());

    ir.geometry.surfaces[0] = cylinder_surface(33, [0.0, 4.0, 0.0], [0.0, -1.0, 0.0]);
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

    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(
        crate::test_support::plane_geometry([0.0, 4.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
    );
    assert!(super::generated_arc_cylinder_extent(
        &scan,
        &ir,
        &crate::decode::source_carriers::SourceUnitCarriers::default(),
        &definition,
        &transform
    )
    .is_none());

    ir.geometry.surfaces[0] = cylinder_surface(33, [0.0, 4.0, 0.0], [0.0, 1.0, 0.0]);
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

    scan.features
        .definitions
        .push(crate::feature::definitions::FeatureDefinition {
            section_3d: Some(crate::test_support::blank_section()),
            ..definition
        });
    scan.features.section_transforms.push(transform);
    scan.features.entity_tables[0] = feature_entity_table(
        7,
        29,
        vec![
            table_entry(31, 204, None),
            table_entry(32, 203, None),
            table_entry(33, 200, Some(11)),
        ],
    )
    .with_surface_ids([31, 32, 33]);
    scan.surfaces
        .rows
        .extend([31, 32].map(|id| surface_row(id, crate::surface::SurfaceKind::Plane, 7, 0)));
    let cap = |id, station| {
        model_surface(
            id,
            plane_geometry([0.0, station, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
        )
    };
    ir.geometry.surfaces.extend([cap(31, 4.0), cap(32, 38.0)]);
    let conflicts = |scan: &crate::container::ContainerScan, ir: &CadIr| {
        let mut losses = Vec::new();
        report_extent_conflicts(
            scan,
            ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            &mut losses,
        )
        .expect("admitted");
        losses
    };
    assert_eq!(conflicts(&scan, &ir), []);

    // A face of the feature that lies beyond the length contradicts it.
    scan.surfaces
        .rows
        .push(surface_row(34, crate::surface::SurfaceKind::Plane, 7, 0));
    ir.geometry.surfaces.push(cap(34, 41.0));
    let losses = conflicts(&scan, &ir);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::FeatureSweepIncomplete.kind()
    );
    ir.geometry.surfaces.pop();
    ir.geometry.surfaces.push(cap(34, 20.0));
    assert_eq!(conflicts(&scan, &ir), []);
    ir.geometry.surfaces.pop();
    scan.surfaces.rows.pop();

    ir.geometry.surfaces[2] = cap(32, 40.0);
    let losses = conflicts(&scan, &ir);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::FeatureSweepIncomplete.kind()
    );
    assert_eq!(losses[0].entity.as_deref(), Some("creo:model:feature#7"));
    assert!(
        losses[0].message.contains("34") && losses[0].message.contains("36"),
        "{}",
        losses[0].message
    );

    // The end cap lies on the other side of the section plane: the caps state the
    // direction, whichever way the cylinder's axis runs.
    ir.geometry.surfaces[2] = cap(32, -30.0);
    let travel = generated_extrusion_travel(
        &scan,
        &ir,
        &crate::decode::source_carriers::SourceUnitCarriers::default(),
        7,
        scan.features.definitions.first(),
        SectionPlacement::Placed(&scan.features.section_transforms[0]),
    )
    .expect("admitted");
    assert!(matches!(
        travel,
        Some(GeneratedTravel::Interval { span, normal })
            if [span.lower(), span.upper()] == [-34.0, 0.0] && normal == [0.0, 1.0, 0.0]
    ));
    let losses = conflicts(&scan, &ir);
    assert_eq!(losses.len(), 1);
    assert!(
        losses[0].message.contains("opposite direction"),
        "{}",
        losses[0].message
    );
}

#[test]
fn perpendicular_sides_prove_a_length_only_when_they_join_the_caps() {
    use crate::surface::{PlaneEnvelope, PlaneEnvelopeRecord, SurfaceKind};
    let row = |id| surface_row(id, SurfaceKind::Plane, 7, 0);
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
    scan.features.entity_tables.push(feature_entity_table(
        7,
        29,
        vec![
            table_entry(31, 204, None),
            table_entry(32, 203, None),
            table_entry(33, 200, Some(4)),
            table_entry(34, 200, Some(5)),
        ],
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
    scan.surfaces
        .rows
        .extend(std::mem::take(&mut scan.surfaces.nonvisible_rows));
    scan.features.entity_tables[0] = scan.features.entity_tables[0]
        .clone()
        .with_surface_ids([31, 32, 33, 34]);
    scan.planes
        .positional_frames
        .extend([z_outline_plane(31, -6.0, 31), z_outline_plane(32, 7.0, 32)]);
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
    let mut placed_sides = CadIr::empty();
    placed_sides.geometry.surfaces.extend([
        model_surface(
            31,
            plane_geometry([0.0, 0.0, 7.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ),
        model_surface(
            32,
            plane_geometry([0.0, 0.0, -6.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ),
        model_surface(
            33,
            plane_geometry([0.6, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ),
        model_surface(
            34,
            plane_geometry([0.0, 0.6, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
        ),
    ]);
    let definition = crate::test_support::blank_definition(7, Some(7));
    let travel = |station| {
        let section = crate::placement::FeatureSectionTransform::new(
            7,
            Some(7),
            [0.0, 0.0, station],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            0,
        )
        .expect("section frame");
        generated_extrusion_travel(
            &scan,
            &placed_sides,
            &sources,
            7,
            Some(&definition),
            SectionPlacement::Placed(&section),
        )
        .expect("admitted")
    };
    assert!(matches!(
        travel(7.0),
        Some(GeneratedTravel::Direction([0.0, 0.0, 1.0]))
    ));
    assert!(matches!(
        travel(-6.0),
        Some(GeneratedTravel::Interval { span, .. }) if [span.lower(), span.upper()] == [0.0, 13.0]
    ));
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
        Some((
            Some(ExtrudeExtent::OneSided(NonZeroLength::new(13.0).unwrap())),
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
            table_entry(34, 200, Some(5)),
            table_entry(35, 200, None),
        ],
    );
    scan.surfaces.rows = vec![surface_row(35, SurfaceKind::Cylinder, 7, 0)];
    assert_eq!(
        generated_cap_plane_extent(&scan, &ir, &sources, 7).expect("admitted"),
        Some((
            Some(ExtrudeExtent::OneSided(NonZeroLength::new(13.0).unwrap())),
            [0.0, 0.0, 1.0]
        ))
    );
    scan.surfaces.rows = vec![row(35)];
    assert!(generated_cap_plane_extent(&scan, &ir, &sources, 7)
        .expect("admitted")
        .is_none());
}

#[test]
fn symmetric_cylinder_frame_gives_symmetric_extent_not_one_sided() {
    let transform = crate::placement::FeatureSectionTransform::new(
        1,
        Some(7),
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        0,
    )
    .expect("section transform through midpoint");
    let frame = crate::surface::PositionalCylinderFrame::new(
        [0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
        2.0,
        Some(10.0),
    )
    .expect("cylinder frame")
    .with_midpoint_origin();
    let result = super::agreed_generated_cylinder_extent(&transform, std::iter::once(&frame));
    assert_eq!(
        result,
        Some((
            ExtrudeExtent::Symmetric(NonZeroLength::new(10.0).expect("positive length")),
            [0.0, 1.0, 0.0],
        ))
    );
    assert!(crate::decode::sweep::extent::bounded_cylinder_span(frame, &[]).is_none());
}

#[test]
fn feature_outline_plane_accepts_opposite_normal_and_in_plane_origin_shift() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces
        .rows
        .push(surface_row(10, crate::surface::SurfaceKind::Plane, 7, 0));
    let neg_z = cadmpeg_ir::scalar::UnitVector3::new(Vector3::new(0.0, 0.0, -1.0)).expect("normal");
    let pos_z = cadmpeg_ir::scalar::UnitVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("normal");
    let x_axis = cadmpeg_ir::scalar::UnitVector3::new(Vector3::new(1.0, 0.0, 0.0)).expect("u axis");
    scan.planes.outlines.push(crate::surface::OutlinePlane {
        surface_id: 10,
        origin: [0.0, 0.0, 10.0],
        normal: neg_z,
        u_axis: x_axis,
        offset: 0,
    });
    scan.planes
        .positional_frames
        .push(crate::surface::OutlinePlane {
            surface_id: 10,
            origin: [5.0, 0.0, 10.0],
            normal: pos_z,
            u_axis: x_axis,
            offset: 16,
        });
    assert!(super::feature_outline_plane(&scan, 7, 10).is_some());

    // A plane offset along its normal still disagrees.
    scan.planes.positional_frames[0].origin = [0.0, 0.0, 11.0];
    assert!(super::feature_outline_plane(&scan, 7, 10).is_none());
}
