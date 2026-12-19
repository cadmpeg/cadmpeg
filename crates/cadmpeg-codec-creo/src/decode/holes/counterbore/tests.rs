// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};

/// The one circular boundary of a source cylinder, or `None` for none or several.
fn single_boundary_circle(
    scan: &crate::container::ContainerScan,
    ir: &cadmpeg_ir::document::CadIr,
    carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    cylinder_ids: &[u32],
    radius: f64,
) -> Result<Option<(u32, Point3, [f64; 3])>, cadmpeg_core::CodecError> {
    Ok(super::cylinder_plane_boundary_circles(
        scan,
        ir,
        carriers,
        feature_id,
        cylinder_ids,
        radius,
    )?
    .and_then(|circles| match circles.as_slice() {
        [circle] => Some(*circle),
        _ => None,
    }))
}

fn boundary_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.extend([
        crate::surface::SurfaceRow {
            id: 1,
            kind: crate::surface::SurfaceKind::Plane,
            feature_id: 0,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code00,
            next_surface: 0,
            offset: 1,
        },
        crate::surface::SurfaceRow {
            id: 2,
            kind: crate::surface::SurfaceKind::Cylinder,
            feature_id: 42,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code00,
            next_surface: 0,
            offset: 2,
        },
    ]);
    scan.curves
        .topology_rows
        .push(crate::curve::CurveTopologyRow {
            id: 11,
            type_byte: 0,
            feature_id: 42,
            directions: [1, 1],
            faces: [std::num::NonZeroU32::new(2), std::num::NonZeroU32::new(1)],
            next_edges: [11, 11],
            offset: 11,
        });
    scan.planes
        .positional_frames
        .push(crate::surface::OutlinePlane {
            surface_id: 1,
            origin: [0.0, 0.0, 0.0],
            normal: cadmpeg_ir::units::UnitVector3::Z_AXIS,
            u_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
            offset: 1,
        });
    scan
}

fn boundary_circle() -> cadmpeg_ir::geometry::Curve {
    cadmpeg_ir::geometry::Curve {
        parameter_range: None,
        id: CurveId::mint("creo:visibgeom:curve#11".to_string()).expect("identity grammar"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .expect("valid CircleCurve fixture"),
        )),
        source_object: None,
    }
}

fn model_plane(origin: [f64; 3]) -> cadmpeg_ir::geometry::Surface {
    cadmpeg_ir::geometry::Surface {
        id: SurfaceId::mint("creo:visibgeom:surface#1".to_string()).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                origin.into(),
                [0.0, 0.0, 1.0].into(),
                [1.0, 0.0, 0.0].into(),
            )
            .expect("valid PlaneSurface fixture"),
        )),
        source_object: None,
    }
}

#[test]
fn model_surface_geometry_lookup_rejects_duplicate_native_ids() {
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry.surfaces.push(model_plane([0.0, 0.0, 0.0]));
    assert!(super::unique_model_surface_geometries(&ir).is_some());

    ir.geometry.surfaces.push(model_plane([0.0, 0.0, 0.5]));
    assert!(super::unique_model_surface_geometries(&ir).is_none());
}

#[test]
fn boundary_circle_uses_native_plane_carrier_when_model_plane_is_absent() {
    let scan = boundary_scan();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry.curves.push(boundary_circle());

    assert_eq!(
        single_boundary_circle(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            42,
            &[2],
            1.0
        )
        .expect("boundary circle admitted"),
        Some((1, Point3::new(0.0, 0.0, 0.0), [0.0, 0.0, 1.0]))
    );
}

#[test]
fn boundary_circle_uses_model_plane_carrier_when_native_plane_is_absent() {
    let mut scan = boundary_scan();
    scan.planes.positional_frames.clear();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry.curves.push(boundary_circle());
    ir.geometry.surfaces.push(model_plane([0.0, 0.0, 0.0]));

    assert_eq!(
        single_boundary_circle(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            42,
            &[2],
            1.0
        )
        .expect("boundary circle admitted"),
        Some((1, Point3::new(0.0, 0.0, 0.0), [0.0, 0.0, 1.0]))
    );
}

#[test]
fn boundary_circle_rejects_conflicting_model_plane_carrier() {
    let scan = boundary_scan();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry.curves.push(boundary_circle());
    ir.geometry.surfaces.push(model_plane([0.0, 0.0, 0.5]));

    assert_eq!(
        single_boundary_circle(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            42,
            &[2],
            1.0
        )
        .expect("boundary circle admitted"),
        None
    );
}

#[test]
fn boundary_circle_rejects_duplicate_model_curves() {
    let scan = boundary_scan();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry
        .curves
        .extend([boundary_circle(), boundary_circle()]);

    assert_eq!(
        single_boundary_circle(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            42,
            &[2],
            1.0
        )
        .expect("boundary circle admitted"),
        None
    );
}

#[test]
fn boundary_circle_rejects_duplicate_surface_rows() {
    let mut scan = boundary_scan();
    let duplicate = scan.surfaces.rows[0].clone();
    scan.surfaces.rows.push(duplicate);
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry.curves.push(boundary_circle());

    assert_eq!(
        single_boundary_circle(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            42,
            &[2],
            1.0
        )
        .expect("boundary circle admitted"),
        None
    );
}

#[test]
fn radius_anchored_counterbore_accepts_signed_depth() {
    let table = crate::feature::definitions::FeatureDimensionTable {
        declared_count: 4,
        entity_ref: Some(88),
        rows: [
            (2, 0.098, 0),
            (2, 0.463_628_944_932_919_5, 1),
            (1, -0.15, 2),
            (2, 0.3125, 3),
        ]
        .into_iter()
        .map(
            |(dimension_type, value, external_id)| crate::feature::definitions::FeatureDimension {
                dimension_type,
                value: crate::feature::definitions::DimensionValue::Resolved(value),
                value_body: Vec::new(),
                direction_byte: 0,
                auxiliary_value: Some(0.0),
                auxiliary_body: Vec::new(),
                external_id,
                references: None,
                offset: 0,
            },
        )
        .collect(),
        offset: 0,
    };

    assert_eq!(
        super::counterbore_dimension_values(std::iter::once(&table), &[0.3125]),
        Some((0.196, 0.625, 0.15))
    );
}

#[test]
fn overflowing_corner_spans_do_not_match_counterbore_dimensions() {
    let table = crate::feature::definitions::FeatureDimensionTable {
        declared_count: 4,
        entity_ref: Some(88),
        rows: [(0, 1, 8.0), (1, 2, 20.0), (2, 2, 60.0), (3, 2, -295.661)]
            .into_iter()
            .map(|(external_id, dimension_type, value)| {
                crate::feature::definitions::FeatureDimension {
                    dimension_type,
                    value: crate::feature::definitions::DimensionValue::Resolved(value),
                    value_body: Vec::new(),
                    direction_byte: 0,
                    auxiliary_value: Some(0.0),
                    auxiliary_body: Vec::new(),
                    external_id,
                    references: None,
                    offset: 0,
                }
            })
            .collect(),
        offset: 0,
    };
    let corners = [[-f64::MAX, -f64::MAX, 0.0], [f64::MAX, f64::MAX, 0.0]];
    let spans = super::paired_corner_envelope_axis_spans(corners, corners)
        .expect("finite counterbore corner coordinates");

    assert!(super::counterbore_envelope_dimension_values(
        std::iter::once(&table),
        &[Some(spans), None],
    )
    .is_none());
}

#[test]
fn counterbore_dimension_tuple_restricts_source_radii() {
    let dimensions = (40.0, 120.0, 8.0);

    assert!(super::counterbore_dimension_tuple_matches_radius(
        dimensions, 20.0
    ));
    assert!(super::counterbore_dimension_tuple_matches_radius(
        dimensions, 60.0
    ));
    assert!(!super::counterbore_dimension_tuple_matches_radius(
        dimensions, 24.5
    ));
}

#[test]
fn counterbore_source_patches_require_a_complete_carrier_pair() {
    let carrier = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            0.3125,
        )
        .expect("valid CylinderSurface fixture"),
    ));
    let sources = vec![vec![10, 11], vec![30, 31]];
    let existing = BTreeMap::from([(30, carrier)]);

    assert!(
        super::counterbore_source_patch_geometries(&sources, &existing, 0.196, 0.625,).is_none()
    );
}

fn counterbore_corner_pairs() -> [[[[f64; 3]; 2]; 2]; 2] {
    [
        [
            [[-20.0, 763.0, -160.0], [20.0, 812.0, -140.0]],
            [[-20.0, 763.0, -140.0], [20.0, 812.0, -120.0]],
        ],
        [
            [[-60.0, 812.0, -200.0], [60.0, 820.0, -140.0]],
            [[-60.0, 812.0, -140.0], [60.0, 820.0, -80.0]],
        ],
    ]
}

#[test]
fn counterbore_source_patches_cover_each_source_carrier() {
    let carrier = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            0.3125,
        )
        .expect("cylinder carrier"),
    ));
    let sources = vec![vec![10, 11], vec![30, 31]];
    let existing = BTreeMap::from([(30, carrier.clone()), (31, carrier)]);
    assert_eq!(
        super::counterbore_source_patch_geometries(&sources, &existing, 0.196, 0.625)
            .expect("complete carrier")
            .len(),
        4
    );
}

#[test]
fn counterbore_corner_patches_cover_each_corner_source() {
    let sources = vec![vec![2636, 2662], vec![2640, 2666]];
    let corners = counterbore_corner_pairs();
    assert_eq!(
        super::counterbore_source_corner_patch_geometries(&sources, &corners, 40.0, 120.0, 8.0)
            .expect("complete corners")
            .len(),
        4
    );
}

#[test]
fn counterbore_source_corner_envelopes_pair_type24_terminals() {
    let replay = [
        24, 45, 82, 36, 168, 193, 84, 201, 135, 18, 45, 89, 164, 168, 193, 84, 201, 135, 47, 34, 0,
        47, 32, 0, 47, 20, 0, 47, 36, 0, 47, 67, 0, 47, 24, 247, 24,
    ];
    let mut scan = crate::test_support::empty_container_scan();
    for id in [10, 11] {
        let mut payload = vec![7, 0x24, 4, 0x01, 0, 0];
        payload.extend(replay);
        payload.push(0xe3);
        let mut records = crate::decode::with_service_context(|ctx| {
            crate::surface::parameter_records(ctx, &payload)
        })
        .expect("parameter record fixture");
        assert_eq!(records.len(), 1);
        let mut record = records.remove(0);
        record.surface_id = id;
        record.offset = usize::try_from(id).expect("fixture index fits usize");
        assert_eq!(record.surface_id, id);
        assert!(record.type24_terminal_corner_envelope().is_some());
        scan.surfaces.parameters.push(record);
        scan.surfaces.rows.push(crate::surface::SurfaceRow {
            id,
            kind: crate::surface::SurfaceKind::Cylinder,
            feature_id: 40,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code00,
            next_surface: 0,
            offset: usize::try_from(id).expect("fixture index fits usize"),
        });
    }
    let sources = [vec![10, 11]];
    assert_eq!(
        super::counterbore_source_corner_envelopes(&scan, &sources)
            .expect("compute the counterbore source corner envelopes")
            .len(),
        1
    );
}

#[test]
fn counterbore_patch_rows_cover_each_source_row() {
    let mut scan = crate::test_support::empty_container_scan();
    let entry = |entity_id, source_id| crate::feature::entity::FeatureEntityTableEntry {
        entity_id,
        payload: crate::feature::entity::entry_payload(200, Some(source_id), None, None),
        prefixed: false,
        offset: usize::try_from(entity_id).expect("fixture index fits usize"),
        end_offset: usize::try_from(entity_id).expect("fixture index fits usize") + 1,
    };
    scan.features.entity_tables.push(
        crate::feature::entity::FeatureEntityTable::new(
            40,
            29,
            vec![entry(1, 100), entry(2, 100), entry(3, 101), entry(4, 101)],
            &std::collections::BTreeSet::new(),
            0,
        )
        .with_surface_ids([1, 2, 3, 4]),
    );
    for id in 1..=4 {
        scan.surfaces.rows.push(crate::surface::SurfaceRow {
            id,
            kind: crate::surface::SurfaceKind::Cylinder,
            feature_id: 40,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code00,
            next_surface: 0,
            offset: usize::try_from(id).expect("fixture index fits usize"),
        });
    }
    scan.features
        .definitions
        .push(crate::feature::definitions::FeatureDefinition {
            identity: crate::feature::definitions::DefinitionIdentity::Parsed {
                schema_id: std::num::NonZeroU32::new(911),
                owner_feature_id: None,
            },
            body: Vec::new(),
            parameter_frames: Vec::new(),
            outlines: Vec::new(),
            variables: None,
            segments: None,
            trim_entities: None,
            trim_vertices: None,
            order_table: None,
            section_3d: None,
            dimensions: Some(crate::feature::definitions::FeatureDimensionTable {
                declared_count: 4,
                entity_ref: Some(88),
                rows: [(2, 20.0, 0), (2, 1.0, 1), (1, 8.0, 2), (2, 60.0, 3)]
                    .into_iter()
                    .map(|(dimension_type, value, external_id)| {
                        crate::feature::definitions::FeatureDimension {
                            dimension_type,
                            value: crate::feature::definitions::DimensionValue::Resolved(value),
                            value_body: Vec::new(),
                            direction_byte: 0,
                            auxiliary_value: Some(0.0),
                            auxiliary_body: Vec::new(),
                            external_id,
                            references: None,
                            offset: 0,
                        }
                    })
                    .collect(),
                offset: 0,
            }),
            relations: None,
            saved_section: None,
            offset: 0,
        });
    let model_cylinder = |id| cadmpeg_ir::geometry::Surface {
        id: SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                60.0,
            )
            .expect("cylinder geometry"),
        )),
        source_object: None,
    };
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry
        .surfaces
        .extend([model_cylinder(1), model_cylinder(2)]);
    let service = super::counterbore_patch_geometries(&scan, &ir, 40)
        .expect("compute the counterbore patch geometries")
        .expect("source patches");
    assert_eq!(
        service.iter().map(|(row, _)| row.id).collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
}

#[test]
fn corner_envelopes_construct_dimensioned_source_cylinders() {
    let sources = vec![vec![2636, 2662], vec![2640, 2666]];
    let geometries = super::counterbore_source_corner_patch_geometries(
        &sources,
        &counterbore_corner_pairs(),
        40.0,
        120.0,
        8.0,
    )
    .expect("complete paired corner envelopes select one counterbore assignment");
    let expected = |radius| {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 820.0, -140.0),
                Vector3::new(0.0, -1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .expect("valid CylinderSurface fixture"),
        ))
    };
    assert_eq!(
        geometries
            .into_iter()
            .map(|(id, geometry)| (
                id,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(geometry))
            ))
            .collect::<Vec<_>>(),
        vec![
            (2636, expected(20.0)),
            (2662, expected(20.0)),
            (2640, expected(60.0)),
            (2666, expected(60.0)),
        ]
    );
}

#[test]
fn corner_envelopes_reject_incomplete_or_inconsistent_source_joins() {
    let sources = vec![vec![2636, 2662], vec![2640, 2666]];
    let corners = counterbore_corner_pairs();
    assert!(super::counterbore_source_corner_patch_geometries(
        &sources, &corners, 40.0, 120.0, 7.0,
    )
    .is_none());

    let mut shifted = corners;
    shifted[1][0][0][0] = -59.0;
    assert!(super::counterbore_source_corner_patch_geometries(
        &sources, &shifted, 40.0, 120.0, 8.0
    )
    .is_none());

    assert!(super::counterbore_source_corner_patch_geometries(
        &[vec![2636], vec![2640, 2666]],
        &corners,
        40.0,
        120.0,
        8.0,
    )
    .is_none());
    assert!(super::counterbore_source_corner_patch_geometries(
        &[vec![2636, 2662], vec![2662, 2666]],
        &corners,
        40.0,
        120.0,
        8.0,
    )
    .is_none());
}

fn second_boundary_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = boundary_scan();
    scan.surfaces.rows.push(crate::surface::SurfaceRow {
        id: 3,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 0,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 3,
    });
    scan.curves
        .topology_rows
        .push(crate::curve::CurveTopologyRow {
            id: 12,
            type_byte: 0,
            feature_id: 42,
            directions: [1, 1],
            faces: [std::num::NonZeroU32::new(3), std::num::NonZeroU32::new(2)],
            next_edges: [12, 12],
            offset: 12,
        });
    scan.planes
        .positional_frames
        .push(crate::surface::OutlinePlane {
            surface_id: 3,
            origin: [0.0, 0.0, 2.0],
            normal: cadmpeg_ir::units::UnitVector3::Z_AXIS,
            u_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
            offset: 3,
        });
    scan
}

fn second_boundary_circle() -> cadmpeg_ir::geometry::Curve {
    let mut curve = boundary_circle();
    curve.id = CurveId::mint("creo:visibgeom:curve#12".to_string()).expect("identity grammar");
    curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(0.0, 0.0, 2.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("valid CircleCurve fixture"),
    ));
    curve
}

#[test]
fn a_cylinder_meeting_two_planes_has_two_boundary_circles_and_no_single_one() {
    let scan = second_boundary_scan();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry
        .curves
        .extend([boundary_circle(), second_boundary_circle()]);
    let carriers = crate::decode::source_carriers::SourceUnitCarriers::default();

    assert_eq!(
        super::cylinder_plane_boundary_circles(&scan, &ir, &carriers, 42, &[2], 1.0)
            .expect("boundary circles read"),
        Some(vec![
            (1, Point3::new(0.0, 0.0, 0.0), [0.0, 0.0, 1.0]),
            (3, Point3::new(0.0, 0.0, 2.0), [0.0, 0.0, 1.0]),
        ])
    );
    assert_eq!(
        single_boundary_circle(&scan, &ir, &carriers, 42, &[2], 1.0).expect("boundary circle read"),
        None
    );
}

fn circle(plane: u32, height: f64) -> (u32, Point3, [f64; 3]) {
    (plane, Point3::new(0.0, height, 0.0), [0.0, 1.0, 0.0])
}

#[test]
fn end_circles_skip_the_shoulder_plane_both_cylinders_meet() {
    let counterbore = [circle(114, 7.0), circle(48, 10.0)];
    let bore = [circle(43, 0.0), circle(114, 7.0)];
    assert_eq!(
        super::counterbore_end_circles(&counterbore, &bore, 3.0),
        Some((circle(48, 10.0), circle(43, 0.0)))
    );
}

#[test]
fn single_boundary_circles_are_the_end_circles() {
    assert_eq!(
        super::counterbore_end_circles(&[circle(48, 10.0)], &[circle(43, 0.0)], 3.0),
        Some((circle(48, 10.0), circle(43, 0.0)))
    );
}

#[test]
fn end_circles_need_one_shared_shoulder_plane() {
    let counterbore = [circle(114, 7.0), circle(48, 10.0)];
    assert!(
        super::counterbore_end_circles(&counterbore, &[circle(43, 0.0), circle(44, 7.0)], 3.0)
            .is_none()
    );
    assert!(super::counterbore_end_circles(
        &counterbore,
        &[circle(48, 10.0), circle(114, 7.0)],
        3.0
    )
    .is_none());
}

#[test]
fn end_circles_need_the_stored_counterbore_depth_between_entry_and_shoulder() {
    let counterbore = [circle(114, 7.0), circle(48, 10.0)];
    let bore = [circle(43, 0.0), circle(114, 7.0)];
    assert!(super::counterbore_end_circles(&counterbore, &bore, 2.0).is_none());
}

#[test]
fn end_circles_need_the_shoulder_circles_on_one_axis_point() {
    let counterbore = [circle(114, 7.0), circle(48, 10.0)];
    let bore = [circle(43, 0.0), circle(114, 6.5)];
    assert!(super::counterbore_end_circles(&counterbore, &bore, 3.0).is_none());
}

#[test]
fn end_circles_refuse_other_circle_counts() {
    let three = [circle(1, 0.0), circle(2, 1.0), circle(3, 2.0)];
    assert!(super::counterbore_end_circles(&three, &[circle(2, 1.0)], 1.0).is_none());
    assert!(super::counterbore_end_circles(&[], &[], 1.0).is_none());
}

fn circle_curve(id: u32, center: [f64; 3], radius: f64) -> cadmpeg_ir::geometry::Curve {
    let mut curve = boundary_circle();
    curve.id = CurveId::mint(format!("creo:visibgeom:curve#{id}")).expect("identity grammar");
    curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(center[0], center[1], center[2]),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("valid CircleCurve fixture"),
    ));
    curve
}

fn plane_row(id: u32) -> crate::surface::SurfaceRow {
    crate::surface::SurfaceRow {
        id,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 0,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: id as usize,
    }
}

fn cylinder_row(id: u32) -> crate::surface::SurfaceRow {
    let mut row = plane_row(id);
    row.kind = crate::surface::SurfaceKind::Cylinder;
    row.feature_id = 42;
    row
}

fn plane_frame(id: u32, height: f64) -> crate::surface::OutlinePlane {
    crate::surface::OutlinePlane {
        surface_id: id,
        origin: [0.0, 0.0, height],
        normal: cadmpeg_ir::units::UnitVector3::Z_AXIS,
        u_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
        offset: id as usize,
    }
}

fn edge_row(id: u32, cylinder: u32, plane: u32) -> crate::curve::CurveTopologyRow {
    crate::curve::CurveTopologyRow {
        id,
        type_byte: 0,
        feature_id: 42,
        directions: [1, 1],
        faces: [
            std::num::NonZeroU32::new(cylinder),
            std::num::NonZeroU32::new(plane),
        ],
        next_edges: [id, id],
        offset: id as usize,
    }
}

fn circles_of(
    scan: &crate::container::ContainerScan,
    ir: &cadmpeg_ir::document::CadIr,
    cylinders: &[u32],
    radius: f64,
) -> Option<Vec<(u32, Point3, [f64; 3])>> {
    let carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    super::cylinder_plane_boundary_circles(scan, ir, &carriers, 42, cylinders, radius)
        .expect("boundary circles read")
}

#[test]
fn two_edges_on_one_plane_with_different_centers_give_no_circles() {
    let mut scan = boundary_scan();
    scan.curves.topology_rows.push(edge_row(13, 2, 1));
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry
        .curves
        .extend([boundary_circle(), circle_curve(13, [0.5, 0.0, 0.0], 1.0)]);
    assert_eq!(circles_of(&scan, &ir, &[2], 1.0), None);
}

#[test]
fn two_edges_on_one_plane_with_one_center_give_one_circle() {
    let mut scan = boundary_scan();
    scan.curves.topology_rows.push(edge_row(13, 2, 1));
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry
        .curves
        .extend([boundary_circle(), circle_curve(13, [0.0, 0.0, 0.0], 1.0)]);
    assert_eq!(
        circles_of(&scan, &ir, &[2], 1.0),
        Some(vec![(1, Point3::new(0.0, 0.0, 0.0), [0.0, 0.0, 1.0])])
    );
}

fn two_patch_scan(
    second_patch_planes: &[u32],
) -> (
    crate::container::ContainerScan<'static>,
    cadmpeg_ir::document::CadIr,
) {
    let mut scan = second_boundary_scan();
    scan.surfaces.rows.extend([cylinder_row(4), plane_row(5)]);
    scan.planes.positional_frames.push(plane_frame(5, 4.0));
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.geometry
        .curves
        .extend([boundary_circle(), second_boundary_circle()]);
    for (index, plane) in second_patch_planes.iter().enumerate() {
        let id = 14 + index as u32;
        let height = match plane {
            1 => 0.0,
            3 => 2.0,
            _ => 4.0,
        };
        scan.curves.topology_rows.push(edge_row(id, 4, *plane));
        ir.geometry
            .curves
            .push(circle_curve(id, [0.0, 0.0, height], 1.0));
    }
    (scan, ir)
}

#[test]
fn patches_that_meet_the_same_planes_give_their_circles() {
    let (scan, ir) = two_patch_scan(&[1, 3]);
    assert_eq!(
        circles_of(&scan, &ir, &[2, 4], 1.0).map(|c| c.len()),
        Some(2)
    );
}

#[test]
fn patches_with_different_circle_counts_give_no_circles() {
    let (scan, ir) = two_patch_scan(&[1]);
    assert_eq!(circles_of(&scan, &ir, &[2, 4], 1.0), None);
}

#[test]
fn patches_meeting_different_planes_give_no_circles() {
    let (scan, ir) = two_patch_scan(&[1, 5]);
    assert_eq!(circles_of(&scan, &ir, &[2, 4], 1.0), None);
}

/// A counterbore whose cylinders each meet the shoulder plane and one end
/// plane. The entry plane is at height 10, the shoulder at 7, the exit at 0.
fn two_circle_counterbore() -> (
    crate::container::ContainerScan<'static>,
    cadmpeg_ir::document::CadIr,
) {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.extend([
        plane_row(1),
        plane_row(3),
        plane_row(5),
        cylinder_row(2),
        cylinder_row(4),
        cylinder_row(6),
        cylinder_row(8),
    ]);
    scan.planes.positional_frames.extend([
        plane_frame(1, 10.0),
        plane_frame(3, 7.0),
        plane_frame(5, 0.0),
    ]);
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut edge = 20;
    for (cylinder, end, radius, end_height) in [
        (2, 1, 2.0, 10.0),
        (4, 1, 2.0, 10.0),
        (6, 5, 1.0, 0.0),
        (8, 5, 1.0, 0.0),
    ] {
        for (plane, height) in [(3, 7.0), (end, end_height)] {
            scan.curves
                .topology_rows
                .push(edge_row(edge, cylinder, plane));
            ir.geometry
                .curves
                .push(circle_curve(edge, [0.0, 0.0, height], radius));
            edge += 1;
        }
    }
    for (id, radius) in [(2, 2.0), (4, 2.0), (6, 1.0), (8, 1.0)] {
        ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
            id: SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    radius,
                )
                .expect("valid CylinderSurface fixture"),
            )),
            source_object: None,
        });
    }
    let entries = [(2, 100), (4, 100), (6, 101), (8, 101)]
        .into_iter()
        .map(
            |(entity_id, source)| crate::feature::entity::FeatureEntityTableEntry {
                payload: crate::feature::entity::entry_payload(200, Some(source), None, None),
                entity_id,
                prefixed: false,
                offset: 0,
                end_offset: 0,
            },
        )
        .collect();
    scan.features.entity_tables.push(
        crate::feature::entity::FeatureEntityTable::new(
            42,
            29,
            entries,
            &std::collections::BTreeSet::new(),
            0,
        )
        .with_surface_ids([2, 4, 6, 8]),
    );
    let dimensions = crate::feature::definitions::FeatureDimensionTable {
        declared_count: 4,
        entity_ref: None,
        rows: [(2, 1.0, 0), (2, 5.0, 1), (1, 3.0, 2), (2, 2.0, 3)]
            .into_iter()
            .map(|(dimension_type, value, external_id)| {
                crate::feature::definitions::FeatureDimension {
                    dimension_type,
                    value: crate::feature::definitions::DimensionValue::Resolved(value),
                    value_body: Vec::new(),
                    direction_byte: 0,
                    auxiliary_value: None,
                    auxiliary_body: Vec::new(),
                    external_id,
                    references: None,
                    offset: 0,
                }
            })
            .collect(),
        offset: 0,
    };
    scan.features
        .definitions
        .push(crate::feature::definitions::FeatureDefinition {
            identity: crate::feature::definitions::DefinitionIdentity::Parsed {
                schema_id: std::num::NonZeroU32::new(911),
                owner_feature_id: None,
            },
            body: Vec::new(),
            parameter_frames: Vec::new(),
            outlines: Vec::new(),
            variables: None,
            segments: None,
            trim_entities: None,
            trim_vertices: None,
            order_table: None,
            section_3d: None,
            dimensions: Some(dimensions),
            relations: None,
            saved_section: None,
            offset: 0,
        });
    (scan, ir)
}

#[test]
fn a_counterbore_with_two_circles_per_cylinder_gets_its_entry_direction_and_span() {
    let (scan, ir) = two_circle_counterbore();
    let carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let placement = super::counterbore_directed_placement(&scan, &ir, &carriers, 42)
        .expect("placement reads")
        .expect("placement found");
    assert_eq!(placement.face, Some(1));
    assert_eq!(placement.position, Point3::new(0.0, 0.0, 10.0));
    assert!((placement.direction.z + 1.0).abs() < 1e-12);
    assert!((placement.extent.get() - 10.0).abs() < 1e-12);
}

#[test]
fn a_counterbore_with_a_patch_missing_its_shoulder_circle_gets_no_placement() {
    let (scan, mut ir) = two_circle_counterbore();
    ir.geometry
        .curves
        .retain(|curve| curve.id.as_str() != "creo:visibgeom:curve#26");
    let carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    assert!(
        super::counterbore_directed_placement(&scan, &ir, &carriers, 42)
            .expect("placement reads")
            .is_none()
    );
}
